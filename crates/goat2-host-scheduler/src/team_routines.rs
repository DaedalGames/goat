//! Declarative Team Routines (`goat-team-routine/v1`): multi-bot DAG routines parsed from
//! TOML or JSON with acyclic dependency validation, routine- and step-level 0-token `gate_script`
//! pre-checks, bounded parallel step execution, privilege-ceiling & Pool brain-fence enforcement,
//! recursion protection, and nonce-delimited redacted inter-step output passing.

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::{HashMap, HashSet, VecDeque};

use goat2_host_ports::scheduled_tasks::{ScheduleError, StoredSchedule};
use serde::{Deserialize, Serialize};

mod executor;
mod loader;

pub use executor::{TeamRoutineExecutor, render_step_prompt};
pub use loader::{
    list_team_routines_for_ui, load_team_routines_dir, parse_team_routine_str,
    resolve_team_routine_from_prompt,
};

/// Directive prefix recognized in a scheduled task prompt for inline declarative team routines.
pub const TEAM_ROUTINE_INLINE_PREFIX: &str = "goat-team-routine/v1\n";
/// Directive prefix recognized in a scheduled task prompt to run `<dataDir>/team-routines/<id>.{toml,json}`.
pub const TEAM_ROUTINE_REF_PREFIX: &str = "team-routine:";

/// Maximum steps allowed in one declarative team routine.
pub const MAX_TEAM_ROUTINE_STEPS: usize = 16;
/// Maximum concurrent steps allowed within one routine run.
pub const MAX_TEAM_PARALLEL_STEPS: usize = 4;
/// Default parallel steps per routine run.
pub const DEFAULT_TEAM_PARALLEL_STEPS: usize = 2;
/// Default per-step timeout (2 minutes).
pub const DEFAULT_STEP_TIMEOUT_MS: u64 = 120_000;
/// Minimum and maximum per-step timeout.
pub const MIN_STEP_TIMEOUT_MS: u64 = 1_000;
pub const MAX_STEP_TIMEOUT_MS: u64 = 600_000;
/// Maximum redacted bytes carried per upstream step output (16 KiB).
pub const MAX_STEP_OUTPUT_BYTES: usize = 16 * 1024;
/// Maximum combined upstream step context bytes injected into a downstream step (48 KiB).
pub const MAX_TOTAL_STEP_CONTEXT_BYTES: usize = 48 * 1024;

fn default_true() -> bool {
    true
}

fn default_parallel() -> usize {
    DEFAULT_TEAM_PARALLEL_STEPS
}

/// How the orchestrator reacts when a routine step fails.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepFailurePolicy {
    /// Abort remaining unstarted steps immediately.
    #[default]
    Abort,
    /// Skip steps that depend on the failed step, continue independent branches.
    SkipDependents,
    /// Continue running subsequent steps even if this step failed.
    Continue,
}

/// One declarative step inside a [`TeamRoutineSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoutineStep {
    pub id: String,
    /// Target bot id; `None` routes to the host's main bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_timeout_ms: Option<u64>,
    #[serde(default)]
    pub on_failure: StepFailurePolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// Declarative multi-bot team routine specification (TOML or JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoutineSpec {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub schedule: StoredSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_timeout_ms: Option<u64>,
    #[serde(default = "default_parallel")]
    pub max_parallel_steps: usize,
    pub steps: Vec<TeamRoutineStep>,
}

/// Execution status of one step in a [`TeamRoutineRunRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamStepStatus {
    Succeeded,
    GateSkipped,
    DependencySkipped,
    Failed,
}

/// Result recorded for a single step in a team routine run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamStepResult {
    pub step_id: String,
    pub bot_id: Option<String>,
    pub thread_id: Option<String>,
    pub status: TeamStepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Overall settlement status of a team routine run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamRoutineRunStatus {
    Succeeded,
    GateSkipped,
    Failed,
}

/// Audit summary produced by [`TeamRoutineExecutor::execute`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoutineRunRecord {
    pub routine_id: String,
    pub firing_id: String,
    pub status: TeamRoutineRunStatus,
    pub steps: Vec<TeamStepResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl TeamRoutineSpec {
    /// Validates identifiers, bounds, schedule, gate scripts, and DAG acyclicity (Kahn sort).
    /// Returns the validated topological order of step IDs.
    pub fn validate(&self) -> Result<Vec<String>, ScheduleError> {
        if !is_safe_id(&self.id) {
            return Err(ScheduleError::InvalidRequest(
                "team routine id must be 1..=64 ASCII [A-Za-z0-9_-]".to_owned(),
            ));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 160 {
            return Err(ScheduleError::InvalidRequest(
                "team routine name must be 1..=160 characters".to_owned(),
            ));
        }
        self.schedule.clone().validate_and_normalize()?;
        // B-15 ships behind a switch: the routine screens cannot show or save an mcp_event or
        // thread_event schedule yet, so a team routine file cannot declare one.
        if self.schedule.is_mcp_event() || self.schedule.is_thread_event() {
            return Err(ScheduleError::InvalidRequest(
                "team routine schedule cannot be mcp_event or thread_event yet; use a scheduled task with prompt team-routine:<id>".to_owned(),
            ));
        }
        if let Some(script) = self.gate_script.as_ref() {
            goat2_host_ports::scheduled_tasks::edit::normalize_gate_script(Some(script.clone()))?;
        }
        if let Some(ms) = self.gate_timeout_ms {
            goat2_host_ports::scheduled_tasks::edit::normalize_gate_timeout_ms(Some(ms))?;
        }
        if self.max_parallel_steps == 0 || self.max_parallel_steps > MAX_TEAM_PARALLEL_STEPS {
            return Err(ScheduleError::InvalidRequest(format!(
                "maxParallelSteps must be between 1 and {MAX_TEAM_PARALLEL_STEPS}"
            )));
        }
        if self.steps.is_empty() || self.steps.len() > MAX_TEAM_ROUTINE_STEPS {
            return Err(ScheduleError::InvalidRequest(format!(
                "team routine must contain between 1 and {MAX_TEAM_ROUTINE_STEPS} steps"
            )));
        }

        let mut seen: HashSet<&str> = HashSet::with_capacity(self.steps.len());
        for step in &self.steps {
            if !is_safe_id(&step.id) {
                return Err(ScheduleError::InvalidRequest(format!(
                    "invalid step id '{}'",
                    step.id
                )));
            }
            if !seen.insert(step.id.as_str()) {
                return Err(ScheduleError::InvalidRequest(format!(
                    "duplicate step id '{}'",
                    step.id
                )));
            }
            if step.prompt.trim().is_empty() {
                return Err(ScheduleError::InvalidRequest(format!(
                    "step '{}' prompt must be non-empty",
                    step.id
                )));
            }
            if let Some(script) = step.gate_script.as_ref() {
                goat2_host_ports::scheduled_tasks::edit::normalize_gate_script(Some(
                    script.clone(),
                ))?;
            }
            if let Some(ms) = step.gate_timeout_ms {
                goat2_host_ports::scheduled_tasks::edit::normalize_gate_timeout_ms(Some(ms))?;
            }
        }

        // Kahn's algorithm for DAG validation & cycle detection.
        let mut indegree: HashMap<&str, usize> = HashMap::with_capacity(self.steps.len());
        let mut dependents: HashMap<&str, Vec<&str>> = HashMap::with_capacity(self.steps.len());
        for step in &self.steps {
            indegree.insert(step.id.as_str(), 0);
        }
        for step in &self.steps {
            let mut dep_seen = HashSet::new();
            for dep in &step.depends_on {
                if dep == &step.id {
                    return Err(ScheduleError::InvalidRequest(format!(
                        "step '{}' cannot depend on itself",
                        step.id
                    )));
                }
                if !seen.contains(dep.as_str()) {
                    return Err(ScheduleError::InvalidRequest(format!(
                        "step '{}' depends on unknown step '{dep}'",
                        step.id
                    )));
                }
                if dep_seen.insert(dep.as_str()) {
                    *indegree.entry(step.id.as_str()).or_insert(0) += 1;
                    dependents
                        .entry(dep.as_str())
                        .or_default()
                        .push(step.id.as_str());
                }
            }
        }

        let mut queue: VecDeque<&str> = self
            .steps
            .iter()
            .filter(|s| indegree.get(s.id.as_str()).copied().unwrap_or(0) == 0)
            .map(|s| s.id.as_str())
            .collect();
        let mut topo = Vec::with_capacity(self.steps.len());
        while let Some(id) = queue.pop_front() {
            topo.push(id.to_owned());
            if let Some(children) = dependents.get(id) {
                for &child in children {
                    if let Some(deg) = indegree.get_mut(child) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            queue.push_back(child);
                        }
                    }
                }
            }
        }
        if topo.len() != self.steps.len() {
            return Err(ScheduleError::InvalidRequest(
                "team routine steps contain a dependency cycle".to_owned(),
            ));
        }
        Ok(topo)
    }
}

fn is_safe_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
#[path = "team_routines_tests.rs"]
mod tests;
