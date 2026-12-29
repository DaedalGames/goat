//! Bot run completion receipts, late-write retries, and silence / placeholder filtering (split
//! from guards.rs).

use goat2_contracts::{
    LogEvent, NotificationSource, NotifyKind, RunId, RunOutcome, ThreadId, UserNotified,
};

use super::policy_stop::PolicyStop;
use super::{Pending, RunState, final_text, held_results, reply_sink};
use crate::bot::HostBots as _;
use crate::bot::receipt_lang::ReceiptLang;
use crate::core::Host;
use goat2_host_kit::push::silence::{is_no_reply_placeholder, visible_bot_reply};
use goat2_host_ports::bot::empty_prompt::EmptyPromptFilter;

/// The line for a bot run that failed before it answered a message (GOAT 2: v1 has no session
/// failure line; this keeps "every message gets a receipt" without claiming work goes on).
pub const SESSION_FAILED: &str =
    "I couldn't finish that. Open my thread in GOAT to see what happened.";

/// The line for a person's message whose bot run completed without a reply and handed no work
/// on (no worker, ask, watch or schedule left running): the person hears that the bot finished
/// without one, never silence, and never a placeholder the model wrote instead ("NO_REPLY",
/// "No response."). English; [ReceiptLang::session_no_reply] writes it in the person's language.
pub const SESSION_NO_REPLY: &str = "I finished without writing a reply. Please ask me again.";

/// How often a bot run's final line is tried again after a failed write.
const RESULT_RETRIES: usize = 12;

/// A bot run ended (inside finish_run, under the fence, after `run.finished`): a final answer
/// still owed to a message of the run is sent as its result; a run that failed (or whose start
/// is unknown) without one says so; a run the person or the host stopped sends nothing. The
/// run's guards end either way, so no working line follows.
///
/// A final message that only says "nothing" ([is_no_reply_placeholder]: `NO_REPLY`,
/// "No response.", a silent marker) is no answer and never reaches the person. A person's
/// message whose run completed with no answer is never left in silence: with work handed on
/// ([work_handed_on]) the worker reports later, so only a message nobody acknowledged gets the
/// working line; with nothing handed on the person hears that the bot finished without a reply.
/// A run GOAT's permissions stopped says that instead of asking the person to ask again, or
/// beside its answer ([super::policy_stop]).
pub(crate) fn run_finished(
    host: &Host,
    thread: &ThreadId,
    run: &RunId,
    outcome: &RunOutcome,
    last_answer: &str,
) {
    // An internal execution's answer is withheld; the person's messages it carried stay owed.
    if reply_sink::finish_internal(host, thread, run) {
        return;
    }
    // A run someone stopped needs no reason.
    let mut stop = match outcome {
        RunOutcome::Interrupted => None,
        _ => PolicyStop::of_run(host, thread, run),
    };
    let replied = run_lines(host, thread, run, outcome, last_answer, &mut stop);
    reply_sink::after_run(host, thread, run, outcome, replied, &mut stop);
    if let Some(stop) = stop {
        stop.notice(host, thread, run);
    }
}

/// [run_finished]'s lines for a run that may reach the person. Returns whether a result reached
/// the person in this run (sent by the session, or written now) or is still being written.
fn run_lines(
    host: &Host,
    thread: &ThreadId,
    run: &RunId,
    outcome: &RunOutcome,
    last_answer: &str,
    stop: &mut Option<PolicyStop>,
) -> reply_sink::Reply {
    use reply_sink::Reply;
    let sent = |state: &RunState| {
        if state.results > 0 {
            Reply::Sent
        } else {
            Reply::None
        }
    };
    let (state, text, owed, unacknowledged, lang, scheduled) = {
        let mut guards = host
            .bot_services()
            .guards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = guards.runs.remove(run).unwrap_or_default();
        // The run's messages in the order they joined it: the oldest one's language, and whether
        // one of them has no receipt yet.
        let owned: Vec<(ReceiptLang, bool)> = state
            .inputs
            .iter()
            .filter_map(|id| guards.pending.get(id))
            .map(|p| (p.lang, Pending::owes_receipt(p)))
            .collect();
        let unacknowledged = owned.iter().find(|(_, none)| *none).map(|(lang, _)| *lang);
        let lang = owned.first().map(|(lang, _)| *lang).unwrap_or_default();
        let scheduled = guards.scheduled_runs.contains(run);
        guards.pending.retain(|_, p| p.run.as_ref() != Some(run));
        let text = answer_text(state.ack.as_deref(), last_answer);
        let owed = if state.inputs.is_empty() {
            state.results == 0
        } else {
            state.inputs.iter().any(|i| !state.answered.contains(i))
        };
        (state, text, owed, unacknowledged, lang, scheduled)
    };
    let persons = !state.inputs.is_empty();
    if !owed {
        // A run whose results were all sent earlier settles held results with a real final
        // answer. A result still owed settles them only once it is written (below); a placeholder
        // or an answer that only repeats the ack never does.
        if !text.is_empty() {
            held_results::answered(host, thread, run);
        }
        return sent(&state);
    }
    let (text, source, kind) = if !text.is_empty() {
        // The bot's own final answer (v1 commit source "session").
        (text, NotificationSource::Session, NotifyKind::Result)
    } else {
        match outcome {
            // The engine failed on a worker's wake: the lines of the results it carried say so
            // more usefully than a failure the person did not cause.
            RunOutcome::Failed | RunOutcome::KnownUnknown
                if !persons && held_results::run_failed(host, run) =>
            {
                return sent(&state);
            }
            RunOutcome::Failed | RunOutcome::KnownUnknown => (
                SESSION_FAILED.to_owned(),
                NotificationSource::Fixed,
                NotifyKind::Result,
            ),
            // The last result came after every message still open, so it can have answered them all.
            RunOutcome::Completed
                if !state.inputs.is_empty()
                    && (state.inputs.iter())
                        .all(|i| state.answered.contains(i) || state.heard.contains(i)) =>
            {
                return sent(&state);
            }
            // A person's message the run completed without answering.
            RunOutcome::Completed if !state.inputs.is_empty() => {
                if scheduled || work_handed_on(host, thread) {
                    let Some(lang) = unacknowledged else {
                        return sent(&state);
                    };
                    (
                        lang.session_working().to_owned(),
                        NotificationSource::Fixed,
                        NotifyKind::Ack,
                    )
                } else {
                    // Taken here: this line is tried again until it is written.
                    let text = stop.take().map_or_else(
                        || lang.session_no_reply().to_owned(),
                        |stop| stop.text(lang),
                    );
                    (text, NotificationSource::Fixed, NotifyKind::Result)
                }
            }
            // A worker's wake with nothing to say (its results stay held, [held_results]), or stopped:
            // no line.
            RunOutcome::Completed | RunOutcome::Interrupted | RunOutcome::Unknown(_) => {
                return sent(&state);
            }
        }
    };
    let session_answer = source == NotificationSource::Session;
    let result_line = kind == NotifyKind::Result;
    let event = LogEvent::UserNotified(UserNotified {
        work: None,
        stall: None,
        webhook: None,
        run_id: Some(run.clone()),
        kind,
        text,
        source: Some(source),
    });
    if let Err(err) = host.append(thread, vec![event.clone()]) {
        // The run's only remaining obligation.
        tracing::warn!(target: "goat2_host_core::bot::guards", %thread, %err, "bot result not written; retrying");
        write_later(host, thread, run, event, move |host, thread, run| {
            if session_answer {
                held_results::answered(host, thread, run);
            }
            if result_line {
                reply_sink::late_reply(host, thread, run);
            }
        });
        return if result_line {
            Reply::Pending
        } else {
            sent(&state)
        };
    } else if session_answer {
        held_results::answered(host, thread, run);
    }
    if result_line {
        Reply::Sent
    } else {
        sent(&state)
    }
}

/// Write a run's line that could not be written: tried again a few times, then given up loudly.
pub(super) fn write_later(
    host: &Host,
    thread: &ThreadId,
    run: &RunId,
    event: LogEvent,
    written: impl FnOnce(&Host, &ThreadId, &RunId) + Send + 'static,
) {
    let (host, thread, run) = (host.clone(), thread.clone(), run.clone());
    // A scheduled fallback can settle this result before the retry. Only count
    // deliveries since this attempt: earlier bubbles may answer other inputs.
    let after = host.store().last_seq(&thread).unwrap_or_default();
    let tracker = host.clone();
    let task = tokio::spawn(async move {
        let every = host.options().bot_guards.check_every;
        for _ in 0..RESULT_RETRIES {
            tokio::time::sleep(every).await;
            match retry_line(&host, &thread, &run, after, &event).await {
                Ok(()) => return written(&host, &thread, &run),
                Err(err) => {
                    tracing::warn!(target: "goat2_host_core::bot::guards", %thread, %err, "bot result not written")
                }
            }
        }
        tracing::error!(target: "goat2_host_core::bot::guards", %thread, "bot result never written");
    });
    tracker.track(&task);
}

/// Race a late result only under the same fence as the scheduler. If the log
/// cannot be checked, retry later instead of assuming the result is absent.
pub(super) async fn retry_line(
    host: &Host,
    thread: &ThreadId,
    run: &RunId,
    after: u64,
    event: &LogEvent,
) -> goat2_host_core::store::StoreResult<()> {
    let _fenced = host.fence_lock(thread).lock_owned().await;
    if matches!(event, LogEvent::UserNotified(n) if n.kind == NotifyKind::Result)
        && reply_sink::result_in_log(host, thread, run, after)?
    {
        return Ok(());
    }
    host.append(thread, vec![event.clone()]).map(|_| ())
}

/// What of a run's final message reaches the person: the text after the ack line it repeats
/// ([final_text]) without a closing footer that asks nothing (`NEEDS INPUT: none`,
/// [EmptyPromptFilter]), and nothing when that is only a placeholder ([is_no_reply_placeholder])
/// or only such a footer. A turn echo the agent leaked into its answer (`user` then
/// `<USER_REQUEST>...</USER_REQUEST>`, [visible_bot_reply]) is taken out first: a marker
/// with only an echo after it says nothing, and the answer around an echo is kept.
pub(super) fn answer_text(ack: Option<&str>, last_answer: &str) -> String {
    let Some(text) = visible_bot_reply(last_answer) else {
        return String::new();
    };
    let text = goat2_contracts::leaf_directives::strip_leaf_directives(&text, false);
    let text = final_text(ack, &text);
    let text = EmptyPromptFilter::strip_empty_footer(&text).into_owned();
    if is_no_reply_placeholder(&text) {
        String::new()
    } else {
        text
    }
}

/// Whether the bot's thread still has work it handed on that reports back by itself: a child
/// thread at work (a run going, or its card queued, running or waiting on the person; an idle
/// child that has not ended is no work), a running or queued work-ledger entry of its bot, an ask
/// waiting for the person, or a pull request watch (the obligations [super::check_promise] counts).
pub(super) fn work_handed_on(host: &Host, thread: &ThreadId) -> bool {
    let Some(fold) = host.store().fold(thread) else {
        return false;
    };
    let child_at_work = |id: &ThreadId| {
        host.runtime_of(id)
            .is_some_and(|rt| rt.active_run.is_some())
            || host.store().card(id).is_some_and(|card| {
                matches!(
                    card.status,
                    goat2_contracts::ThreadStatus::Queued
                        | goat2_contracts::ThreadStatus::Running
                        | goat2_contracts::ThreadStatus::NeedsYou
                )
            })
    };
    if fold.running_child_ids.iter().any(child_at_work)
        || fold
            .open_requests
            .iter()
            .any(crate::bot::asks::is_agent_ask)
        || host.pr_watch_count(thread) > 0
    {
        return true;
    }
    crate::bot::registry::bot_of_thread(host, thread).is_some_and(|bot| {
        crate::bot::work_ledger::with(host, |ledger| {
            ledger.entries.iter().any(|e| {
                e.bot_id == bot.bot_id
                    && matches!(
                        e.state,
                        crate::bot::work_ledger::WorkState::Running
                            | crate::bot::work_ledger::WorkState::Queued
                    )
            })
        })
    })
}
