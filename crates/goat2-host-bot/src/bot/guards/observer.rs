//! Observing appended log lines for bot session receipts and cancelled inputs (split from
//! guards.rs).

use goat2_contracts::{InputId, LogEvent, NotifyKind, RunId, ThreadId, TurnItemBody, UserNotified};

use super::{Guards, Pending, Source, cover_run, forget_cancelled, held_results, reply_sink};
use crate::bot::HostBots as _;
use crate::core::Host;
use goat2_host_kit::push::silence::visible_bot_reply;

/// Items of a bot run seen in the log, in order, for [observe].
#[derive(Debug)]
pub(crate) enum Seen {
    Message {
        run: RunId,
        text: String,
    },
    Work {
        thread: ThreadId,
        run: RunId,
    },
    /// Queued inputs a log line cancelled ([note_cancelled]).
    Cancelled {
        inputs: Vec<InputId>,
    },
}

/// Hook (every appended batch, inside Host::publish): pass the run items on to the observer
/// task. Takes no lock here, since a receipt is written while the guards lock is held and that
/// append publishes again. Only a bot's own session thread is looked at (a cheap memory check
/// first), so other threads' items are never copied; the channel is unbounded and carries only
/// those threads' items.
pub(crate) fn observed(host: &Host, thread: &ThreadId, lines: &[goat2_contracts::LogLine]) {
    reply_sink::observe_inputs(host, thread, lines);
    held_results::observe_inputs(host, lines);
    crate::bot::work_ledger::observe_person_resume(host, thread, lines);
    note_cancelled(host, thread, lines);
    if !lines
        .iter()
        .any(|l| matches!(l.event, LogEvent::ItemCompleted(_)))
        || !crate::bot::registry::is_bot_thread(host, thread)
    {
        return;
    }
    let mut seen = Vec::new();
    for line in lines {
        let LogEvent::ItemCompleted(done) = &line.event else {
            continue;
        };
        match &done.item.body {
            TurnItemBody::AssistantMessage { text, .. } => {
                if done.item.parent_item_id.is_none() {
                    seen.push(Seen::Message {
                        run: done.run_id.clone(),
                        text: text.clone(),
                    });
                }
            }
            TurnItemBody::Reasoning { .. } => {}
            _ => seen.push(Seen::Work {
                thread: thread.clone(),
                run: done.run_id.clone(),
            }),
        }
    }
    if seen.is_empty() {
        return;
    }
    if let Some(tx) = host
        .bot_services()
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        && tx.send(seen).is_ok()
    {
        host.bot_services()
            .seen_batches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// [observed]: the queued inputs of a bot thread this batch cancelled. Takes only the
/// [super::Cancelled] lock; [Seen::Cancelled] then ends their guards at once on the observer task.
fn note_cancelled(host: &Host, thread: &ThreadId, lines: &[goat2_contracts::LogLine]) {
    let ids: Vec<InputId> = lines
        .iter()
        .filter_map(|l| match &l.event {
            LogEvent::InputChanged(c) if c.cancelled == Some(true) => Some(c.input_id.clone()),
            _ => None,
        })
        .collect();
    // Every thread whose person's messages get a guard ([crate::bot::input_accepted]): the
    // session, its tabs and channel conversations.
    if ids.is_empty() || !host.is_bot_conversation(thread) {
        return;
    }
    {
        let mut cancelled = host
            .bot_services()
            .cancelled
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for id in &ids {
            cancelled.note(id);
        }
    }
    if let Some(tx) = host
        .bot_services()
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        let _ = tx.send(vec![Seen::Cancelled { inputs: ids }]);
    }
}

/// Batches [observed] passed on (tests: other threads' appends pass nothing).
pub fn seen_batches(host: &Host) -> u64 {
    host.bot_services()
        .seen_batches
        .load(std::sync::atomic::Ordering::Relaxed)
}

/// Host start: the one task that turns a session's first message into its receipt, in log order.
pub(crate) fn start(host: &Host) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<Seen>>();
    *host
        .bot_services()
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    let h = host.clone();
    let task = tokio::spawn(async move {
        while let Some(batch) = rx.recv().await {
            for seen in batch {
                observe(&h, seen).await;
            }
        }
    });
    host.track(&task);
    reply_sink::start(host);
    held_results::start(host);
}

pub(super) async fn observe(host: &Host, seen: Seen) {
    let (thread, run) = match seen {
        Seen::Message { run, text, .. } => {
            let mut guards = host
                .bot_services()
                .guards
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(state) = guards.runs.get_mut(&run)
                && !state.first_settled
                && state.first_message.is_none()
            {
                // An engine's own directive line is not the session speaking.
                let text = goat2_contracts::leaf_directives::strip_leaf_directives(&text, false);
                if let Some(reply) = visible_bot_reply(&text) {
                    state.first_message = Some(reply.trim().to_owned());
                }
            }
            return;
        }
        Seen::Work { thread, run } => (thread, run),
        Seen::Cancelled { inputs } => {
            let mut guards = host
                .bot_services()
                .guards
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for input in &inputs {
                forget_cancelled(host, &mut guards, input);
            }
            return;
        }
    };
    let sealed = {
        let guards = host
            .bot_services()
            .guards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guards
            .runs
            .get(&run)
            .filter(|s| !s.first_settled)
            .and_then(|s| s.first_message.clone())
    };
    let Some(text) = sealed else {
        return;
    };
    // Under the thread's fence, as goat_send_to_user and the 55 s line write theirs.
    let fence = host.fence_lock(&thread);
    let _fenced = fence.lock().await;
    session_first(host, &thread, &run, text);
}

/// v1 commit(source session): the oldest message of the run still owed a receipt gets the
/// session's first line. Written under the guards lock, like [super::commit].
fn session_first(host: &Host, thread: &ThreadId, run: &RunId, text: String) {
    let mut guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Guards { pending, runs, .. } = &mut *guards;
    let Some(state) = runs.get_mut(run) else {
        return;
    };
    if state.first_settled {
        return;
    }
    state.first_settled = true;
    state.first_message = None;
    let Some(input) = state
        .inputs
        .iter()
        .find(|i| pending.get(*i).is_some_and(Pending::owes_receipt))
        .cloned()
    else {
        return;
    };
    let event = LogEvent::UserNotified(UserNotified {
        work: None,
        stall: None,
        webhook: None,
        run_id: Some(run.clone()),
        kind: NotifyKind::Ack,
        text: text.clone(),
        source: Some(Source::Session.wire()),
    });
    if let Err(err) = host.append(thread, vec![event]) {
        tracing::warn!(target: "goat2_host_core::bot::guards", %thread, %err, "session's first line not written");
        state.first_settled = false;
        state.first_message = Some(text);
        return;
    }
    state.acks += 1;
    state.ack = Some(text);
    if let Some(p) = pending.get_mut(&input) {
        p.receipt = Some(Source::Session);
    }
    cover_run(pending, &state.inputs);
}
