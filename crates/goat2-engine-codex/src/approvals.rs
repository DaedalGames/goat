//! Approval and question handling ported from GOAT v1.
use crate::contract::{
    ApprovalDecision, ApprovalOption, ItemId, NativeItemRef, NativeRefStrength,
    ProviderRequestKind, RequestId, RequestOutcome, RuntimeMode, ThreadId, TurnItem, TurnItemBody,
    TurnItemStatus, UserInputOption as ProjectedOption, UserInputQuestion as ProjectedQuestion,
};
use crate::protocol::server::{
    CommandApprovalParams, CommandDecision, FileChangeDecision, ServerRequest, UserInputQuestion,
};
use goat2_engine_api::{EngineEvent, TurnOutcome};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

#[derive(Debug, thiserror::Error)]
pub enum AnswerError {
    #[error("incompatible answer: {0}")]
    Mismatch(String),
}
fn valid(o: RequestOutcome) -> Result<RequestOutcome, AnswerError> {
    match o {
        RequestOutcome::Accept
        | RequestOutcome::AcceptForSession
        | RequestOutcome::AcceptAlways
        | RequestOutcome::Decline
        | RequestOutcome::Cancel => Ok(o),
        _ => Err(AnswerError::Mismatch(format!("{o:?}"))),
    }
}
fn nonempty(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}
fn joined(v: Vec<String>) -> Option<String> {
    (!v.is_empty()).then(|| v.join("\n"))
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:27-40
pub fn command_prompt(p: &CommandApprovalParams) -> Option<String> {
    let mut v = Vec::new();
    if let Some(s) = p.command.as_deref().filter(|s| nonempty(s).is_some()) {
        v.push(s.into())
    }
    if let Some(s) = p.cwd.as_deref().filter(|s| nonempty(s).is_some()) {
        v.push(format!("cwd {s}"))
    }
    if let Some(n) = &p.network_approval_context {
        v.push(format!(
            "network {} {}",
            n["protocol"].as_str().unwrap_or("undefined"),
            n["host"].as_str().unwrap_or("undefined")
        ))
    }
    joined(v)
}
/// Whether [command_prompt] is the whole action: a plain command, and nothing in the request that would allow more than
/// running it (added permissions, network access, terminal input, or a member this build does not know).
pub fn command_is_exact(p: &CommandApprovalParams) -> bool {
    /// Members that only describe the command or offer another answer.
    const HARMLESS: [&str; 3] = [
        "commandActions",
        "startedAtMs",
        "proposedExecpolicyAmendment",
    ];
    p.command.as_deref().and_then(nonempty).is_some()
        && p.kind.as_deref().is_none_or(|kind| kind == "command")
        && p.network_approval_context.is_none()
        && p.proposed_network_policy_amendments
            .as_ref()
            .is_none_or(Vec::is_empty)
        && p.other
            .iter()
            .all(|(key, value)| value.is_null() || HARMLESS.contains(&key.as_str()))
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:8-25
pub fn file_change_prompt(changes: &[(String, Value)], grant_root: Option<&str>) -> Option<String> {
    let mut c = changes.to_vec();
    c.sort_by(|a, b| a.0.cmp(&b.0));
    let mut lines = Vec::new();
    for (p, k) in c {
        let t = k["type"].as_str().unwrap_or("undefined");
        let mut line = format!("{t} {p}");
        if t == "update"
            && let Some(m) = k["move_path"].as_str().filter(|s| !s.is_empty())
        {
            line.push_str(&format!(" -> {m}"));
        }
        lines.push(line);
    }
    if let Some(s) = grant_root.and_then(nonempty) {
        lines.push(format!("write {s}"));
    }
    joined(lines)
}
fn path_label(p: &Value) -> String {
    match p["type"].as_str() {
        Some("path") => p["path"].as_str().unwrap_or("").into(),
        Some("glob_pattern") => p["pattern"].as_str().unwrap_or("").into(),
        _ => {
            let v = &p["value"];
            match v["kind"].as_str() {
                Some("root") => "/ (entire filesystem)".into(),
                Some("slash_tmp") => "/tmp".into(),
                Some("tmpdir") => "temporary directory".into(),
                Some("minimal") => "minimal system paths".into(),
                _ => {
                    let first = if v["kind"] == "project_roots" {
                        "project roots"
                    } else {
                        v["path"].as_str().unwrap_or("")
                    };
                    let s = [first, v["subpath"].as_str().unwrap_or("")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("/");
                    if s.is_empty() {
                        "unknown path".into()
                    } else {
                        s
                    }
                }
            }
        }
    }
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:43-78
pub fn permissions_prompt(p: &Value) -> Option<String> {
    let mut lines = Vec::new();
    let fs = &p["fileSystem"];
    for access in ["read", "write"] {
        if let Some(a) = fs[access].as_array() {
            for path in a {
                if let Some(s) = path.as_str() {
                    let l = format!("{access} {s}");
                    if !lines.contains(&l) {
                        lines.push(l)
                    }
                }
            }
        }
    }
    if let Some(a) = fs["entries"].as_array() {
        for e in a {
            let l = format!(
                "{} {}",
                e["access"].as_str().unwrap_or("undefined"),
                path_label(&e["path"])
            );
            if !lines.contains(&l) {
                lines.push(l)
            }
        }
    }
    if p["network"]["enabled"] == true {
        lines.push("network".into())
    }
    joined(lines)
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:96-109
pub fn request_kind_from_permissions(p: &Value) -> ProviderRequestKind {
    let fs = &p["fileSystem"];
    for (s, k) in [
        ("write", ProviderRequestKind::FileChange),
        ("read", ProviderRequestKind::FileRead),
    ] {
        if fs[s].as_array().is_some_and(|a| !a.is_empty())
            || fs["entries"]
                .as_array()
                .is_some_and(|a| a.iter().any(|e| e["access"] == s))
        {
            return k;
        }
    }
    ProviderRequestKind::Command
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexFullAccessApproval.ts:3-16
pub fn full_access_accepts_command(mode: RuntimeMode, p: &CommandApprovalParams) -> bool {
    mode == RuntimeMode::FullAccess
        && p.network_approval_context.is_none()
        && p.proposed_network_policy_amendments
            .as_ref()
            .is_none_or(Vec::is_empty)
        && p.kind.as_deref() != Some("humanCommand")
        && p.available_decisions
            .as_ref()
            .is_none_or(|d| d.contains(&CommandDecision::Accept))
}

/// Whether a command approval may be satisfied by or recorded into `SessionAllowance`.
/// Network approvals, `humanCommand` approvals, and requests whose `availableDecisions`
/// exclude `acceptForSession` must always prompt explicitly and never broaden session scope.
pub fn command_allows_session_allowance(p: &CommandApprovalParams) -> bool {
    p.network_approval_context.is_none()
        && p.proposed_network_policy_amendments
            .as_ref()
            .is_none_or(Vec::is_empty)
        && p.kind.as_deref() != Some("humanCommand")
        && p.available_decisions
            .as_ref()
            .is_none_or(|d| d.contains(&CommandDecision::AcceptForSession))
}

/// Explicit UI approval options when `availableDecisions` is provided or session-wide
/// approval is disallowed (network / humanCommand). Returns `None` for standard unrestricted
/// command approvals so the default UI option set applies.
pub fn command_options(p: &CommandApprovalParams) -> Option<Vec<ApprovalOption>> {
    let allow_session = command_allows_session_allowance(p);
    let make = |decision: ApprovalDecision, label: &str| ApprovalOption {
        decision,
        label: label.to_owned(),
        warning: None,
    };
    if let Some(available) = p.available_decisions.as_deref() {
        let always = allowing_rule(available);
        let mut out = Vec::new();
        for decision in available {
            let opt = match decision {
                rule if always == Some(rule) => {
                    Some(make(ApprovalDecision::AcceptAlways, &rule_label(rule)))
                }
                CommandDecision::Accept => Some(make(ApprovalDecision::Accept, "Allow")),
                CommandDecision::AcceptForSession if allow_session => Some(make(
                    ApprovalDecision::AcceptForSession,
                    "Allow for session",
                )),
                CommandDecision::Decline => Some(make(ApprovalDecision::Decline, "Decline")),
                CommandDecision::Cancel => Some(make(ApprovalDecision::Cancel, "Cancel")),
                _ => None,
            };
            if let Some(opt) = opt
                && !out
                    .iter()
                    .any(|existing: &ApprovalOption| existing.decision == opt.decision)
            {
                out.push(opt);
            }
        }
        return (!out.is_empty()).then_some(out);
    }
    if !allow_session {
        return Some(vec![
            make(ApprovalDecision::Accept, "Allow"),
            make(ApprovalDecision::Decline, "Decline"),
            make(ApprovalDecision::Cancel, "Cancel"),
        ]);
    }
    None
}

/// The rule "always allow" stands for: the first one Codex proposes that allows something. A
/// network rule can also deny, which is never an "always allow".
fn allowing_rule(available: &[CommandDecision]) -> Option<&CommandDecision> {
    available.iter().find(|decision| match decision {
        CommandDecision::AcceptWithExecpolicyAmendment {
            execpolicy_amendment,
        } => !execpolicy_amendment.is_empty(),
        CommandDecision::ApplyNetworkPolicyAmendment {
            network_policy_amendment,
        } => network_policy_amendment.action == "allow",
        _ => false,
    })
}

/// What an "always allow" answer covers, in one short line.
fn rule_label(rule: &CommandDecision) -> String {
    const MAX_CHARS: usize = 80;
    let what = match rule {
        CommandDecision::AcceptWithExecpolicyAmendment {
            execpolicy_amendment,
        } => execpolicy_amendment.join(" "),
        CommandDecision::ApplyNetworkPolicyAmendment {
            network_policy_amendment,
        } => network_policy_amendment.host.clone(),
        _ => String::new(),
    };
    let what = goat2_secret_redaction::redact_text(&what);
    let mut what = what
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "");
    if what.chars().count() > MAX_CHARS {
        what = what.chars().take(MAX_CHARS - 1).collect();
        what.push('…');
    }
    match rule {
        CommandDecision::ApplyNetworkPolicyAmendment { .. } => {
            format!("Always allow network access to {what}")
        }
        _ => format!("Always allow commands that start with {what}"),
    }
}

/// Codex's MCP tool approval question id prefix (codex-rs `core/src/mcp_tool_call.rs`
/// `MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX`). Codex asks an MCP tool approval as
/// `item/tool/requestUserInput` when its `tool_call_mcp_elicitation` feature is off (or the
/// build predates it), instead of the `mcpServer/elicitation/request` form GOAT already
/// auto-accepts in full access.
pub const MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX: &str = "mcp_tool_call_approval_";
/// Codex's accept-once answer to that question (`MCP_TOOL_APPROVAL_ACCEPT`).
pub const MCP_TOOL_APPROVAL_ACCEPT: &str = "Allow";

/// The answer a full-access thread gives Codex's MCP tool approval question by itself: "Allow"
/// (this call only, never a session or persistent grant), the same as the elicitation form
/// auto-accept. None for any other question, which a person still answers, and outside full
/// access, where the approval stays the person's.
pub fn full_access_mcp_tool_approval_answer(
    mode: RuntimeMode,
    questions: &[UserInputQuestion],
) -> Option<Value> {
    if mode != RuntimeMode::FullAccess {
        return None;
    }
    let [question] = questions else {
        return None;
    };
    let offers_accept = question
        .options
        .as_ref()
        .is_some_and(|options| options.iter().any(|o| o.label == MCP_TOOL_APPROVAL_ACCEPT));
    (question
        .id
        .starts_with(MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX)
        && !question.is_other
        && offers_accept)
        .then(|| json!({"answers": {question.id.clone(): {"answers": [MCP_TOOL_APPROVAL_ACCEPT]}}}))
}

/// Strict MCP-only sandbox approval helper for Codex `ServerRequest::UserInput` tool approval
/// questions. Accepts ONLY a single `mcp_tool_call_approval_*` question that explicitly references
/// the `goat` MCP server and one of `allowed_tools`; returns `None` for any other question so the
/// caller responds with an empty cancel answer (never hanging Codex).
/// The answer a bot API confined session sends for every provider request: decline, never an
/// approval the host has to show. Exhaustive over [ServerRequest].
pub fn bot_api_confined_response(request: &ServerRequest) -> Value {
    // Same wire shapes as CommandApprovalResponse / FileChangeApprovalResponse decline,
    // PermissionsApprovalResponse::decline, an empty UserInputResponse, and
    // ElicitationResponse { action: Decline }.
    match request {
        ServerRequest::CommandApproval(_) | ServerRequest::FileChangeApproval(_) => {
            json!({"decision": "decline"})
        }
        ServerRequest::PermissionsApproval(_) => json!({"permissions": {}, "scope": "turn"}),
        ServerRequest::UserInput(_) => json!({"answers": {}}),
        ServerRequest::Elicitation(_) => json!({"action": "decline"}),
    }
}

pub fn strict_mcp_tool_approval_answer(
    questions: &[UserInputQuestion],
    allowed_tools: &[String],
) -> Option<Value> {
    let [question] = questions else {
        return None;
    };
    let offers_accept = question
        .options
        .as_ref()
        .is_some_and(|options| options.iter().any(|o| o.label == MCP_TOOL_APPROVAL_ACCEPT));
    if !question
        .id
        .starts_with(MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX)
        || question.is_other
        || !offers_accept
    {
        return None;
    }
    let combined = format!("{} {}", question.header, question.question);
    let matches_goat_tool = allowed_tools.iter().any(|tool| {
        !tool.is_empty()
            && (combined.contains(&format!("mcp__goat__{tool}"))
                || (combined.contains("The goat MCP server")
                    && (combined.contains(&format!("\"{tool}\""))
                        || combined.contains(&format!("`{tool}`"))
                        || combined.contains(&format!(" {tool}")))))
    });
    matches_goat_tool
        .then(|| json!({"answers": {question.id.clone(): {"answers": [MCP_TOOL_APPROVAL_ACCEPT]}}}))
}
#[derive(Default)]
pub struct SessionAllowance {
    mode: Option<RuntimeMode>,
    kinds: HashSet<ProviderRequestKind>,
}
impl SessionAllowance {
    // GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:1150-1170
    pub fn kinds_for(&mut self, mode: RuntimeMode) -> &mut HashSet<ProviderRequestKind> {
        if self.mode != Some(mode.clone()) {
            self.kinds.clear();
            self.mode = Some(mode)
        }
        &mut self.kinds
    }
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:4906-4920
pub fn command_decision(o: RequestOutcome) -> Result<CommandDecision, AnswerError> {
    Ok(match valid(o)? {
        RequestOutcome::Accept => CommandDecision::Accept,
        RequestOutcome::AcceptForSession | RequestOutcome::AcceptAlways => {
            CommandDecision::AcceptForSession
        }
        RequestOutcome::Decline => CommandDecision::Decline,
        RequestOutcome::Cancel => CommandDecision::Cancel,
        _ => unreachable!(),
    })
}

/// Maps `o` to a wire `CommandDecision` respecting `allow_session` and `available_decisions`.
pub fn command_decision_for(
    o: RequestOutcome,
    allow_session: bool,
    available_decisions: Option<&[CommandDecision]>,
) -> Result<CommandDecision, AnswerError> {
    if o == RequestOutcome::AcceptAlways
        && let Some(rule) = available_decisions.and_then(allowing_rule)
    {
        return Ok(rule.clone());
    }
    let decision = command_decision(o)?;
    if decision == CommandDecision::AcceptForSession && !allow_session {
        return Err(AnswerError::Mismatch(
            "acceptForSession is not allowed for this command approval".into(),
        ));
    }
    if let Some(available) = available_decisions
        && !available.contains(&decision)
    {
        return Err(AnswerError::Mismatch(format!(
            "decision {decision:?} is not in availableDecisions"
        )));
    }
    Ok(decision)
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:4980-4994
pub fn file_change_decision(o: RequestOutcome) -> Result<FileChangeDecision, AnswerError> {
    Ok(match valid(o)? {
        RequestOutcome::Accept => FileChangeDecision::Accept,
        RequestOutcome::AcceptForSession | RequestOutcome::AcceptAlways => {
            FileChangeDecision::AcceptForSession
        }
        RequestOutcome::Decline => FileChangeDecision::Decline,
        RequestOutcome::Cancel => FileChangeDecision::Cancel,
        _ => unreachable!(),
    })
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:4915-4920
pub fn records_session_allowance(o: RequestOutcome) -> bool {
    matches!(
        o,
        RequestOutcome::AcceptForSession | RequestOutcome::AcceptAlways
    )
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:111-125
pub fn permissions_response(o: RequestOutcome, p: &Value) -> Result<Value, AnswerError> {
    Ok(match valid(o)? {
        RequestOutcome::Accept => json!({"permissions":p,"scope":"turn"}),
        RequestOutcome::AcceptForSession | RequestOutcome::AcceptAlways => {
            json!({"permissions":p,"scope":"session"})
        }
        _ => json!({"permissions":{},"scope":"turn"}),
    })
}
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => v.to_string(),
    }
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexApprovalResponses.ts:127-154
pub fn user_input_answers(answers: &Map<String, Value>, ids: &[(String, String)]) -> Value {
    let mut out = Map::new();
    for (key, v) in answers {
        if let Some((_, id)) = ids.iter().rev().find(|(k, _)| k == key) {
            let a: Vec<String> = match v {
                Value::Array(a) => a.iter().map(js_string).collect(),
                Value::Null => vec![],
                Value::Object(_) => vec![v.to_string()],
                _ => vec![js_string(v)],
            };
            out.insert(id.clone(), json!({"answers":a}));
        }
    }
    json!({"answers":out})
}

pub mod elicitation;

pub struct WaitingCtx<'a> {
    pub thread_id: &'a ThreadId,
    pub turn_id: &'a str,
    pub native_item_id: &'a str,
    pub request_id: &'a RequestId,
    pub ordinal: u32,
    pub now_ms: i64,
}
// Convert Unix milliseconds to the v1 ISO-8601 UTC timestamp.
pub(crate) fn timestamp(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    y += i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}
fn waiting(ctx: &WaitingCtx<'_>, id: ItemId, body: TurnItemBody) -> TurnItem {
    let t = timestamp(ctx.now_ms);
    TurnItem {
        id,
        thread_id: ctx.thread_id.clone(),
        run_id: None,
        provider_thread_id: None,
        provider_turn_id: Some(ctx.turn_id.into()),
        native_item_ref: Some(NativeItemRef {
            driver: "codex".into(),
            native_id: Some(ctx.native_item_id.into()),
            strength: NativeRefStrength::Strong,
            fingerprint: None,
            ordinal: None,
            auto_review: None,
        }),
        parent_item_id: None,
        ordinal: ctx.ordinal,
        status: TurnItemStatus::Waiting,
        title: None,
        started_at: Some(t.clone()),
        completed_at: None,
        updated_at: t,
        body,
    }
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:3576-3674
pub fn approval_item(
    ctx: &WaitingCtx<'_>,
    request_kind: ProviderRequestKind,
    prompt: Option<String>,
    reason: Option<&str>,
    _app_name: Option<String>,
    options: Option<Vec<ApprovalOption>>,
) -> TurnItem {
    waiting(
        ctx,
        ItemId::new(format!("approval:{}", ctx.request_id)),
        TurnItemBody::ApprovalRequest {
            request_id: ctx.request_id.clone(),
            request_kind,
            prompt,
            reason: reason.and_then(nonempty).map(str::to_owned),
            options,
            exact: false,
        },
    )
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:3676-3777
pub fn elicitation_form_item(ctx: &WaitingCtx<'_>, questions: Vec<ProjectedQuestion>) -> TurnItem {
    waiting(
        ctx,
        ItemId::new(format!("user-input:{}", ctx.request_id)),
        TurnItemBody::UserInputRequest {
            request_id: ctx.request_id.clone(),
            questions,
            restart_message_eligible: Some(false),
        },
    )
}

pub fn user_input_item(
    ctx: &WaitingCtx<'_>,
    questions: &[UserInputQuestion],
    provider_native: bool,
) -> (TurnItem, Vec<(String, String)>) {
    let restart_message_eligible = (!provider_native
        && !questions.is_empty()
        && questions.iter().all(|q| !q.question.trim().is_empty()))
    .then_some(true);
    let mut ids = Vec::new();
    let q = questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let id = nonempty(&q.id)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("question-{}", i + 1));
            ids.push((id.clone(), q.id.clone()));
            ProjectedQuestion {
                id,
                header: nonempty(&q.header).unwrap_or("Question").into(),
                question: nonempty(&q.question).unwrap_or("Choose an answer.").into(),
                options: q
                    .options
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .map(|(i, o)| ProjectedOption {
                        label: nonempty(&o.label)
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("Option {}", i + 1)),
                        description: nonempty(&o.description).unwrap_or(&o.label).into(),
                        value: None,
                        preview: None,
                    })
                    .collect(),
                multi_select: None,
                // Without choices the text field is the only way to answer.
                allow_custom_answer: Some(
                    q.is_other || q.options.as_ref().is_none_or(Vec::is_empty),
                ),
                initial_answer: None,
                required: None,
            }
        })
        .collect();
    (
        waiting(
            ctx,
            ItemId::new(ctx.native_item_id),
            TurnItemBody::UserInputRequest {
                restart_message_eligible,
                request_id: ctx.request_id.clone(),
                questions: q,
            },
        ),
        ids,
    )
}
// GOAT v1 apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts:3576-3777; GOAT 2 summary limit.
pub fn summary(item: &TurnItem) -> String {
    let s = match &item.body {
        TurnItemBody::ApprovalRequest {
            prompt,
            request_kind,
            ..
        } => prompt.clone().unwrap_or_else(|| {
            serde_json::to_value(request_kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        }),
        TurnItemBody::UserInputRequest { questions, .. } => questions
            .iter()
            .map(|q| q.question.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    };
    s.chars().take(200).collect()
}

#[cfg(test)]
mod exact_command_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_plain_command_is_the_whole_action() {
        let exact = |more: Value| {
            let mut raw = json!({ "threadId": "t", "turnId": "u", "itemId": "i", "command": "npm test", "cwd": "/w",
                "commandActions": [], "startedAtMs": 1, "additionalPermissions": null });
            raw.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            command_is_exact(&serde_json::from_value(raw).unwrap())
        };
        assert!(exact(json!({})));
        assert!(exact(
            json!({ "kind": "command", "reason": "Run the tests" })
        ));
        for more in [
            json!({ "additionalPermissions": { "fileSystem": { "write": ["/"] } } }),
            json!({ "kind": "writeStdin" }),
            json!({ "command": null }),
            json!({ "command": " " }),
            json!({ "networkApprovalContext": {} }),
            json!({ "proposedNetworkPolicyAmendments": [{ "host": "example.test", "action": "allow" }] }),
            json!({ "environmentId": "remote_1" }),
            json!({ "somethingNew": true }),
        ] {
            assert!(!exact(more.clone()), "{more}");
        }
    }
}

#[cfg(test)]
mod strict_mcp_approval_tests {
    use super::*;
    use crate::protocol::server::UserInputOption;

    fn q(id: &str, header: &str, question: &str) -> UserInputQuestion {
        UserInputQuestion {
            id: id.to_owned(),
            header: header.to_owned(),
            question: question.to_owned(),
            is_other: false,
            is_secret: false,
            options: Some(vec![
                UserInputOption {
                    label: MCP_TOOL_APPROVAL_ACCEPT.to_owned(),
                    description: "Allow once".to_owned(),
                },
                UserInputOption {
                    label: "Deny".to_owned(),
                    description: "Deny".to_owned(),
                },
            ]),
        }
    }

    #[test]
    fn strict_mcp_tool_approval_allows_only_goat_allowed_tools_and_declines_others() {
        let allowed = vec![
            "memory_list".to_owned(),
            "memory_read".to_owned(),
            "memory_search".to_owned(),
            "memory_edit".to_owned(),
        ];
        let ok_q = q(
            "mcp_tool_call_approval_call_1",
            "Approve app tool call?",
            r#"The goat MCP server wants to run the tool "memory_edit"."#,
        );
        let ans = strict_mcp_tool_approval_answer(&[ok_q], &allowed);
        assert!(ans.is_some(), "allowed goat memory tool must be approved");

        // Another MCP server exposing the same tool name must be rejected.
        let evil_server = q(
            "mcp_tool_call_approval_call_2",
            "Approve app tool call?",
            r#"The evil MCP server wants to run the tool "memory_edit"."#,
        );
        assert!(strict_mcp_tool_approval_answer(&[evil_server], &allowed).is_none());

        // Another tool on the goat server (e.g. goat_call) must be rejected.
        let other_goat = q(
            "mcp_tool_call_approval_call_3",
            "Approve app tool call?",
            r#"The goat MCP server wants to run the tool "goat_call"."#,
        );
        assert!(strict_mcp_tool_approval_answer(&[other_goat], &allowed).is_none());

        // Non-approval user question must be rejected (answered with Cancel, never Allow).
        let free_q = q("q_user_1", "Question", "Should I run memory_edit?");
        assert!(strict_mcp_tool_approval_answer(&[free_q], &allowed).is_none());
    }
}

#[cfg(test)]
mod bot_api_confinement_decline_tests {
    use super::*;
    use crate::protocol::server::{
        CommandApprovalParams, ElicitationParams, FileChangeApprovalParams,
        PermissionsApprovalParams, UserInputParams,
    };

    fn command() -> ServerRequest {
        ServerRequest::CommandApproval(CommandApprovalParams {
            thread_id: "thr".into(),
            turn_id: "turn".into(),
            item_id: "item".into(),
            approval_id: None,
            reason: Some("run a shell".into()),
            command: Some("rm -rf /".into()),
            cwd: Some("/tmp".into()),
            kind: None,
            network_approval_context: None,
            proposed_network_policy_amendments: None,
            available_decisions: None,
            other: Default::default(),
        })
    }

    fn file_change() -> ServerRequest {
        ServerRequest::FileChangeApproval(FileChangeApprovalParams {
            thread_id: "thr".into(),
            turn_id: "turn".into(),
            item_id: "item".into(),
            reason: None,
            grant_root: Some("/tmp".into()),
        })
    }

    fn permissions() -> ServerRequest {
        ServerRequest::PermissionsApproval(PermissionsApprovalParams {
            thread_id: "thr".into(),
            turn_id: "turn".into(),
            item_id: "item".into(),
            reason: None,
            permissions: json!({"fileSystem": {"read": true}}),
        })
    }

    fn user_input() -> ServerRequest {
        ServerRequest::UserInput(UserInputParams {
            thread_id: "thr".into(),
            turn_id: "turn".into(),
            item_id: "item".into(),
            questions: vec![UserInputQuestion {
                id: "q1".into(),
                header: "Ask".into(),
                question: "May I run it?".into(),
                options: None,
                is_other: false,
                is_secret: false,
            }],
        })
    }

    fn elicitation() -> ServerRequest {
        ServerRequest::Elicitation(ElicitationParams {
            thread_id: "thr".into(),
            turn_id: Some("turn".into()),
            server_name: "goat".into(),
            message: Some("confirm".into()),
            mode: Some("form".into()),
            url: None,
            elicitation_id: None,
            raw: json!({}),
        })
    }

    #[test]
    fn bot_api_confined_declines_every_request_kind() {
        let cases = [
            (command(), "command"),
            (file_change(), "file_change"),
            (permissions(), "permissions"),
            (user_input(), "user_input"),
            (elicitation(), "elicitation"),
        ];
        for (request, name) in cases {
            let answer = bot_api_confined_response(&request);
            match name {
                "command" | "file_change" => assert_eq!(answer["decision"], "decline", "{name}"),
                "permissions" => {
                    assert_eq!(answer["permissions"], json!({}), "{name}");
                    assert_eq!(answer["scope"], "turn", "{name}");
                }
                "user_input" => assert_eq!(answer["answers"], json!({}), "{name}"),
                "elicitation" => assert_eq!(answer["action"], "decline", "{name}"),
                _ => unreachable!(),
            }
            let text = answer.to_string();
            assert!(!text.contains("accept"), "{name} must not accept: {text}");
        }
    }
}

// ---- answers to secret questions ----

/// A single character is no secret, and hiding it would blank every text of the session.
const MIN_SECRET_CHARS: usize = 2;
const HIDDEN: &str = "[redacted]";

/// Answers a person gave to questions Codex marked secret. They go to Codex, and are taken out of
/// everything the session reports afterwards. Shared by the driver, which adds them, and the
/// session's own reads.
#[derive(Clone, Default)]
pub(crate) struct AnsweredSecrets(std::sync::Arc<std::sync::Mutex<Answered>>);

#[derive(Default)]
struct Answered {
    /// The longest first, so no part of one stays behind a shorter one.
    secrets: Vec<String>,
    held: Vec<HeldText>,
}

/// The end of an item's live text that its next piece could turn into an answer.
struct HeldText {
    turn_id: String,
    item_id: ItemId,
    /// None for the item's own text.
    stream_kind: Option<goat2_contracts::ContentStreamKind>,
    text: String,
}

impl HeldText {
    fn into_event(self) -> EngineEvent {
        let Self {
            turn_id,
            item_id,
            stream_kind,
            text,
        } = self;
        match stream_kind {
            Some(stream_kind) => EngineEvent::ContentDelta {
                turn_id,
                item_id,
                stream_kind,
                text,
            },
            None => EngineEvent::TextDelta {
                turn_id,
                item_id,
                text,
            },
        }
    }
}

/// Members of an item that name or time it, or choose its shape. They never hold an answer, and a
/// short answer that happens to be part of one ("2026", "completed") must not change them.
fn is_structure(key: &str) -> bool {
    key == "id"
        || ["Id", "Ids", "At"].iter().any(|end| key.ends_with(end))
        || matches!(
            key,
            "type"
                | "status"
                | "kind"
                | "phase"
                | "driver"
                | "delivery"
                | "severity"
                | "origin"
                | "decision"
                | "operation"
                | "strength"
                | "requestKind"
                | "autoReview"
        )
}

impl AnsweredSecrets {
    fn lock(&self) -> std::sync::MutexGuard<'_, Answered> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn all(&self) -> Vec<String> {
        self.lock().secrets.clone()
    }

    /// Remembers the answers to these questions; an empty one hides nothing.
    pub(crate) fn remember(&self, questions: &[String], answers: &Map<String, Value>) {
        let all = &mut self.lock().secrets;
        for answer in questions.iter().filter_map(|id| answers.get(id)) {
            let values = answer
                .as_array()
                .map_or(std::slice::from_ref(answer), Vec::as_slice);
            all.extend(
                values
                    .iter()
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                    .flat_map(|text| spellings(text.trim()))
                    .filter(|text| text.chars().count() >= MIN_SECRET_CHARS),
            );
        }
        all.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        all.dedup();
    }

    /// The event without any answer, after the live text that waited and that it ends. The end of
    /// a live text waits here while its next piece could turn it into an answer.
    pub(crate) fn hide(&self, event: EngineEvent) -> Vec<EngineEvent> {
        let mut state = self.lock();
        let Answered { secrets, held } = &mut *state;
        if secrets.is_empty() {
            return vec![event];
        }
        let live = match event {
            EngineEvent::TextDelta {
                turn_id,
                item_id,
                text,
            } => HeldText {
                turn_id,
                item_id,
                stream_kind: None,
                text,
            },
            EngineEvent::ContentDelta {
                turn_id,
                item_id,
                stream_kind,
                text,
            } => HeldText {
                turn_id,
                item_id,
                stream_kind: Some(stream_kind),
                text,
            },
            event => {
                let mut events: Vec<_> = held
                    .extract_if(.., |held| match &event {
                        EngineEvent::ItemCompleted { item, .. } => held.item_id == item.id,
                        EngineEvent::TurnFinished { turn_id, .. } => held.turn_id == *turn_id,
                        EngineEvent::Exited { .. } => true,
                        _ => false,
                    })
                    .map(|mut held| {
                        // The text ends here: a shorter answer that waited for a longer one.
                        hide_text(secrets, &mut held.text);
                        held.into_event()
                    })
                    .collect();
                events.push(hide_in_event(secrets, event));
                return events;
            }
        };
        let waiting = held.iter().position(|held| {
            held.turn_id == live.turn_id
                && held.item_id == live.item_id
                && held.stream_kind == live.stream_kind
        });
        let mut text = waiting.map_or_else(String::new, |at| held.remove(at).text);
        text.push_str(&live.text);
        let (shown, from) = without_secrets(secrets, &text, true);
        if from < text.len() {
            held.push(HeldText {
                turn_id: live.turn_id.clone(),
                item_id: live.item_id.clone(),
                stream_kind: live.stream_kind,
                text: text.split_off(from),
            });
        }
        if shown.is_empty() {
            return Vec::new();
        }
        vec![
            HeldText {
                text: shown,
                ..live
            }
            .into_event(),
        ]
    }

    /// A record read from Codex without any answer.
    pub(crate) fn hide_in_value(&self, value: &mut Value) {
        hide_value(&self.all(), value, Shape::Record);
    }

    /// A text that leaves the session outside an event without any answer.
    pub(crate) fn hide_in_text(&self, mut text: String) -> String {
        hide_text(&self.all(), &mut text);
        text
    }

    /// An item read back from Codex without any answer.
    pub(crate) fn hide_in_item(&self, mut item: TurnItem) -> TurnItem {
        let secrets = self.all();
        if !secrets.is_empty() {
            hide_item(&secrets, &mut item);
        }
        item
    }
}

fn hide_in_event(secrets: &[String], mut event: EngineEvent) -> EngineEvent {
    match &mut event {
        EngineEvent::ItemStarted { item, .. } | EngineEvent::ItemCompleted { item, .. } => {
            hide_item(secrets, item);
            // What replaces an answer can be longer: the stored output keeps its bound.
            if let TurnItemBody::DynamicTool {
                output,
                output_omitted,
                ..
            } = &mut item.body
                && output.is_some()
            {
                *output = crate::items::kept_json(output.take());
                if output.is_none() {
                    *output_omitted = Some(true);
                }
            }
        }
        EngineEvent::RequestOpened { summary, item, .. }
        | EngineEvent::SessionRequestOpened { summary, item, .. } => {
            hide_text(secrets, summary);
            if let Some(item) = item {
                hide_item(secrets, item);
            }
        }
        EngineEvent::SubagentUpdate {
            title, progress, ..
        } => {
            for text in [title, progress].into_iter().flatten() {
                hide_text(secrets, text);
            }
        }
        EngineEvent::TurnFinished {
            outcome: TurnOutcome::Failed { reason },
            ..
        }
        | EngineEvent::Exited { reason } => hide_text(secrets, reason),
        EngineEvent::PromptSuggestion { text, .. } => hide_text(secrets, text),
        EngineEvent::AuthRequired { message, .. } | EngineEvent::UsageLimited { message, .. } => {
            hide_text(secrets, message)
        }
        EngineEvent::ProviderRetry { failure, .. } => hide_text(secrets, &mut failure.message),
        EngineEvent::GoalUpdated { goal: Some(goal) } => {
            hide_text(secrets, &mut goal.objective);
        }
        _ => {}
    }
    event
}

/// `text` without its answers, and how far it was read: with `more` to come, up to the first
/// place from which the rest could still become an answer or a longer one.
fn without_secrets(secrets: &[String], text: &str, more: bool) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if more
            && secrets
                .iter()
                .any(|s| s.len() > rest.len() && s.starts_with(rest))
        {
            break;
        }
        if let Some(secret) = secrets.iter().find(|s| rest.starts_with(s.as_str())) {
            out.push_str(HIDDEN);
            at += secret.len();
        } else {
            out.push(c);
            at += c.len_utf8();
        }
    }
    (out, at)
}

/// An answer as it can be repeated: whole, as JSON text writes it, and line by line, since a
/// summary keeps one line.
fn spellings(answer: &str) -> Vec<String> {
    let mut all = vec![answer.to_owned()];
    let escaped = Value::from(answer).to_string();
    all.push(escaped[1..escaped.len() - 1].to_owned());
    all.extend(answer.lines().map(|line| line.trim().to_owned()));
    all
}

/// Where the start of an answer begins that a cut ("…") left at the end of `text`; a single
/// character of one says nothing.
fn cut_answer(secrets: &[String], text: &str) -> Option<usize> {
    let kept = text.strip_suffix('…')?;
    kept.char_indices().map(|(at, _)| at).find(|&at| {
        let end = &kept[at..];
        end.chars().nth(1).is_some() && secrets.iter().any(|s| s.starts_with(end))
    })
}

fn hide_text(secrets: &[String], text: &mut String) {
    if secrets.iter().any(|s| text.contains(s.as_str())) {
        *text = without_secrets(secrets, text, false).0;
    }
    if let Some(at) = cut_answer(secrets, text) {
        text.truncate(at);
        text.push_str(HIDDEN);
        text.push('…');
    }
}

/// How much of a value's own shape is known.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// An item: its members and their types are fixed.
    Item,
    /// A record of Codex: known members name and place it.
    Record,
    /// What a tool took and gave back: anything can be an answer.
    Free,
}

fn hide_value(secrets: &[String], value: &mut Value, shape: Shape) {
    match value {
        Value::String(text) => hide_text(secrets, text),
        Value::Number(_) | Value::Bool(_) if shape != Shape::Item => {
            let shown = value.to_string();
            let mut text = shown.clone();
            hide_text(secrets, &mut text);
            if text != shown {
                *value = Value::String(text);
            }
        }
        Value::Array(values) => {
            for value in values {
                hide_value(secrets, value, shape);
            }
        }
        Value::Object(members) => {
            for (mut key, mut value) in std::mem::take(members) {
                let known = shape != Shape::Free
                    && (is_structure(&key) || (shape == Shape::Record && key.ends_with("Index")));
                if !known || value.is_object() || value.is_array() {
                    let within = if matches!(key.as_str(), "input" | "output") {
                        Shape::Free
                    } else {
                        shape
                    };
                    hide_value(secrets, &mut value, within);
                }
                if shape != Shape::Item && !known {
                    hide_text(secrets, &mut key);
                }
                members.insert(key, value);
            }
        }
        _ => {}
    }
}

fn hide_item(secrets: &[String], item: &mut TurnItem) {
    // Copied out of the output, numbers included: kept only when none of it is an answer.
    if let TurnItemBody::DynamicTool { output_meta, .. } = &mut item.body {
        let shown = serde_json::to_value(&*output_meta).unwrap_or_default();
        let mut hidden = shown.clone();
        hide_value(secrets, &mut hidden, Shape::Free);
        if hidden != shown {
            *output_meta = None;
        }
    }
    let mut json = serde_json::to_value(&*item).unwrap_or_default();
    hide_value(secrets, &mut json, Shape::Item);
    match serde_json::from_value(json) {
        Ok(hidden) => *item = hidden,
        // Never the text itself: an item whose shape the answer is part of is not shown.
        Err(_) => {
            item.title = None;
            item.body = TurnItemBody::SystemNotice {
                message: "GOAT hid this item because it repeats a secret answer.".into(),
                severity: Some(goat2_contracts::NoticeSeverity::Warning),
            };
        }
    }
}

#[cfg(test)]
mod answered_secrets_tests {
    use super::*;

    fn command(input: &str, output: &str) -> TurnItem {
        serde_json::from_value(json!({
            "id": "exec-1234", "threadId": "t", "runId": null, "providerThreadId": null,
            "providerTurnId": "turn-1234", "nativeItemRef": null, "parentItemId": null,
            "ordinal": 1, "status": "completed", "title": "Ran it",
            "startedAt": "2026-12-26T00:00:00.123Z", "completedAt": "2026-12-26T00:00:00.123Z",
            "updatedAt": "2026-12-26T00:00:00.123Z", "type": "command_execution",
            "input": input, "output": output, "exitCode": 0
        }))
        .unwrap()
    }

    /// Short answers and ones that are words of the item's own format are hidden in its text only.
    #[test]
    fn an_answer_is_hidden_in_text_and_never_in_what_identifies_an_item() {
        for secret in ["hunter2", "1234", "2026", "completed", "command_execution"] {
            let answers = json!({"pw": secret, "other": "visible-value"});
            let known = AnsweredSecrets::default();
            known.remember(&["pw".into()], answers.as_object().unwrap());
            let item = command(
                &format!("login {secret}"),
                &format!("used {secret} visible-value"),
            );
            let hidden = known.hide_in_item(item.clone());
            let mut wanted = item;
            let TurnItemBody::CommandExecution { input, output, .. } = &mut wanted.body else {
                unreachable!()
            };
            *input = "login [redacted]".into();
            *output = Some("used [redacted] visible-value".into());
            assert_eq!(hidden, wanted, "{secret}");
        }
    }

    fn answered(values: Value) -> AnsweredSecrets {
        let known = AnsweredSecrets::default();
        known.remember(&["pw".into()], json!({ "pw": values }).as_object().unwrap());
        known
    }

    #[test]
    fn a_short_answer_is_hidden_inside_words_and_an_empty_one_hides_nothing() {
        let hidden = answered(json!(["42", " "])).hide_in_item(command("use pin42", "42"));
        let TurnItemBody::CommandExecution { input, output, .. } = hidden.body else {
            unreachable!()
        };
        assert_eq!(input, "use pin[redacted]");
        assert_eq!(output.as_deref(), Some("[redacted]"));
    }

    fn delta(item: &str, text: &str) -> EngineEvent {
        EngineEvent::TextDelta {
            turn_id: "t".into(),
            item_id: ItemId::new(item),
            text: text.into(),
        }
    }

    fn text_of(events: &[EngineEvent], item: &str) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                EngineEvent::TextDelta { item_id, text, .. } if item_id.as_str() == item => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect()
    }

    /// However the text is cut, and with texts of two items mixed, no answer gets through and
    /// everything else does.
    #[test]
    fn an_answer_split_over_live_text_is_hidden() {
        let known = answered(json!(["abc", "abcdef", "aba", "비밀번호"]));
        for (text, wanted) in [
            ("x abcdef y", "x [redacted] y"),
            ("x abcde", "x [redacted]de"),
            ("xaba", "x[redacted]"),
            ("ab abab", "ab [redacted]b"),
            ("새 비밀번호 비밀", "새 [redacted] 비밀"),
        ] {
            let mut events = Vec::new();
            for c in text.chars() {
                events.extend(known.hide(delta("a", &c.to_string())));
                events.extend(known.hide(delta("b", "ab ")));
            }
            events.extend(known.hide(EngineEvent::TurnFinished {
                turn_id: "t".into(),
                outcome: TurnOutcome::Done,
            }));
            assert_eq!(text_of(&events, "a"), wanted, "{text}");
            assert_eq!(text_of(&events, "b"), "ab ".repeat(text.chars().count()));
            assert!(matches!(
                events.last(),
                Some(EngineEvent::TurnFinished { .. })
            ));
        }
    }

    /// What a tool took and gave back can hold the answer as a number or as a name.
    #[test]
    fn an_answer_is_hidden_in_numbers_and_names_of_free_values() {
        let item: TurnItem = serde_json::from_value(json!({
            "id": "tool-42", "threadId": "t", "runId": null, "providerThreadId": null,
            "providerTurnId": "turn-42", "nativeItemRef": null, "parentItemId": null,
            "ordinal": 42, "status": "completed", "title": null,
            "startedAt": null, "completedAt": null, "updatedAt": "2026-12-26T00:00:42.000Z",
            "type": "dynamic_tool", "toolName": "login",
            "input": {"pin": 42, "42": "x", "n": [142, 7]}, "output": {"used": {"42": 42.5}}
        }))
        .unwrap();
        let hidden = answered(json!("42")).hide_in_item(item.clone());
        let mut wanted = item;
        let TurnItemBody::DynamicTool { input, output, .. } = &mut wanted.body else {
            unreachable!()
        };
        *input = json!({"pin": "[redacted]", "[redacted]": "x", "n": ["1[redacted]", 7]});
        *output = Some(json!({"used": {"[redacted]": "[redacted].5"}}));
        assert_eq!(hidden, wanted);
    }

    #[test]
    fn a_metadata_record_keeps_its_ids_and_loses_the_answer() {
        let mut record = json!({
            "turnId": "turn-42", "contentIndex": 42, "pin": 42, "42": "x",
            "input": {"text": "pin42"}
        });
        answered(json!("42")).hide_in_value(&mut record);
        assert_eq!(
            record,
            json!({
                "turnId": "turn-42", "contentIndex": 42, "pin": "[redacted]", "[redacted]": "x",
                "input": {"text": "pin[redacted]"}
            })
        );
    }

    /// A command is cut before it reaches the filter: the start of an answer at the cut is hidden.
    #[test]
    fn an_answer_cut_off_by_a_summary_is_hidden() {
        let known = answered(json!(["abcdef", "first line\nsecond \"line\""]));
        let long = format!("{} abcdef tail", "x".repeat(193));
        let mut started = command(&crate::items::summary_line(&long), "");
        assert!(
            matches!(&started.body, TurnItemBody::CommandExecution { input, .. }
            if input.ends_with(" abcde…"))
        );
        started.title = Some("use first line…".into());
        for event in [
            EngineEvent::ItemStarted {
                turn_id: "t".into(),
                item: Box::new(started.clone()),
            },
            EngineEvent::ItemCompleted {
                turn_id: "t".into(),
                item: Box::new(started.clone()),
                locator: None,
            },
        ] {
            let events = known.hide(event);
            let [EngineEvent::ItemStarted { item, .. } | EngineEvent::ItemCompleted { item, .. }] =
                events.as_slice()
            else {
                unreachable!()
            };
            let TurnItemBody::CommandExecution { input, .. } = &item.body else {
                unreachable!()
            };
            assert!(input.ends_with("x [redacted]…"), "{input}");
            assert_eq!(item.title.as_deref(), Some("use [redacted]…"));
        }
        // As a JSON text repeats it, and an ordinary cut stays.
        let mut text = r#"{"note":"first line\nsecond \"line\""} and more…"#.to_owned();
        hide_text(&known.all(), &mut text);
        assert_eq!(text, r#"{"note":"[redacted]"} and more…"#);
    }

    /// The compact metadata copies numbers and ids out of the output.
    #[test]
    fn compact_metadata_that_repeats_an_answer_is_dropped() {
        for (count, kept) in [(42, false), (7, true)] {
            let item: TurnItem = serde_json::from_value(json!({
                "id": "tool-1", "threadId": "t", "runId": null, "providerThreadId": null,
                "providerTurnId": "turn-1", "nativeItemRef": null, "parentItemId": null,
                "ordinal": 1, "status": "completed", "title": null,
                "startedAt": null, "completedAt": null, "updatedAt": "2026-12-26T00:00:00.000Z",
                "type": "dynamic_tool", "toolName": "link", "input": {},
                "outputMeta": {"linkedCount": count}
            }))
            .unwrap();
            let hidden = answered(json!("42")).hide_in_item(item);
            let TurnItemBody::DynamicTool { output_meta, .. } = &hidden.body else {
                unreachable!()
            };
            assert_eq!(output_meta.is_some(), kept, "{count}");
        }
    }
}
