//! Actor methods: the native subagents and workflows that run now, with or without a running turn.
//!
//! [Actor::live_subagents] decides what keeps the engine alive. [Actor::live_work] is what people see
//! of the same work, plus subagents of the running turn that so far have only an item. Those join
//! the first when their turn completes without them.

use goat2_contracts::{
    ItemId, LiveWorkItem, LiveWorkKind, TurnItem, TurnItemStatus, WorkflowRunStatus,
};
use goat2_engine_api::SubagentUpdateDetail;

use super::*;

/// Most running tasks kept for one thread. Later ones still protect the engine but are not shown.
const LIVE_WORK_KEPT: usize = 1024;
/// Characters kept of one text of a running task: the longest secret past the longest text a frame
/// shows, so a value registered later is still recognised whole where the shown part ends.
const LIVE_TEXT_KEPT: usize = goat2_contracts::workflow::WORKFLOW_PATH_MAX_CHARS
    + goat2_contracts::secret::MAX_MANAGED_SECRET_VALUE_BYTES;
/// UTF-16 units of a task id, as a native `stop_agents` target bounds it. Work under a longer one
/// could not be addressed, so it is not shown.
const TASK_ID_MAX_UTF16: usize = 256;
/// UTF-16 units of a turn item id kept with a task.
const ITEM_ID_MAX_UTF16: usize = 1024;

impl Actor {
    /// The run of `turn_id` in this session, also after it ended.
    fn run_of_turn(&self, turn_id: &str) -> Option<RunId> {
        self.turn_runs
            .iter()
            .rev()
            .find(|(turn, _)| turn == turn_id)
            .map(|(_, run)| run.clone())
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
            TurnItemBody::Subagent { subagent_id, .. } => self
                .live_subagents
                .get(subagent_id)
                .is_none_or(|known| known.ended.is_none()),
            _ => item.parent_item_id.as_ref().is_some_and(|parent| {
                self.live_work.iter().any(|work| {
                    work.item_id.as_ref() == Some(parent) || work.task_id == parent.as_str()
                })
            }),
        };
        background.then(|| self.run_of_turn(turn_id)).flatten()
    }

    /// A native subagent's item started. Outside its turn it also keeps the engine alive, as an
    /// update does.
    pub(super) fn note_started_work(&mut self, turn_id: &str, item: &TurnItem) {
        let TurnItemBody::Subagent {
            subagent_id,
            prompt,
            progress,
            duration_ms,
            workflow,
            ..
        } = &item.body
        else {
            return;
        };
        // A start that arrives after its end was reported starts nothing.
        let ended = self
            .live_subagents
            .get(subagent_id)
            .is_some_and(|known| known.ended.is_some());
        if ended || is_terminal(item.status.clone()) {
            return;
        }
        if !matches!(&self.phase, Phase::Running(run) if run.turn_id == turn_id) {
            self.live_subagents
                .entry(subagent_id.clone())
                .or_insert_with(|| LiveSubagent {
                    origin: Some(turn_id.to_owned()),
                    ended: None,
                });
        }
        let title = item.title.clone().or_else(|| {
            let first = prompt.lines().find(|line| !line.trim().is_empty())?;
            Some(first.trim().to_owned())
        });
        let detail = SubagentUpdateDetail {
            workflow: workflow.as_deref().cloned(),
            duration_ms: *duration_ms,
            ..SubagentUpdateDetail::default()
        };
        let (item_id, run_id) = (item.id.clone(), item.run_id.clone());
        self.change_live_work(subagent_id, move |work| {
            work.status = item.status.clone();
            work.item_id =
                Some(item_id).filter(|id| id.as_str().encode_utf16().count() <= ITEM_ID_MAX_UTF16);
            work.run_id = run_id.or(work.run_id.take());
            // An update names the work better than the first line of its prompt.
            if item.title.is_some() || work.title.is_none() {
                work.title = title;
            }
            if progress.is_some() {
                work.progress.clone_from(progress);
            }
            apply_detail(work, detail);
        });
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
        for row in &mut self.background_rows {
            if matches!(&row.body, TurnItemBody::Subagent { subagent_id: id, .. } if *id == subagent_id)
            {
                row.status = status.clone();
            }
        }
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
        let run = origin.and_then(|turn| self.run_of_turn(&turn));
        self.change_live_work(&subagent_id, move |work| {
            work.status = status;
            work.run_id = run.or(work.run_id.take());
            work.title = title.or(work.title.take());
            work.progress = progress.or(work.progress.take());
            if let Some(detail) = detail {
                apply_detail(work, *detail);
            }
        });
    }

    /// Change one running task, or add it, and publish the list when that changed something.
    fn change_live_work(&mut self, task_id: &str, change: impl FnOnce(&mut LiveWorkItem)) {
        if task_id.is_empty() || task_id.encode_utf16().count() > TASK_ID_MAX_UTF16 {
            return;
        }
        let at = self
            .live_work
            .iter()
            .position(|work| work.task_id == task_id);
        if at.is_none() && self.live_work.len() >= LIVE_WORK_KEPT {
            tracing::warn!(thread = %self.id, "too many running native subagents to show");
            return;
        }
        let now = crate::util::now_rfc3339();
        let before = at.map(|at| self.live_work[at].clone());
        let mut work = match &before {
            Some(work) => work.clone(),
            None => {
                let Some(session) = &self.session else { return };
                LiveWorkItem {
                    task_id: task_id.to_owned(),
                    kind: LiveWorkKind::Subagent,
                    driver: session.engine_ref.driver.clone(),
                    status: TurnItemStatus::Running,
                    item_id: None,
                    // Work heard of outside any turn is shown on the session's latest run.
                    run_id: self
                        .active_run_id()
                        .or_else(|| self.turn_runs.back().map(|(_, run)| run.clone())),
                    parent_task_id: None,
                    title: None,
                    progress: None,
                    workflow: None,
                    last_tool_name: None,
                    last_tool_summary: None,
                    tokens: None,
                    tool_calls: None,
                    duration_ms: None,
                    transcript_path: None,
                    started_at: now.clone(),
                    updated_at: now.clone(),
                }
            }
        };
        change(&mut work);
        if work.workflow.is_some() {
            work.kind = LiveWorkKind::Workflow;
        }
        work.limit_lists();
        // Cut to its limits only as it leaves the host ([Host::outgoing_work]).
        work.for_each_text(|text| {
            if let Some((end, _)) = text.char_indices().nth(LIVE_TEXT_KEPT) {
                text.truncate(end);
            }
            self.host.clean_live_text(text);
        });
        if before.as_ref() == Some(&work) {
            return;
        }
        work.updated_at = now;
        match at {
            Some(at) => self.live_work[at] = work,
            None => self.live_work.push(work),
        }
        self.publish_live_work(Vec::new());
    }

    /// The engine reported the end of the task. Its finished item tells the rest.
    pub(super) fn end_live_work(&mut self, task_id: &str) {
        self.keep_live_work(true, |work| work.task_id != task_id);
    }

    /// The run of `turn_id` ended. Work known only from its item runs on when the turn completed
    /// without that item, and keeps the engine alive from here as an update would. A turn cut short
    /// can leave the item of an abandoned call open, so there it is no longer shown. That is no
    /// reported end.
    pub(super) fn end_turn_live_work(&mut self, turn_id: &str, completed: bool) {
        if completed {
            for work in &self.live_work {
                self.live_subagents
                    .entry(work.task_id.clone())
                    .or_insert_with(|| LiveSubagent {
                        origin: Some(turn_id.to_owned()),
                        ended: None,
                    });
            }
        } else {
            let live = std::mem::take(&mut self.live_subagents);
            self.keep_live_work(false, |work| live.contains_key(&work.task_id));
            self.live_subagents = live;
        }
        let started = std::mem::take(&mut self.turn_subagents);
        self.turn_subagents = started
            .into_iter()
            .filter(|row| self.row_runs(row))
            .collect();
    }

    /// Remember a started row the session's end may have to complete.
    pub(super) fn note_started_row(&mut self, item: &TurnItem) {
        self.forget_started_row(&item.id);
        let rows = if item.run_id != self.active_run_id() {
            &mut self.background_rows
        } else if matches!(item.body, TurnItemBody::Subagent { .. }) {
            &mut self.turn_subagents
        } else {
            return;
        };
        if rows.len() < LIVE_WORK_KEPT {
            rows.push(item.clone());
        }
    }

    pub(super) fn forget_started_row(&mut self, id: &ItemId) {
        self.background_rows.retain(|row| row.id != *id);
        self.turn_subagents.retain(|row| row.id != *id);
    }

    /// Whether the engine still works on the subagent of this row, as far as the host knows.
    fn row_runs(&self, item: &TurnItem) -> bool {
        matches!(&item.body, TurnItemBody::Subagent { subagent_id, .. }
            if self.live_subagents.get(subagent_id).is_some_and(|known| known.ended.is_none()))
    }

    /// The session is gone: the rows of its work outside a turn end. The rows of the running turn
    /// are the turn's own end's.
    pub(super) fn cut_background_rows(&mut self) -> Vec<LogEvent> {
        let mut rows = std::mem::take(&mut self.background_rows);
        let active = self.active_run_id();
        let started = std::mem::take(&mut self.turn_subagents);
        rows.extend(
            started
                .into_iter()
                .filter(|row| row.run_id != active && self.row_runs(row)),
        );
        rows.into_iter()
            .filter_map(|row| self.end_row(row))
            .collect()
    }

    /// Native work of `turn_id` ended: rows it started outside the turn and never completed end too,
    /// since no other event would. Rows of the same task in another run are left alone.
    pub(super) fn end_child_rows(
        &mut self,
        turn_id: &str,
        task_id: &str,
        item_id: Option<&ItemId>,
    ) -> Vec<LogEvent> {
        let Some(run) = self.run_of_turn(turn_id) else {
            return Vec::new();
        };
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.background_rows)
            .into_iter()
            .partition(|row| {
                row.run_id.as_ref() == Some(&run)
                    && row
                        .parent_item_id
                        .as_ref()
                        .is_some_and(|parent| Some(parent) == item_id || parent.as_str() == task_id)
            });
        self.background_rows = kept;
        for row in &gone {
            // As for a stream the run's end cut: its late item is not stored a second time. Only a
            // native subagent may complete again under its id.
            if !matches!(row.body, TurnItemBody::Subagent { .. }) {
                self.cut_items.insert(row.id.clone(), turn_id.to_owned());
            }
        }
        gone.into_iter()
            .filter_map(|row| self.end_row(row))
            .collect()
    }

    /// Subagents whose finished item never came are forgotten: their rows end as the engine
    /// reported.
    pub(super) fn end_forgotten_rows(&mut self, tasks: Vec<(String, Option<String>)>) {
        let mut events = Vec::new();
        for (task, turn) in &tasks {
            let of_task = |row: &TurnItem| matches!(&row.body, TurnItemBody::Subagent { subagent_id, .. } if subagent_id == task);
            self.turn_subagents.retain(|row| !of_task(row));
            let row = self.background_rows.iter().position(of_task);
            let row = row.map(|at| self.background_rows.remove(at));
            let id = row.as_ref().map(|row| row.id.clone());
            if let Some(turn) = turn {
                events.extend(self.end_child_rows(turn, task, id.as_ref()));
            }
            events.extend(row.and_then(|row| self.end_row(row)));
        }
        if !events.is_empty() {
            self.append(events);
        }
    }

    /// The stored end of a started row: as the engine reported it, else interrupted, a workflow
    /// with the last state it was shown in.
    fn end_row(&self, mut item: TurnItem) -> Option<LogEvent> {
        if !is_terminal(item.status.clone()) {
            item.status = TurnItemStatus::Interrupted;
        }
        if let TurnItemBody::AssistantMessage { streaming, .. }
        | TurnItemBody::Reasoning { streaming, .. }
        | TurnItemBody::ProposedPlan { streaming, .. } = &mut item.body
        {
            *streaming = false;
        }
        if let TurnItemBody::Subagent {
            subagent_id,
            workflow,
            ..
        } = &mut item.body
        {
            let shown = self.live_work.iter().find(|w| w.task_id == *subagent_id);
            if let Some(latest) = shown.and_then(|work| work.workflow.clone()) {
                *workflow = Some(latest);
            }
            if let Some(run) = workflow.as_mut().filter(|run| !run.status.is_terminal()) {
                run.status = match item.status {
                    TurnItemStatus::Completed => WorkflowRunStatus::Completed,
                    TurnItemStatus::Failed => WorkflowRunStatus::Failed,
                    TurnItemStatus::Cancelled => WorkflowRunStatus::Cancelled,
                    _ => WorkflowRunStatus::Interrupted,
                };
            }
        }
        // Values registered since the row arrived.
        redact_approval_item(&self.host, &mut item);
        self.host.clean_item_workflow(&mut item);
        let now = crate::util::now_rfc3339();
        item.completed_at = Some(now.clone());
        item.updated_at = now;
        let run = item.run_id.clone()?;
        let done = ItemCompleted::new(run, item, None);
        Some(LogEvent::ItemCompleted(Box::new(done)))
    }

    /// The session is gone, and its tasks with it.
    pub(super) fn clear_live_work(&mut self) {
        self.keep_live_work(true, |_| false);
    }

    fn keep_live_work(&mut self, ended: bool, keep: impl Fn(&LiveWorkItem) -> bool) {
        let (kept, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.live_work)
            .into_iter()
            .partition(keep);
        self.live_work = kept;
        if !gone.is_empty() {
            let gone = gone.into_iter().map(|work| work.task_id);
            self.publish_live_work(if ended { gone.collect() } else { Vec::new() });
        }
    }

    fn publish_live_work(&self, ended: Vec<String>) {
        self.host
            .publish_live_work(&self.id, self.live_work.clone(), ended);
    }
}

/// Fields the update left out keep what an earlier one said.
fn apply_detail(work: &mut LiveWorkItem, detail: SubagentUpdateDetail) {
    fn set<T>(slot: &mut Option<T>, value: Option<T>) {
        if value.is_some() {
            *slot = value;
        }
    }
    set(&mut work.parent_task_id, detail.parent_task_id);
    set(&mut work.workflow, detail.workflow.map(Box::new));
    set(&mut work.last_tool_name, detail.last_tool_name);
    set(&mut work.last_tool_summary, detail.last_tool_summary);
    set(&mut work.tokens, detail.tokens);
    set(&mut work.tool_calls, detail.tool_calls);
    set(&mut work.duration_ms, detail.duration_ms);
    set(&mut work.transcript_path, detail.transcript_path);
}
