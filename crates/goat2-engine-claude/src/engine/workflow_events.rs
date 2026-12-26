//! What the host sees of a workflow run: updates for the run and each of its agents, the finished
//! item, and the snapshot of every run.

use super::workflow_model::{WorkflowAgentState, WorkflowSnapshot, name};
use super::workflow_progress::AgentKey;
use super::*;

const MAX_LISTED_AGENTS: usize = 200;

/// What the host last heard of one member.
#[derive(Debug, Clone)]
pub(super) struct SentAgent {
    pub(super) subagent_id: String,
    pub(super) agent_id: Option<String>,
    pub(super) attempt: u64,
    pub(super) status: TurnItemStatus,
    pub(super) progress: Option<String>,
}

impl Inner {
    /// The row of a `Workflow` call before or without a run.
    pub(super) fn workflow_call_body(
        &self,
        tool_id: &str,
        call: &ToolCall,
        result: Option<String>,
    ) -> TurnItemBody {
        self.workflow_body(tool_id, &call.input, None, result)
    }

    fn workflow_body(
        &self,
        subagent_id: &str,
        input: &Value,
        workflow: Option<&LiveWorkflow>,
        result: Option<String>,
    ) -> TurnItemBody {
        const MAX_PROMPT_CHARS: usize = 4_000;
        let scrub = |text: &str| self.redact_secrets(&self.tool_redaction.scrub_output_text(text));
        let prompt = ["script", "name", "description", "scriptPath"]
            .iter()
            .find_map(|field| {
                input
                    .get(*field)
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
            })
            .map(|text| items::truncate(&scrub(text), MAX_PROMPT_CHARS))
            .unwrap_or_default();
        TurnItemBody::Subagent {
            subagent_id: subagent_id.to_owned(),
            origin: SubagentOrigin::ProviderNative,
            driver: DRIVER.to_string(),
            provider_instance_id: self.provider_instance_id.clone(),
            child_thread_id: None,
            child_session_id: None,
            model: None,
            duration_ms: workflow.and_then(|w| w.progress.duration_ms),
            prompt,
            progress: workflow
                .and_then(|w| w.launch.name.clone().or_else(|| w.progress.summary()))
                .or_else(|| name(input.get("name")))
                .map(|text| scrub(&text)),
            result: result.map(|text| scrub(&text)),
        }
    }

    pub(super) fn complete_workflow_item(&self, state: &mut State, workflow: &mut LiveWorkflow) {
        let (Some(turn_id), Some(tool_id)) =
            (workflow.turn_id.clone(), workflow.tool_use_id.clone())
        else {
            return;
        };
        let Some(call) = workflow.call.take() else {
            return;
        };
        let end = workflow.end.clone();
        let mut result: Vec<String> = Vec::new();
        if let Some(end) = &end {
            result.extend(end.reason.clone());
            result.extend(end.summary.clone());
            if end.status == TurnItemStatus::Interrupted
                && let Some(run) = &workflow.launch.run_id
            {
                result.push(format!("Workflow run {run} can be resumed."));
            }
        }
        let body = self.workflow_body(
            &workflow.subagent_id,
            &call.input,
            Some(workflow),
            (!result.is_empty()).then(|| result.join("\n")),
        );
        let status = workflow.status();
        let mut item = self.item(state, &turn_id, &tool_id, Some(&tool_id), status, body);
        call.keep_start(&mut item);
        self.complete(state, &turn_id, item, Some(&tool_id));
    }

    /// Tells the host what changed: each member under its own id, then the run.
    pub(super) fn publish_workflow(&self, workflow: &mut LiveWorkflow) {
        let scrub = |text: String| self.tool_redaction.scrub_output_text(&text);
        for (key, agent) in &workflow.progress.agents {
            let status = agent.state.status();
            let attempt = agent.attempt.unwrap_or(1);
            let is_same = |sent: &SentAgent| {
                sent.attempt == attempt
                    && (sent.agent_id.is_none()
                        || agent.agent_id.is_none()
                        || sent.agent_id == agent.agent_id)
            };
            // A retry runs as another agent: the one it replaces is over, also while the retry
            // still waits for its own.
            if let Some(old) = workflow.sent_agents.get_mut(key)
                && !is_same(old)
                && Some(&old.subagent_id) != agent.agent_id.as_ref()
                && matches!(
                    old.status,
                    TurnItemStatus::Running | TurnItemStatus::Pending
                )
            {
                old.status = TurnItemStatus::Failed;
                self.emit(EngineEvent::SubagentUpdate {
                    turn_id: workflow.turn_id.clone(),
                    subagent_id: old.subagent_id.clone(),
                    status: TurnItemStatus::Failed,
                    title: None,
                    progress: None,
                });
            }
            let same = workflow.sent_agents.get(key).filter(|sent| is_same(sent));
            let subagent_id = match (same, &agent.agent_id, key) {
                (Some(sent), _, _) => sent.subagent_id.clone(),
                (None, Some(id), _) | (None, None, AgentKey::Task(id)) => id.clone(),
                // Claude names a waiting member's agent when it starts. The run counts it till then.
                (None, None, AgentKey::Index(_))
                    if matches!(
                        agent.state,
                        WorkflowAgentState::Queued
                            | WorkflowAgentState::Stopped
                            | WorkflowAgentState::Interrupted
                    ) =>
                {
                    continue;
                }
                (None, None, AgentKey::Index(index)) => {
                    format!("{}:agent:{index}:{attempt}", workflow.task_id)
                }
            };
            let progress = agent.summary().map(scrub);
            if same.is_some_and(|sent| sent.status == status && sent.progress == progress) {
                continue;
            }
            self.emit(EngineEvent::SubagentUpdate {
                turn_id: workflow.turn_id.clone(),
                subagent_id: subagent_id.clone(),
                status: status.clone(),
                title: same.is_none().then(|| scrub(agent.label.clone())),
                progress: progress.clone(),
            });
            workflow.sent_agents.insert(
                key.clone(),
                SentAgent {
                    subagent_id,
                    agent_id: agent.agent_id.clone(),
                    attempt,
                    status,
                    progress,
                },
            );
        }
        let progress = match &workflow.end {
            Some(end) => end.reason.clone().or_else(|| workflow.progress.summary()),
            None => workflow.progress.summary(),
        };
        let now = (workflow.status(), progress.map(scrub));
        if workflow.sent.as_ref() == Some(&now) {
            return;
        }
        self.emit(EngineEvent::SubagentUpdate {
            turn_id: workflow.turn_id.clone(),
            subagent_id: workflow.subagent_id.clone(),
            status: now.0.clone(),
            title: (workflow.sent.is_none())
                .then(|| workflow.launch.name.clone().map(scrub))
                .flatten(),
            progress: now.1.clone(),
        });
        workflow.sent = Some(now);
    }

    /// Every run of this session, live ones first, with its members and resume handles.
    pub(super) fn workflow_snapshots(&self) -> Vec<WorkflowSnapshot> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        let scrub = |text: &String| self.tool_redaction.scrub_output_text(text);
        state
            .active_workflows
            .values()
            .chain(state.finished_workflows.iter().rev())
            .map(|w| WorkflowSnapshot {
                task_id: w.task_id.clone(),
                subagent_id: w.subagent_id.clone(),
                parent_task_id: w.parent_task_id.clone(),
                name: w.launch.name.as_ref().map(scrub),
                run_id: w.launch.run_id.clone(),
                script_path: w.launch.script_path.clone(),
                status: w.status(),
                end_reason: w.end.as_ref().and_then(|e| e.reason.as_ref()).map(scrub),
                stopped_by_user: w.stopped_by_user,
                usage_limit_wait: w.progress.usage_limit_wait,
                tokens: w.progress.tokens,
                tool_calls: w.progress.tool_calls,
                duration_ms: w.progress.duration_ms,
                phases: w.progress.phase_counts(),
                agent_total: w.progress.agents.len(),
                agents: w
                    .progress
                    .listed_agents(MAX_LISTED_AGENTS)
                    .into_iter()
                    .map(|agent| agent.scrubbed(&scrub))
                    .collect(),
            })
            .collect()
    }
}
