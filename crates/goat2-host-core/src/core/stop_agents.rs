//! `stop_agents` (lane C C5-12) on the real host: stop chosen agents of one thread, each fenced by
//! the run the client saw. The frame's rules are on [goat2_contracts::ClientFrame::StopAgents].
//!
//! A thread target uses a fenced cascading interrupt on that one child run
//! ([Host::interrupt_thread_cascading] with `hold_queue = true`): when the `expected_run_id`
//! matches the child's active run, it holds the child's queue, stops wait-mode children with held
//! queues, and walks active app-owned descendant threads under `child` (`Msg::Stop { hold: true }`).
//! When the fence does not match (`not_running`) or the target is invalid (`failed`), neither the
//! child nor any descendants are touched. `stopped` means the target's `run.finished` is written;
//! the command waits for that at most [super::HostOptions::stop_agents_wait] (10 s), all targets at
//! once, and answers `stopping` past it.
//!
//! A native target is a subagent or workflow inside the thread's own engine session, stopped with
//! [goat2_engine_api::EngineSession::stop_subagent]. Work the host knows to run is fenced on the run
//! that started it, which may have ended. Any other is fenced on the parent's active run: the
//! engine may not have reported it yet, and whether it belongs to this thread is the driver's answer.
//! `stopped` means the engine reported the end of the work within the same wait. A driver without
//! the call answers `unsupported`.

use futures_util::future::join_all;
use std::collections::{HashSet, VecDeque};

const MAX_DESCENDANT_DEPTH: usize = 16;
use goat2_contracts::{
    EngineDriver, LogEvent, RunId, StopAgentResult, StopAgentStatus, StopAgentTarget, ThreadId,
};
use goat2_engine_api::EngineError;
use goat2_engine_api::native_work::NativeTaskState;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use super::Host;
use crate::api::{CommandError, InterruptArgs, InterruptStatus, Reason, ThreadLive, command_error};

/// One `stop_agents`: one result per target, in request order. A parent that does not exist
/// answers thread_not_found and stops nothing.
pub(crate) async fn stop_agents(
    host: &Host,
    parent: &ThreadId,
    targets: Vec<StopAgentTarget>,
) -> Result<Vec<StopAgentResult>, CommandError> {
    let Some(parent_fold) = host.inner.store.fold(parent) else {
        return Err(command_error(
            Reason::ThreadNotFound,
            format!("thread {parent} not found"),
        ));
    };
    let deadline = Instant::now() + host.inner.opts.stop_agents_wait;
    let parent_run = parent_fold.active_run_id.clone();
    let stops = targets.into_iter().map(|target| {
        let parent_run = parent_run.clone();
        async move {
            let (status, run_id) = match &target {
                StopAgentTarget::Thread {
                    thread_id,
                    expected_run_id,
                } => stop_child(host, parent, thread_id, expected_run_id, deadline).await,
                StopAgentTarget::Native {
                    driver,
                    subagent_id,
                    expected_run_id,
                } => {
                    let fence = Native {
                        driver,
                        id: subagent_id,
                        expected: expected_run_id,
                        active: parent_run.as_ref(),
                    };
                    stop_native(host, parent, fence, deadline).await
                }
            };
            StopAgentResult {
                target,
                status,
                run_id,
            }
        }
    });
    Ok(join_all(stops).await)
}

/// A native target and what fences it.
struct Native<'a> {
    driver: &'a EngineDriver,
    id: &'a str,
    expected: &'a RunId,
    /// The parent's active run.
    active: Option<&'a RunId>,
}

/// Stop one native subagent or workflow of `parent`'s engine session, then wait for its end until
/// `deadline`.
async fn stop_native(
    host: &Host,
    parent: &ThreadId,
    target: Native<'_>,
    deadline: Instant,
) -> (StopAgentStatus, Option<RunId>) {
    // Subscribed before the stop, so the end of the work cannot be missed.
    let (mut live, _) = host.watch(parent);
    // Read before the fence: work the fence sees runs in this session or in none.
    let session = host
        .inner
        .sessions
        .lock()
        .expect("sessions")
        .get(parent)
        .map(|(_, session)| std::sync::Arc::clone(session));
    let Some(session) = session else {
        return (StopAgentStatus::NotRunning, None);
    };
    let known = match host.native_task(parent, target.id) {
        NativeTaskState::Running(task) => {
            if task.run_id.as_ref() != Some(target.expected) {
                return (StopAgentStatus::NotRunning, None);
            }
            if task.driver != *target.driver {
                return (StopAgentStatus::Failed, None);
            }
            true
        }
        NativeTaskState::Ended => return (StopAgentStatus::NotRunning, None),
        NativeTaskState::Unknown if target.active == Some(target.expected) => false,
        NativeTaskState::Unknown => return (StopAgentStatus::NotRunning, None),
    };
    let run = Some(target.expected.clone());
    match tokio::time::timeout_at(deadline, session.stop_subagent(target.id)).await {
        // The engine may still act on it: the client follows the work itself.
        Err(_) => return (StopAgentStatus::Stopping, run),
        Ok(Err(EngineError::Unsupported(_))) => return (StopAgentStatus::Unsupported, None),
        Ok(Err(error)) => {
            tracing::warn!(thread = %parent, %error, "a native subagent could not be stopped");
            return (StopAgentStatus::Failed, None);
        }
        Ok(Ok(())) => {}
    }
    // Only a reported end counts. Work the host never heard of has none it could see.
    if !known {
        return (StopAgentStatus::Stopping, run);
    }
    loop {
        let last = Instant::now() >= deadline;
        match host.native_task(parent, target.id) {
            NativeTaskState::Ended => return (StopAgentStatus::Stopped, run),
            NativeTaskState::Unknown => break,
            NativeTaskState::Running(_) if last => break,
            NativeTaskState::Running(_) => {}
        }
        if let Ok(Err(RecvError::Closed)) = tokio::time::timeout_at(deadline, live.recv()).await {
            break;
        }
    }
    (StopAgentStatus::Stopping, run)
}

/// A child thread target: fenced cascading interrupt on `expected` (holding its queue and stopping
/// active/wait-mode descendants with held queues), then wait for `child`'s `run.finished` until
/// `deadline`.
async fn stop_child(
    host: &Host,
    parent: &ThreadId,
    child: &ThreadId,
    expected: &RunId,
    deadline: Instant,
) -> (StopAgentStatus, Option<RunId>) {
    let is_child = host
        .inner
        .store
        .card(child)
        .is_some_and(|c| c.parent.as_ref().is_some_and(|p| p.thread_id == *parent));
    if !is_child {
        return (StopAgentStatus::Failed, None);
    }
    // Subscribed before the interrupt, so the run's run.finished cannot be missed.
    let (mut live, _) = host.watch(child);
    let args = InterruptArgs {
        thread_id: child.clone(),
        run_id: Some(expected.clone()),
        reason: None,
        // A person's action from the agents view (latestRunOutcome stopped_by_person).
        stopped_by: Some(goat2_contracts::StoppedBy::Person),
        stop_cascade: false,
        client_request_id: None,
    };
    match host.interrupt_thread_cascading(args, true).await {
        Err(_) => (StopAgentStatus::Failed, None),
        Ok(outcome) if outcome.status != InterruptStatus::Interrupted => {
            (StopAgentStatus::NotRunning, None)
        }
        Ok(outcome) => {
            let mut stopped: HashSet<ThreadId> = outcome.children_stopped.into_iter().collect();
            stop_descendants(host, parent, child, &mut stopped);
            let ended = finished(host, child, expected, &mut live, deadline).await;
            if ended {
                // Sweep once more after `run.finished` in case a descendant started during stopping.
                stop_descendants(host, parent, child, &mut stopped);
            }
            let status = if ended {
                StopAgentStatus::Stopped
            } else {
                StopAgentStatus::Stopping
            };
            (status, Some(expected.clone()))
        }
    }
}

fn stop_descendants(
    host: &Host,
    parent: &ThreadId,
    child: &ThreadId,
    stopped: &mut HashSet<ThreadId>,
) {
    let cards = host.inner.store.cards();
    let mut visited = HashSet::new();
    visited.insert(parent.clone());
    visited.insert(child.clone());
    let mut queue = VecDeque::new();
    queue.push_back((child.clone(), 0usize));

    while let Some((current_id, depth)) = queue.pop_front() {
        if depth >= MAX_DESCENDANT_DEPTH {
            continue;
        }
        for card in &cards {
            if card.archived_at.is_some() {
                continue;
            }
            if card
                .parent
                .as_ref()
                .is_none_or(|p| p.thread_id != current_id)
            {
                continue;
            }
            if !visited.insert(card.id.clone()) {
                continue;
            }
            if descendant_needs_stop(host, card) && stopped.insert(card.id.clone()) {
                host.send(&card.id, super::actor::Msg::StopCascade { hold: true });
            }
            queue.push_back((card.id.clone(), depth + 1));
        }
    }
}

fn descendant_needs_stop(host: &Host, card: &goat2_contracts::ThreadCard) -> bool {
    if card.archived_at.is_some() {
        return false;
    }
    if card.active_run_id.is_some()
        || matches!(
            card.status,
            goat2_contracts::ThreadStatus::Running
                | goat2_contracts::ThreadStatus::Queued
                | goat2_contracts::ThreadStatus::NeedsYou
        )
    {
        return true;
    }
    if host
        .runtime_of(&card.id)
        .is_some_and(|rt| rt.busy || rt.active_run.is_some())
    {
        return true;
    }
    host.inner
        .store
        .fold(&card.id)
        .is_some_and(|fold| fold.active_run_id.is_some() || !fold.queued_inputs.is_empty())
}

/// True once run `expected` of `id` has ended (its run.finished line, or the fold no longer has
/// it active), false if it is still active at `deadline`.
async fn finished(
    host: &Host,
    id: &ThreadId,
    expected: &RunId,
    live: &mut tokio::sync::broadcast::Receiver<ThreadLive>,
    deadline: Instant,
) -> bool {
    let ended = || {
        host.inner
            .store
            .fold(id)
            .is_none_or(|f| f.active_run_id.as_ref() != Some(expected))
    };
    if ended() {
        return true;
    }
    loop {
        match tokio::time::timeout_at(deadline, live.recv()).await {
            Err(_) => return ended(),
            Ok(Ok(ThreadLive::Line(line))) => {
                if matches!(&line.event, LogEvent::RunFinished(f) if f.run_id == *expected) {
                    return true;
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(RecvError::Lagged(_))) => {
                if ended() {
                    return true;
                }
            }
            Ok(Err(RecvError::Closed)) => return ended(),
        }
    }
}

#[cfg(test)]
#[path = "stop_agents_native_tests.rs"]
mod native_tests;
