//! The running native subagents and workflows of each thread, as its subscribers see them.
//!
//! The actor owns the list ([super::actor]) and hands the whole of it to [Host::publish_live_work].
//! This module keeps the newest one for subscribers that join later and sends changes as
//! [ThreadLive::LiveWork], at most one per [LIVE_WORK_EVERY] and thread. An empty list goes out at
//! once. Nothing here is stored: a restarted host starts with none.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use goat2_contracts::{LiveWorkItem, ThreadId, ThreadLiveWork, TurnItem, TurnItemBody};
use tokio::time::Instant;

use super::{Host, ThreadLive, new_live};

/// The shortest time between two sends of one thread's live work.
pub(super) const LIVE_WORK_EVERY: Duration = Duration::from_millis(250);

/// Orders the lists of every thread. Never reused while the host runs.
static REVISIONS: AtomicU64 = AtomicU64::new(1);

/// One thread's newest list and what is still to send of it.
#[derive(Default)]
pub(super) struct LiveWorkFeed {
    latest: Option<Arc<ThreadLiveWork>>,
    sent_at: Option<Instant>,
    /// `latest` was not sent yet and a timer will send it.
    unsent: bool,
}

impl LiveWorkFeed {
    fn running(&self) -> Option<&Arc<ThreadLiveWork>> {
        self.latest.as_ref().filter(|work| !work.items.is_empty())
    }

    /// The thread's live entry must stay for it.
    pub(super) fn is_hot(&self) -> bool {
        self.unsent || self.running().is_some()
    }

    /// The list to send now, if the timer still has one.
    fn take_unsent(&mut self) -> Option<Arc<ThreadLiveWork>> {
        if !std::mem::take(&mut self.unsent) {
            return None;
        }
        self.sent_at = Some(Instant::now());
        self.latest.clone()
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

    /// What runs in `id` now, or None when nothing does.
    pub fn live_work(&self, id: &ThreadId) -> Option<Arc<ThreadLiveWork>> {
        let live = self.inner.live.lock().expect("live");
        live.get(id)?.live_work.running().cloned()
    }

    /// One running task of `id`.
    pub(super) fn live_work_item(&self, id: &ThreadId, task_id: &str) -> Option<LiveWorkItem> {
        let work = self.live_work(id)?;
        work.items
            .iter()
            .find(|work| work.task_id == task_id)
            .cloned()
    }

    /// `items` (normalized, in start order) is all native work of `id` that runs now.
    pub(super) fn publish_live_work(&self, id: &ThreadId, mut items: Vec<LiveWorkItem>) {
        // A value registered since the text arrived is replaced too, and none registers in between.
        let approvals = self.inner.secrets.approval_values();
        let _publication = approvals.publication();
        if !approvals.is_empty() {
            for item in &mut items {
                item.for_each_text(|text| *text = approvals.redact(text));
            }
        }
        let mut live = self.inner.live.lock().expect("live");
        if items.is_empty() && live.get(id).is_none_or(|entry| !entry.live_work.is_hot()) {
            return;
        }
        let entry = live.entry(id.clone()).or_insert_with(new_live);
        let ended = items.is_empty();
        let revision = REVISIONS.fetch_add(1, Ordering::Relaxed);
        let feed = &mut entry.live_work;
        feed.latest = Some(Arc::new(ThreadLiveWork::bounded(revision, items)));
        let wait = feed
            .sent_at
            .and_then(|at| LIVE_WORK_EVERY.checked_sub(at.elapsed()))
            .filter(|wait| !ended && !wait.is_zero());
        let Some(wait) = wait else {
            feed.unsent = true;
            if let Some(work) = feed.take_unsent() {
                let _ = entry.tx.send(ThreadLive::LiveWork(work));
            }
            return;
        };
        if std::mem::replace(&mut feed.unsent, true) {
            return;
        }
        let (inner, id) = (Arc::downgrade(&self.inner), id.clone());
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let Some(inner) = inner.upgrade() else { return };
            let mut live = inner.live.lock().expect("live");
            if let Some(entry) = live.get_mut(&id)
                && let Some(work) = entry.live_work.take_unsent()
            {
                let _ = entry.tx.send(ThreadLive::LiveWork(work));
            }
        });
    }
}

#[cfg(test)]
#[path = "live_work_tests.rs"]
pub(super) mod tests;
