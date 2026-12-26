//! Actor methods: the native subagents and workflows that run now, with or without a running turn.
//!
//! [Actor::live_subagents] decides what keeps the engine alive. [Actor::live_work] is what people see
//! of the same work, plus subagents of the running turn that so far have only an item. Those join
//! the first when their turn completes without them. The state itself is in
//! [goat2_engine_api::native_work].

use goat2_contracts::{ItemId, LiveWorkItem, TurnItem, TurnItemStatus};
use goat2_engine_api::SubagentUpdateDetail;
use goat2_engine_api::native_work::{NewWork, Update, WorkChange, settle_row};

use super::*;

impl Actor {
    /// The run of `turn_id` in this session, also after it ended.
    fn run_of_turn(&self, turn_id: &str) -> Option<RunId> {
        let known = self.turn_runs.iter().rev().find(|(t, _)| t == turn_id);
        known.map(|(_, run)| run.clone())
    }

    /// The run a started item belongs to: the running one, or the ended run of a native subagent
    /// that still works. None: nobody waits for this item, so it is not shown.
    pub(super) fn run_of_started_item(&self, turn_id: &str, item: &TurnItem) -> Option<RunId> {
        if let Phase::Running(run) = &self.phase
            && run.turn_id == turn_id
        {
            return Some(run.run_id.clone());
        }
        if is_terminal(item.status.clone()) || self.cut_items.contains_key(&item.id) {
            return None;
        }
        let background = match &item.body {
            TurnItemBody::Subagent { subagent_id, .. } => !self.end_reported(subagent_id),
            _ => (item.parent_item_id.as_ref()).is_some_and(|id| self.live_work.runs_item(id)),
        };
        background.then(|| self.run_of_turn(turn_id)).flatten()
    }

    fn end_reported(&self, subagent_id: &str) -> bool {
        let known = self.live_subagents.get(subagent_id);
        known.is_some_and(|known| known.ended.is_some())
    }

    /// A native subagent's item started. Outside its turn it also keeps the engine alive, as an
    /// update does.
    pub(super) fn note_started_work(&mut self, turn_id: &str, item: &TurnItem) {
        self.started_rows.note(item, self.active_run_id().as_ref());
        let TurnItemBody::Subagent { subagent_id, .. } = &item.body else {
            return;
        };
        // A start that arrives after its end was reported starts nothing.
        if self.end_reported(subagent_id) || is_terminal(item.status.clone()) {
            return;
        }
        if !matches!(&self.phase, Phase::Running(run) if run.turn_id == turn_id) {
            self.live_subagents
                .entry(subagent_id.clone())
                .or_insert_with(|| LiveSubagent::of(turn_id));
        }
        let (new, now) = (self.new_work(), crate::util::now_rfc3339());
        let clean = |text: &mut String| self.host.clean_live_text(text);
        let changed = self.live_work.start(item, new, &now, clean);
        self.live_work_changed(changed);
    }

    /// Progress of an unfinished native subagent: live only (`thread_live_work`), not stored (PRD
    /// storage.md: no progress updates in the log). The finished subagent arrives as an item. A
    /// running one keeps the engine from being idle-stopped.
    pub(super) fn on_subagent_update(
        &mut self,
        turn_id: Option<String>,
        subagent_id: String,
        status: TurnItemStatus,
        title: Option<String>,
        progress: Option<String>,
        detail: Option<Box<SubagentUpdateDetail>>,
    ) {
        let running = match &self.phase {
            Phase::Running(run) if !run.turn_id.is_empty() => Some(run.turn_id.clone()),
            _ => None,
        };
        self.started_rows.report(&subagent_id, &status);
        if is_terminal(status.clone()) {
            self.end_live_work(&subagent_id);
            // Ended, but its finished item comes separately: keep its origin and the
            // idle protection until that item is recorded, or until the grace runs out.
            // A subagent first heard of at its end gets the same hold.
            let live = self
                .live_subagents
                .entry(subagent_id)
                .or_insert_with(|| LiveSubagent {
                    origin: turn_id.or(running),
                    ended: None,
                });
            live.ended.get_or_insert_with(Instant::now);
            if matches!(self.phase, Phase::Idle)
                && self.live_subagents.values().all(|s| s.ended.is_some())
            {
                self.arm_idle();
            }
            return;
        }
        // The subagent's origin turn: the one an update names; for a first update
        // without one, the turn running now (drivers report a subagent during the
        // turn that started it); with no turn running it stays unknown, which
        // stops all eviction while it lives. A later named turn replaces it.
        let known = self
            .live_subagents
            .entry(subagent_id.clone())
            .or_insert_with(|| LiveSubagent {
                origin: turn_id.clone().or(running),
                ended: None,
            });
        known.ended = None;
        if turn_id.is_some() {
            known.origin = turn_id;
        }
        let origin = known.origin.clone();
        let update = Update {
            run_id: origin.and_then(|turn| self.run_of_turn(&turn)),
            status,
            title,
            progress,
            detail,
        };
        let (new, now) = (self.new_work(), crate::util::now_rfc3339());
        let clean = |text: &mut String| self.host.clean_live_text(text);
        let apply = |work: &mut LiveWorkItem| update.apply(work);
        let changed = (self.live_work).change(&subagent_id, new, &now, clean, apply);
        self.live_work_changed(changed);
    }

    /// What work heard of now belongs to. Outside any turn it is shown on the session's latest run.
    fn new_work(&self) -> Option<NewWork> {
        let latest = || self.turn_runs.back().map(|(_, run)| run.clone());
        Some(NewWork {
            driver: self.session.as_ref()?.engine_ref.driver.clone(),
            run_id: self.active_run_id().or_else(latest),
        })
    }

    fn live_work_changed(&self, change: WorkChange) {
        match change {
            WorkChange::Same => {}
            WorkChange::Changed => self.publish_live_work(Vec::new()),
            WorkChange::Full => {
                tracing::warn!(thread = %self.id, "too many running native subagents to show");
            }
        }
    }

    /// The engine reported the end of the task. Its finished item tells the rest.
    pub(super) fn end_live_work(&mut self, task_id: &str) {
        let ended = self.live_work.retain(|work| work.task_id != task_id);
        if !ended.is_empty() {
            self.publish_live_work(ended);
        }
    }

    /// The run of `turn_id` ended. Work known only from its item runs on when the turn completed
    /// without that item, and keeps the engine alive from here as an update would. A turn cut short
    /// can leave the item of an abandoned call open, so there it is no longer shown. That is no
    /// reported end.
    pub(super) fn end_turn_live_work(&mut self, turn_id: &str, completed: bool) {
        let live = &mut self.live_subagents;
        if completed {
            for work in self.live_work.items() {
                live.entry(work.task_id.clone())
                    .or_insert_with(|| LiveSubagent::of(turn_id));
            }
        } else if !(self
            .live_work
            .retain(|work| live.contains_key(&work.task_id)))
        .is_empty()
        {
            self.publish_live_work(Vec::new());
        }
        let live = &self.live_subagents;
        self.started_rows.end_turn(|task| runs(live, task));
    }

    /// The session is gone, and its tasks with it. Returns the ends of their rows.
    pub(super) fn end_session_live_work(&mut self) -> Vec<LogEvent> {
        let (active, live) = (self.active_run_id(), &self.live_subagents);
        let rows = (self.started_rows).end_session(active.as_ref(), |task| runs(live, task));
        let rows = self.end_rows(rows);
        self.live_subagents.clear();
        let ended = self.live_work.retain(|_| false);
        if !ended.is_empty() {
            self.publish_live_work(ended);
        }
        rows
    }

    /// Native work of `turn_id` ended: the rows it started outside the turn end too.
    pub(super) fn end_child_rows(
        &mut self,
        turn_id: &str,
        task_id: &str,
        item_id: Option<&ItemId>,
    ) -> Vec<LogEvent> {
        let Some(run) = self.run_of_turn(turn_id) else {
            return Vec::new();
        };
        let gone = self.started_rows.take_children(&run, task_id, item_id);
        for row in &gone {
            // As for a stream the run's end cut: its late item is not stored a second time. Only a
            // native subagent may complete again under its id.
            if !matches!(row.body, TurnItemBody::Subagent { .. }) {
                self.cut_items.insert(row.id.clone(), turn_id.to_owned());
            }
        }
        self.end_rows(gone)
    }

    /// Subagents whose finished item never came are forgotten: their rows end as the engine
    /// reported.
    pub(super) fn end_forgotten_rows(&mut self, tasks: Vec<(String, Option<String>)>) {
        let mut events = Vec::new();
        for (task, turn) in &tasks {
            let row = self.started_rows.take_task(task);
            if let Some(turn) = turn {
                events.extend(self.end_child_rows(turn, task, row.as_ref().map(|row| &row.id)));
            }
            events.extend(self.end_rows(row.into_iter().collect()));
        }
        if !events.is_empty() {
            self.append(events);
        }
    }

    fn end_rows(&self, rows: Vec<TurnItem>) -> Vec<LogEvent> {
        let now = crate::util::now_rfc3339();
        let end = |mut item: TurnItem| {
            let shown = match &item.body {
                TurnItemBody::Subagent { subagent_id, .. } => self.live_work.workflow(subagent_id),
                _ => None,
            };
            settle_row(&mut item, shown, &now);
            // Values registered since the row arrived.
            redact_approval_item(&self.host, &mut item);
            self.host.clean_item_workflow(&mut item);
            let done = ItemCompleted::new(item.run_id.clone()?, item, None);
            Some(LogEvent::ItemCompleted(Box::new(done)))
        };
        rows.into_iter().filter_map(end).collect()
    }

    fn publish_live_work(&self, ended: Vec<String>) {
        let items = self.live_work.items().to_vec();
        self.host.publish_live_work(&self.id, items, ended);
    }
}

/// Whether the engine still works on this subagent, as far as the host knows.
fn runs(live: &std::collections::HashMap<String, LiveSubagent>, task: &str) -> bool {
    live.get(task).is_some_and(|known| known.ended.is_none())
}
