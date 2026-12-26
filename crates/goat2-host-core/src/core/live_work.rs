//! The running native subagents and workflows of each thread, as its subscribers see them.
//!
//! The actor owns the list ([super::actor]) and hands the whole of it to [Host::publish_live_work].
//! This module keeps the newest one for subscribers that join later and sends changes as
//! [ThreadLive::LiveWork], at most one per [LIVE_WORK_EVERY] and thread. An empty list goes out at
//! once. Nothing here is stored: a restarted host starts with none.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use goat2_contracts::{
    EngineDriver, LiveWorkItem, RunId, ThreadId, ThreadLiveWork, TurnItem, TurnItemBody,
};
use tokio::time::Instant;

use super::{Host, ThreadLive, new_live};

/// The shortest time between two sends of one thread's live work.
pub(super) const LIVE_WORK_EVERY: Duration = Duration::from_millis(250);

/// Orders the lists of every thread. Never reused while the host runs.
static REVISIONS: AtomicU64 = AtomicU64::new(1);

/// Reported ends kept for whoever waits for one.
const ENDED_KEPT: usize = 64;

/// What a stop is fenced on.
#[derive(Clone)]
pub(super) struct NativeTask {
    pub(super) run_id: Option<RunId>,
    pub(super) driver: EngineDriver,
}

/// Where a task of a thread is.
pub(super) enum NativeTaskState {
    Running(NativeTask),
    /// The engine reported its end, or its session is gone.
    Ended,
    /// Never heard of, or no longer shown without a reported end.
    Unknown,
}

/// One thread's newest list and what is still to send of it.
#[derive(Default)]
pub(super) struct LiveWorkFeed {
    latest: Option<Arc<ThreadLiveWork>>,
    sent_at: Option<Instant>,
    /// `latest` was not sent yet.
    unsent: bool,
    /// A timer looks at `unsent` later.
    timer: bool,
    /// Every running task by its id, also the ones a frame leaves out.
    tasks: HashMap<String, NativeTask>,
    /// The newest tasks that ended and do not run again.
    ended: VecDeque<String>,
}

impl LiveWorkFeed {
    fn running(&self) -> Option<&Arc<ThreadLiveWork>> {
        self.latest.as_ref().filter(|work| !work.items.is_empty())
    }

    /// The thread's live entry must stay for it.
    pub(super) fn is_hot(&self) -> bool {
        self.unsent || self.running().is_some()
    }

    fn set(&mut self, items: Vec<LiveWorkItem>, ended: Vec<String>) {
        let task = |item: &LiveWorkItem| NativeTask {
            run_id: item.run_id.clone(),
            driver: item.driver.clone(),
        };
        self.tasks = items
            .iter()
            .map(|item| (item.task_id.clone(), task(item)))
            .collect();
        self.ended.extend(ended);
        self.ended.retain(|id| !self.tasks.contains_key(id));
        let extra = self.ended.len().saturating_sub(ENDED_KEPT);
        self.ended.drain(..extra);
        let revision = REVISIONS.fetch_add(1, Ordering::Relaxed);
        self.latest = Some(Arc::new(ThreadLiveWork::bounded(revision, items)));
        self.unsent = true;
    }

    /// How long the unsent list still has to wait. None: it can go now.
    fn wait(&self) -> Option<Duration> {
        if self.running().is_none() {
            return None;
        }
        let since = self.sent_at?.elapsed();
        LIVE_WORK_EVERY
            .checked_sub(since)
            .filter(|wait| !wait.is_zero())
    }
}

impl Host {
    /// Take secrets and invalid cards out of a text an engine reported about its running work.
    pub(super) fn clean_live_text(&self, text: &mut String) {
        *text = crate::secrets::redact::redact_text(text);
        *text = self.inner.secrets.approval_values().redact(text);
        goat2_host_kit::genui_sanitize::sanitize_string_in_place(text);
    }

    /// The workflow of a subagent item, counted, bounded and redacted before the item is stored or
    /// sent. The lists are shortened first, so only what is kept gets redacted, and the texts are cut
    /// last, so no secret is cut in half before it is recognised.
    pub(super) fn clean_item_workflow(&self, item: &mut TurnItem) {
        if let TurnItemBody::Subagent {
            workflow: Some(workflow),
            ..
        } = &mut item.body
        {
            workflow.limit_lists();
            workflow.for_each_text(|text| self.clean_live_text(text));
            workflow.normalize();
        }
    }

    /// `work` as it may leave the host now: a value registered after the text arrived is replaced
    /// too, and only then are the texts cut to their limits, so no part of one is left where a text
    /// ends. Call it under the publication guard, held until the work is sent.
    fn outgoing_work(&self, work: &ThreadLiveWork) -> Arc<ThreadLiveWork> {
        let approvals = self.inner.secrets.approval_values();
        let mut work = work.clone();
        for item in &mut work.items {
            if !approvals.is_empty() {
                item.for_each_text(|text| *text = approvals.redact(text));
            }
            item.normalize();
        }
        Arc::new(work)
    }

    /// What runs in `id` now, or None when nothing does.
    pub fn live_work(&self, id: &ThreadId) -> Option<Arc<ThreadLiveWork>> {
        let _publication = self.inner.secrets.approval_values().publication();
        let latest = {
            let live = self.inner.live.lock().expect("live");
            live.get(id)?.live_work.running().cloned()
        };
        latest.map(|work| self.outgoing_work(&work))
    }

    pub(super) fn native_task(&self, id: &ThreadId, task_id: &str) -> NativeTaskState {
        let live = self.inner.live.lock().expect("live");
        let Some(feed) = live.get(id).map(|entry| &entry.live_work) else {
            return NativeTaskState::Unknown;
        };
        match feed.tasks.get(task_id) {
            Some(task) => NativeTaskState::Running(task.clone()),
            None if feed.ended.iter().any(|ended| ended == task_id) => NativeTaskState::Ended,
            None => NativeTaskState::Unknown,
        }
    }

    /// `items` (redacted, with whole texts, in start order) is all native work of `id` that runs now. `ended` names
    /// tasks the engine reported the end of since the last call.
    pub(super) fn publish_live_work(
        &self,
        id: &ThreadId,
        items: Vec<LiveWorkItem>,
        ended: Vec<String>,
    ) {
        {
            let mut live = self.inner.live.lock().expect("live");
            let known = live.get(id).is_some_and(|entry| entry.live_work.is_hot());
            if items.is_empty() && !known {
                return;
            }
            let entry = live.entry(id.clone()).or_insert_with(new_live);
            entry.live_work.set(items, ended);
        }
        let Some(mut wait) = self.send_live_work(id, false) else {
            return;
        };
        let (inner, id) = (Arc::downgrade(&self.inner), id.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(wait).await;
                let Some(inner) = inner.upgrade() else { return };
                match (Host { inner }).send_live_work(&id, true) {
                    Some(more) => wait = more,
                    None => return,
                }
            }
        });
    }

    /// Send the unsent list of `id` when it is due. Else how long the caller, as the thread's one
    /// timer, must wait before it asks again.
    fn send_live_work(&self, id: &ThreadId, from_timer: bool) -> Option<Duration> {
        let _publication = self.inner.secrets.approval_values().publication();
        let mut live = self.inner.live.lock().expect("live");
        let entry = live.get_mut(id)?;
        let feed = &mut entry.live_work;
        if from_timer {
            feed.timer = false;
        }
        let latest = feed.latest.clone().filter(|_| feed.unsent)?;
        if let Some(wait) = feed.wait() {
            // Another call may have started a timer already.
            return (!std::mem::replace(&mut feed.timer, true)).then_some(wait);
        }
        feed.unsent = false;
        feed.sent_at = Some(Instant::now());
        let _ = entry
            .tx
            .send(ThreadLive::LiveWork(self.outgoing_work(&latest)));
        None
    }
}

#[cfg(test)]
#[path = "live_work_tests.rs"]
pub(super) mod tests;
