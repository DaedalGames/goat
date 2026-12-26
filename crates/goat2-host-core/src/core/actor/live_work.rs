//! Actor methods: the native subagents and workflows that run now, with or without a running turn.
//!
//! [Actor::live_subagents] decides what keeps the engine alive. [Actor::live_work] is what people see
//! of the same work, plus subagents of the running turn that so far have only an item.

use goat2_contracts::{LiveWorkItem, LiveWorkKind, TurnItem, TurnItemStatus};
use goat2_engine_api::SubagentUpdateDetail;

use super::*;

/// Most running tasks kept for one thread. Later ones still protect the engine but are not shown.
const LIVE_WORK_KEPT: usize = 1024;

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
            work.item_id = Some(item_id);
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
        if let Some(workflow) = &mut work.workflow {
            work.kind = LiveWorkKind::Workflow;
            workflow.limit_lists();
        }
        work.for_each_text(|text| self.host.clean_live_text(text));
        work.normalize();
        if before.as_ref() == Some(&work) {
            return;
        }
        work.updated_at = now;
        match at {
            Some(at) => self.live_work[at] = work,
            None => self.live_work.push(work),
        }
        self.publish_live_work();
    }

    /// The task ended. Its finished item tells the rest.
    pub(super) fn end_live_work(&mut self, task_id: &str) {
        self.keep_live_work(|work| work.task_id != task_id);
    }

    /// The run ended: what is still shown is only what outlives it.
    pub(super) fn end_turn_live_work(&mut self) {
        let live = std::mem::take(&mut self.live_subagents);
        self.keep_live_work(|work| {
            live.get(&work.task_id)
                .is_some_and(|known| known.ended.is_none())
        });
        self.live_subagents = live;
    }

    pub(super) fn clear_live_work(&mut self) {
        self.keep_live_work(|_| false);
    }

    fn keep_live_work(&mut self, keep: impl FnMut(&LiveWorkItem) -> bool) {
        let before = self.live_work.len();
        self.live_work.retain(keep);
        if self.live_work.len() != before {
            self.publish_live_work();
        }
    }

    fn publish_live_work(&self) {
        self.host
            .publish_live_work(&self.id, self.live_work.clone());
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
