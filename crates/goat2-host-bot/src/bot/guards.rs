//! Receipt guards for a person's message to a bot (PRD bot-reply.md, part2 done criterion 3).
//!
//! Every message a person sends a bot gets one receipt: the bot's own `goat_send_to_user` ack or
//! result (`session`), else at 20 s a host progress line (`fallback`) unless the session is
//! already composing its answer, else at 55 s the fixed line (`fixed`). A run that ends with a
//! final answer but no `result` sends that answer as the result.
//! Results of background work the bot has not told the person are held across a restart
//! ([held_results]).
//!
//! Lifted from GOAT v1 (goat origin/dev 916b5ccc1b2):
//! - `channels/ChannelSessionFirst.ts:59-62` ACK_MS 20_000, FIXED_LINE_MS 55_000,
//!   CHECK_INTERVAL_MS 5_000; check() skips a session that is answering or composing; one
//!   receipt per message (commit only while no receipt is committed); from 55 s the fixed line
//!   owns the receipt.
//! - `channels/channelSessionProgress.ts` sessionProgress (answering / composing / working with
//!   the last 3 steps of 120 chars / queued) and workStep wording.
//! - `channels/channelCopy.ts:10` sessionWorking, verbatim.
//! - `channels/channelSessionReceipt.ts` sessionFinalText: a final answer that repeats the
//!   session's first line sends only what follows.
//! - `channels/ChannelSessionFirst.ts:393-416` (observe) with `channelSessionReceipt.ts`
//!   sealedSessionReceipt: the session's first top-level assistant message of the run is the
//!   message's receipt (source session) once a later item of the run that is neither a message
//!   nor reasoning shows it was not the final answer. So a session that writes "I'll check the
//!   logs" and goes on to work acks the person even when it never calls goat_send_to_user.
//!
//! Adapted: v1's 20 s line is written by the reception model from progressSummary; GOAT 2 has
//! no reception model, so the host writes the line from the same progress facts, told as kinds
//! of work in plain words ([Step]): the session's raw commands, tool names, paths and search
//! text never reach the person (argv can hold secrets). Not carried:
//! deadlines across a restart (quitting the app ends the work, PART1 fixed decision). v1 seals
//! the message when the next item exists; the GOAT 2 log records items when they complete, so
//! the next item seals it when that item completes.
//!
//! A message the person cancels while it waits in the queue (`input.changed {cancelled: true}`,
//! from any cancel path) will never run: its guard ends without a line ([Cancelled]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

#[cfg(test)]
use goat2_contracts::RunOutcome;
use goat2_contracts::{
    InputId, LogEvent, NotificationSource, NotifyKind, RunId, ThreadId, TurnItemBody, UserNotified,
};

use crate::bot::HostBots as _;
use crate::core::Host;
use goat2_host_kit::push::silence::visible_bot_reply;

use super::receipt_lang::ReceiptLang;
pub use goat2_host_core::bot::guards::GuardOptions;

/// v1 CHANNEL_COPY.sessionWorking.
pub const SESSION_WORKING: &str = "Working on it — I'll reply here.";
const STEPS_TOLD: usize = 3;
/// The most result messages (bubbles) one message of the person gets in a run: one short reply,
/// or a short lead-in plus a separate draft, report or code to copy (GOAT 2, owner 2026-12-05).
/// A run with no person's message (a worker's wake) sends at most as many.
pub const MAX_RESULT_BUBBLES: usize = 3;

/// Who wrote a receipt (v1 commit source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Session,
    Fallback,
    Fixed,
}

impl Source {
    /// `UserNotified.source`.
    pub fn wire(self) -> NotificationSource {
        match self {
            Self::Session => NotificationSource::Session,
            Self::Fallback => NotificationSource::Fallback,
            Self::Fixed => NotificationSource::Fixed,
        }
    }
}

#[derive(Debug, Clone)]
struct Pending {
    thread: ThreadId,
    accepted: Instant,
    run: Option<RunId>,
    /// The line that took this message's receipt slot ([may_send] grants one ack per slot).
    receipt: Option<Source>,
    /// A line of its run already told the person ([cover_run]), so the host writes none of its own.
    /// Taken back when the message leaves that run ([unbind]).
    covered: bool,
    /// The language the person wrote in: the host's wait lines use it (#4245).
    lang: ReceiptLang,
}

impl Pending {
    /// Whether the person still waits for a sign that this message arrived.
    fn owes_receipt(&self) -> bool {
        self.receipt.is_none() && !self.covered
    }
}

/// One line is the receipt of every message its run carries: a burst of steers gets one.
fn cover_run(pending: &mut HashMap<InputId, Pending>, inputs: &[InputId]) {
    for id in inputs {
        if let Some(p) = pending.get_mut(id) {
            p.covered = true;
        }
    }
}

/// What a bot run owes: the person's messages it carries and which got their result.
#[derive(Debug, Clone, Default)]
struct RunState {
    inputs: Vec<InputId>,
    answered: Vec<InputId>,
    /// The messages the run carried when its last result was written. One result can answer them all,
    /// so none of them gets [SESSION_NO_REPLY]; only `answered` decides about a real final answer.
    heard: Vec<InputId>,
    /// Result messages each answered message got ([MAX_RESULT_BUBBLES]).
    bubbles: HashMap<InputId, usize>,
    results: usize,
    acks: usize,
    /// The session's last ack line (sessionFinalText).
    ack: Option<String>,
    /// The run's first top-level assistant message, not yet sent as a receipt (v1 observe).
    first_message: Option<String>,
    /// The first message was looked at (sent, or a receipt already existed): later messages of
    /// the run are never receipts.
    first_settled: bool,
}

/// Per-host guard state.
#[derive(Debug, Default)]
pub struct Guards {
    pending: HashMap<InputId, Pending>,
    runs: HashMap<RunId, RunState>,
    promise_nudged_chains: HashMap<ThreadId, ChainState>,
    scheduled_runs: HashSet<RunId>,
    fast_tier_runs: HashSet<RunId>,
    /// Reply sinks set on inputs and runs ([reply_sink]).
    sinks: reply_sink::Sinks,
    /// The person's replies owed after internal runs ([reply_sink]).
    obligations: reply_sink::Stored<goat2_host_ports::bot::reply_sink::ReplyObligations>,
    /// Internal marks of inputs not yet run ([reply_sink]).
    marks: reply_sink::Stored<goat2_host_ports::bot::reply_sink::InputMarks>,
    /// Results of background work the person has not been told ([held_results]).
    held: reply_sink::Stored<goat2_host_ports::bot::held_results::HeldResults>,
    /// Threads whose held results a task looks after.
    held_watched: HashSet<ThreadId>,
}

mod finish;
pub mod held_results;
mod observer;
mod policy_stop;
mod promise;
pub mod reply_sink;
mod timer;

pub(crate) use finish::run_finished;
pub use finish::{SESSION_FAILED, SESSION_NO_REPLY};
#[cfg(test)]
use finish::{answer_text, retry_line};
use finish::{work_handed_on, write_later};
pub use held_results::{format_child_fallback, watch_child_report};
#[cfg(test)]
use observer::observe;
pub use observer::seen_batches;
pub(crate) use observer::{Seen, observed, start};
use policy_stop::PolicyStop;
pub use promise::{check_promise, mark_fast_tier, schedule_created, schedule_finished};
#[doc(hidden)]
pub use timer::replay_commit_after_unbind;
#[cfg(test)]
use timer::{Checked, Committed, check, commit, commit_at, fixed, queued_at};
pub use timer::{Progress, Step, final_text, progress_line, watch, work_step};

#[derive(Debug)]
struct ChainState {
    anchor: InputId,
    nudged: bool,
    noticed: bool,
}
const MAX_PROMISE_CHAINS: usize = 1024;

/// Inputs of a bot thread a log line cancelled (`input.changed {cancelled: true}`), noted while
/// that line is published ([observed]), so no guard writes a line for them after the cancel is
/// on disk ([timer::commit], [forget_cancelled]). Its own lock, never held while the guards lock
/// is taken: [observed] runs inside an append the guards lock may be holding. Bounded: cancelled
/// inputs no guard watched (a worker's report, a wake) leave oldest first.
#[derive(Debug, Default)]
pub struct Cancelled {
    order: VecDeque<InputId>,
    ids: HashSet<InputId>,
}
const MAX_CANCELLED: usize = 1024;

impl Cancelled {
    fn note(&mut self, id: &InputId) {
        if !self.ids.insert(id.clone()) {
            return;
        }
        self.order.push_back(id.clone());
        while self.order.len() > MAX_CANCELLED {
            if let Some(old) = self.order.pop_front() {
                self.ids.remove(&old);
            }
        }
    }

    fn take(&mut self, id: &InputId) -> bool {
        if !self.ids.remove(id) {
            return false;
        }
        self.order.retain(|i| i != id);
        true
    }
}

/// Whether a published line cancelled this input. Read inside the append's publication order, so
/// a cancel appended before the receipt line is always seen ([timer::commit]).
fn is_cancelled(host: &Host, input: &InputId) -> bool {
    host.bot_services()
        .cancelled
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .ids
        .contains(input)
}

/// Under the guards lock: when this message was cancelled, its guard ends here (no line).
fn forget_cancelled(host: &Host, guards: &mut Guards, input: &InputId) -> bool {
    let cancelled = host
        .bot_services()
        .cancelled
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take(input);
    if cancelled && let Some(p) = guards.pending.remove(input) {
        // A queued message is in no run; one a start carried leaves that run's list too.
        if let Some(run) = p.run {
            forget_inputs(guards, &run, std::slice::from_ref(input));
        }
    }
    cancelled
}

fn stale_promise_nudge(
    lines: &[goat2_contracts::LogLine],
    run: &RunId,
    queued_human: bool,
) -> bool {
    if queued_human {
        return true;
    }
    let Some(finished) = lines
        .iter()
        .position(|line| matches!(&line.event, LogEvent::RunFinished(f) if &f.run_id == run))
    else {
        return true;
    };
    lines[finished + 1..]
        .iter()
        .any(|line| matches!(&line.event, LogEvent::InputAccepted(input) if input.from.is_human()))
}

pub(crate) fn nudge_is_stale(host: &Host, thread: &ThreadId, run: &RunId) -> bool {
    let Some(fold) = host.store().fold(thread) else {
        return true;
    };
    let Ok(lines) = host.store().read_after(thread, 0) else {
        return true;
    };
    stale_promise_nudge(
        &lines,
        run,
        fold.queued_inputs
            .iter()
            .any(|input| input.source.is_human()),
    )
}

fn reset_promise_chain(guards: &mut Guards, thread: &ThreadId, anchor: InputId) {
    if !guards.promise_nudged_chains.contains_key(thread)
        && guards.promise_nudged_chains.len() >= MAX_PROMISE_CHAINS
        && let Some(old) = guards.promise_nudged_chains.keys().next().cloned()
    {
        guards.promise_nudged_chains.remove(&old);
    }
    guards
        .promise_nudged_chains
        .insert(thread.clone(), ChainState::new(anchor));
}

#[derive(Debug, PartialEq, Eq)]
enum PromiseAction {
    Nudge,
    Notice,
    None,
}

impl ChainState {
    fn new(anchor: InputId) -> Self {
        Self {
            anchor,
            nudged: false,
            noticed: false,
        }
    }
    fn violation(&mut self) -> PromiseAction {
        if !self.nudged {
            self.nudged = true;
            PromiseAction::Nudge
        } else if !self.noticed {
            self.noticed = true;
            PromiseAction::Notice
        } else {
            PromiseAction::None
        }
    }
}

/// The inputs a run carries (start or accepted steer).
pub(crate) fn bind(host: &Host, run: &RunId, inputs: &[InputId]) {
    reply_sink::bind_marks(host, run, inputs);
    held_results::bind(host, run, inputs);
    let mut guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut bound = Vec::new();
    for id in inputs {
        if let Some(p) = guards.pending.get_mut(id) {
            p.run = Some(run.clone());
            bound.push(id.clone());
        }
    }
    // Only runs that carry a person's message to a bot keep state (no entry for other threads).
    if bound.is_empty() {
        return;
    }
    let state = guards.runs.entry(run.clone()).or_default();
    for id in bound {
        if !state.inputs.contains(&id) {
            state.inputs.push(id);
        }
    }
}

/// The start or steer that carried these inputs was not taken: they wait in the queue again
/// (their guard goes on as queued, a receipt already sent stays).
pub(crate) fn unbind(host: &Host, run: &RunId, inputs: &[InputId]) {
    held_results::unbind(host, run, inputs);
    let mut guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for id in inputs {
        if let Some(p) = guards.pending.get_mut(id)
            && p.run.as_ref() == Some(run)
        {
            p.run = None;
            p.covered = false;
        }
    }
    forget_inputs(&mut guards, run, inputs);
}

/// These inputs will never run (refused for good, or held behind a resend request the person
/// answers): their guards end without a line.
pub(crate) fn drop_inputs(host: &Host, run: &RunId, inputs: &[InputId]) {
    held_results::unbind(host, run, inputs);
    let mut guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for id in inputs {
        guards.pending.remove(id);
    }
    forget_inputs(&mut guards, run, inputs);
}

fn forget_inputs(guards: &mut Guards, run: &RunId, inputs: &[InputId]) {
    if let Some(state) = guards.runs.get_mut(run) {
        state.inputs.retain(|i| !inputs.contains(i));
        state.answered.retain(|i| !inputs.contains(i));
        state.heard.retain(|i| !inputs.contains(i));
        state.bubbles.retain(|i, _| !inputs.contains(i));
        if state.inputs.is_empty() && state.acks == 0 && state.results == 0 {
            guards.runs.remove(run);
        }
    }
}

/// Scheduled system turns have one result slot. A tool may run before the
/// watcher has seen RunStarted, so also match the active input in that window.
pub(crate) fn is_firing(host: &Host, run: &RunId) -> bool {
    let pending: Vec<_> = {
        let active = host
            .scheduled_tasks()
            .active_runs()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active
            .values()
            .any(|firing| firing.run_id.as_ref() == Some(run))
        {
            return true;
        }
        active
            .values()
            .filter(|firing| firing.run_id.is_none())
            .filter_map(|firing| Some((firing.thread_id.clone(), firing.input_id.clone()?)))
            .collect()
    };
    pending.into_iter().any(|(thread, input)| {
        host.store().fold(&thread).is_some_and(|fold| {
            fold.active_run_id.as_ref() == Some(run) && fold.active_run_input_ids.contains(&input)
        })
    })
}

/// Whether `goat_send_to_user` may send `kind` for a bot run now (under the fence). A bot run
/// can carry several messages (steered in), so the Part 1 "once per run per kind" becomes once
/// per message: an ack while a message of the run has no receipt. A result answers a message
/// that has none yet; once every message has one, a further result is another bubble of the
/// newest answered message, up to [MAX_RESULT_BUBBLES] each. A run with no person's message (a
/// worker's wake) sends one ack and up to [MAX_RESULT_BUBBLES] results, or one result for a routine.
pub(crate) fn may_send(host: &Host, run: &RunId, kind: NotifyKind) -> bool {
    let guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // An internal execution never writes to the person, whatever it asks ([reply_sink]).
    if !reply_sink::sink_in(&guards, run).allows(reply_sink::DeliveryTarget::UserChat) {
        return false;
    }
    let state = guards.runs.get(run).cloned().unwrap_or_default();
    if state.inputs.is_empty() {
        drop(guards);
        return match kind {
            NotifyKind::Ack => state.acks == 0,
            NotifyKind::Result => {
                state.results == 0 || (state.results < MAX_RESULT_BUBBLES && !is_firing(host, run))
            }
            // A kind this host does not know is never sent (never grants a line); a notice is the
            // host's own (the watchdog), never a session's.
            NotifyKind::Notice | NotifyKind::Unknown(_) => false,
        };
    }
    match kind {
        NotifyKind::Ack => state
            .inputs
            .iter()
            .any(|i| guards.pending.get(i).is_some_and(|p| p.receipt.is_none())),
        NotifyKind::Result => {
            state.inputs.iter().any(|i| !state.answered.contains(i))
                || state.answered.last().is_some_and(|newest| {
                    state.bubbles.get(newest).copied().unwrap_or(1) < MAX_RESULT_BUBBLES
                })
        }
        NotifyKind::Notice | NotifyKind::Unknown(_) => false,
    }
}

/// The session sent a line for `run` (under the fence, after it was written).
pub(crate) fn sent(host: &Host, thread: &ThreadId, run: &RunId, kind: NotifyKind, text: &str) {
    let mut guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let is_result = kind == NotifyKind::Result;
    let Guards { pending, runs, .. } = &mut *guards;
    let state = runs.entry(run.clone()).or_default();
    // Each line answers one message, the oldest still owed it (a run carries several messages
    // when the person's later ones were steered in).
    let receipted = |id: &InputId| pending.get(id).is_none_or(|p| p.receipt.is_some());
    let satisfied = match kind {
        NotifyKind::Ack => {
            state.acks += 1;
            state.ack = Some(text.to_owned());
            // The session's own ack: its first message is no longer a receipt.
            state.first_settled = true;
            state.first_message = None;
            state.inputs.iter().find(|i| !receipted(i)).cloned()
        }
        NotifyKind::Result => {
            state.results += 1;
            // The session answered: its first message is no longer a receipt either, so a tool
            // call after this result never seals an earlier message as a late ack.
            state.first_settled = true;
            state.first_message = None;
            let next = state
                .inputs
                .iter()
                .find(|i| !state.answered.contains(i))
                .cloned();
            if let Some(id) = &next {
                state.answered.push(id.clone());
                state.bubbles.insert(id.clone(), 1);
            } else if let Some(newest) = state.answered.last() {
                // Another bubble of the newest answered message.
                *state.bubbles.entry(newest.clone()).or_insert(1) += 1;
            }
            state.heard.clone_from(&state.inputs);
            next
        }
        NotifyKind::Notice | NotifyKind::Unknown(_) => return,
    };
    cover_run(pending, &state.inputs);
    if let Some(id) = satisfied
        && let Some(p) = pending.get_mut(&id)
        && p.receipt.is_none()
    {
        p.receipt = Some(Source::Session);
    }
    if is_result {
        drop(guards);
        held_results::answered(host, thread, run);
    }
}

/// How many messages and runs the guards track now (tests).
#[doc(hidden)]
pub fn tracked(host: &Host) -> (usize, usize) {
    let guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guards.pending.len(), guards.runs.len())
}

/// Person messages still owed a receipt: no session line and no host line yet (tests).
pub fn owed(host: &Host) -> usize {
    let guards = host
        .bot_services()
        .guards
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guards.pending.values().filter(|p| p.owes_receipt()).count()
}

#[cfg(test)]
pub(super) mod tests;
