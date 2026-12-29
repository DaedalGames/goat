//! G16 H2: context handoff preparation and delivery across provider instances.
//!
//! Ported from GOAT v1 (`origin/dev` `7514fe58d14`):
//! - `packages/provider-core/src/server/handoffBudget.ts` (`HANDOFF_BYTE_CAP`,
//!   `MAX_LISTED_OMITTED_ITEMS`, eligible item formatting, intact-item priority selection,
//!   coverage header and `[Historical ...]` item framing)
//! - `apps/server/src/orchestration-v2/ContextHandoffService.ts` (`prepareProviderHandoff`)
//! - `apps/server/src/orchestration-v2/ContextHandoffDelivery.ts` (`isSlashCommandMessage`,
//!   delivery coverage wrapper)
//! - `apps/server/src/orchestration-v2/ContextHandoffTurnItem.ts` (`contextHandoffTurnItem`)
//! - `apps/server/src/orchestration-v2/goat/ProviderTurnDeliverySession.ts` (`<context>\n\nUser message:\n<text>`)
//!
//! GOAT 2 adaptations:
//! - User turns are logged as `input.accepted` (+ `input.changed` edits) paired with
//!   `input.delivered (accepted)` because Codex/Claude do not emit `ItemCompleted(UserMessage)`;
//!   `ItemCompleted(UserMessage)` is also read when present (deduped per run).
//! - Every extracted string, the inline handoff prompt, and the persisted `TurnItemBody::Handoff`
//!   summary pass through both `ApprovalValues::redact` (P3-V live secrets) and
//!   `goat2_host_secrets::redact::redact_text` (shared credential/token/private-home ruleset).
//! - `TurnItemBody::Handoff` is not blob-externalized in `goat2-thread-store`, so `summary` is
//!   bounded both in UTF-8 bytes and against the serialized `ItemCompleted` payload budget
//!   (`BLOB_THRESHOLD_BYTES`).

mod extract;
mod items;
mod render;
#[cfg(test)]
mod tests;

use std::collections::HashSet;

use goat2_contracts::{
    CoveredRunOrdinals, InputId, LogEvent, LogLine, PendingHandoff, QueuedInput, RunId, ThreadCard,
    ThreadId,
};
use goat2_engine_api::EngineInput;
use goat2_host_secrets::approval_values::ApprovalValues;
use goat2_host_store::ThreadStore;

use self::extract::{HistoricalEntry, HistoricalRole, extract_entries};
use self::items::clamp_summary;
use self::render::{build_coverage_header, select_and_render};

pub use self::items::{completed_handoff_item, handoff_item_id, pending_handoff_item};

/// v1 `HANDOFF_BYTE_CAP` (`handoffBudget.ts:17`).
pub const HANDOFF_PROMPT_MAX_BYTES: usize = 64_000;
/// Cap on `TurnItemBody::Handoff.summary` stored directly in `goat.jsonl` (never blobbed).
pub const HANDOFF_SUMMARY_MAX_BYTES: usize = 16_000;

/// Output of preparing a pending provider handoff before calling `start_turn`.
#[derive(Debug, Clone)]
pub struct PreparedHandoff {
    /// Inline context block to prepend to the first turn input; `None` when the thread has no
    /// prior historical items (e.g. a native fork with no runs or lineage).
    pub prompt_context: Option<String>,
    /// Redacted, bounded summary stored on `TurnItemBody::Handoff`.
    pub summary: Option<String>,
    /// 1-based range of prior runs covered (`1..=N`), or `None` when no prior runs exist.
    pub covered_run_ordinals: Option<CoveredRunOrdinals>,
}

/// Redact live P3-V secret values first (exact value matches before partial regex rewrites), then
/// apply the shared credential/token/private-home ruleset.
pub fn redact_handoff_text(values: &ApprovalValues, text: &str) -> String {
    let without_live = values.redact(text);
    goat2_host_secrets::redact::redact_text(&without_live)
}

/// v1 `isSlashCommandMessage` (`ContextHandoffDelivery.ts:39-48`): only bare `/compact` (with no
/// attachments) defers inline handoff delivery so path-led prompts are never misclassified.
pub fn is_deferred_slash_command(batch: &[QueuedInput]) -> bool {
    if batch.len() != 1 || !batch[0].attachments.is_empty() || !batch[0].context_records.is_empty()
    {
        return false;
    }
    goat2_engine_api::codex_compact_arguments(&batch[0].text).is_some()
}

/// Prepend the rendered handoff context to the first turn input (v1
/// `ProviderTurnDeliverySession.ts:53-54`: `<context>\n\nUser message:\n<text>`).
pub fn prepend_handoff_context(prompt_context: &str, inputs: &mut [EngineInput]) {
    if prompt_context.is_empty() {
        return;
    }
    if let Some(first) = inputs.first_mut() {
        first.prepend_context(&format!("{prompt_context}\n\nUser message:\n"));
    }
}

/// Read the thread's durable history (must run on a blocking thread) and build the redacted
/// context handoff payload and summary.
pub fn prepare_provider_handoff(
    store: &dyn ThreadStore,
    thread_id: &ThreadId,
    card: &ThreadCard,
    pending: &PendingHandoff,
    current_run_id: &RunId,
    current_input_ids: &[InputId],
    values: &ApprovalValues,
) -> Result<PreparedHandoff, String> {
    prepare_provider_handoff_with_budget(
        store,
        thread_id,
        card,
        pending,
        current_run_id,
        current_input_ids,
        values,
        HANDOFF_PROMPT_MAX_BYTES,
    )
}

/// Prepare a provider handoff, using the 9-section structured checkpoint summary when
/// `pending.strategy == HandoffStrategy::CheckpointSummary`.
pub fn prepare_provider_handoff_with_secrets(
    store: &dyn ThreadStore,
    card: &ThreadCard,
    pending: &PendingHandoff,
    current_run_id: &RunId,
    current_input_ids: &[InputId],
    values: &ApprovalValues,
    provider_secrets: &[String],
) -> Result<PreparedHandoff, String> {
    let thread_id = &card.id;
    if pending.strategy == goat2_contracts::HandoffStrategy::CheckpointSummary {
        return prepare_checkpoint_summary_handoff(
            store,
            thread_id,
            current_run_id,
            values,
            provider_secrets,
            HANDOFF_PROMPT_MAX_BYTES,
        );
    }
    prepare_provider_handoff_with_budget(
        store,
        thread_id,
        card,
        pending,
        current_run_id,
        current_input_ids,
        values,
        HANDOFF_PROMPT_MAX_BYTES,
    )
}

fn prepare_checkpoint_summary_handoff(
    store: &dyn ThreadStore,
    thread_id: &ThreadId,
    current_run_id: &RunId,
    values: &ApprovalValues,
    provider_secrets: &[String],
    prompt_budget: usize,
) -> Result<PreparedHandoff, String> {
    let summary = super::pre_compaction::build_structured_checkpoint_summary(
        store,
        thread_id,
        Some(current_run_id),
        values,
        provider_secrets,
    )?;
    let prompt_context = super::pre_compaction::render_structured_checkpoint_markdown(
        &summary,
        values,
        provider_secrets,
        prompt_budget,
    );
    let compact_summary = super::pre_compaction::render_structured_checkpoint_markdown(
        &summary,
        values,
        provider_secrets,
        HANDOFF_SUMMARY_MAX_BYTES.min(prompt_budget),
    );
    Ok(PreparedHandoff {
        prompt_context: Some(prompt_context),
        summary: Some(compact_summary),
        covered_run_ordinals: None,
    })
}

// discipline-allow: suppression-reason lifted unchanged from goat2-host-core/src/core/handoff.rs
#[allow(clippy::too_many_arguments)]
fn prepare_provider_handoff_with_budget(
    store: &dyn ThreadStore,
    thread_id: &ThreadId,
    card: &ThreadCard,
    pending: &PendingHandoff,
    current_run_id: &RunId,
    current_input_ids: &[InputId],
    values: &ApprovalValues,
    prompt_budget: usize,
) -> Result<PreparedHandoff, String> {
    if pending.strategy == goat2_contracts::HandoffStrategy::CheckpointSummary {
        return prepare_checkpoint_summary_handoff(
            store,
            thread_id,
            current_run_id,
            values,
            &[],
            prompt_budget,
        );
    }
    let lines = super::fork::source::read_source_lines(store, thread_id)
        .map_err(|err| err.message.clone())?;
    let current_inputs: HashSet<&InputId> = current_input_ids.iter().collect();

    // Filter strictly to the active branch path after the latest active-branch `session.cleared`
    // so neither pre-`/clear` messages nor inactive/replaced branch turns ever leak into handoff.
    let clear_idx = lines
        .iter()
        .rposition(|line| matches!(line.event, LogEvent::SessionCleared(_)));
    let effective_lines = super::branch::active_branch_lines_at(&lines, None, None);

    let (prior_runs, mut entries) = extract_entries(
        store,
        thread_id,
        &effective_lines,
        current_run_id,
        &current_inputs,
        values,
        prompt_budget,
    )?;

    // A native fork switched before any run of its own carries its fork lineage history if
    // available (otherwise empty history still settles the pending handoff cleanly), unless
    // the thread explicitly cleared its context via `/clear`.
    if entries.is_empty()
        && clear_idx.is_none()
        && let Some(lineage) = &card.forked_from
    {
        let ancestor_lines = super::fork::source::read_source_lines(store, &lineage.thread_id)
            .map_err(|err| err.message.clone())?;
        let text = super::fork::history::portable_context(
            store,
            lineage,
            &ancestor_lines,
            Some(prompt_budget),
        )
        .map_err(|err| err.message.clone())?;
        let redacted = redact_handoff_text(values, &text);
        if !redacted.trim().is_empty() {
            entries.push(HistoricalEntry {
                role: HistoricalRole::User,
                kind: "fork_lineage",
                item_id: format!("fork:{}:{}", lineage.thread_id.as_str(), lineage.seq),
                run_id: lineage
                    .run_id
                    .as_ref()
                    .map(|r| r.to_string())
                    .unwrap_or_else(|| "fork".to_owned()),
                status: "completed".to_owned(),
                run_status: None,
                text: redacted,
                oversized: false,
            });
        }
    }

    let covered_run_ordinals = (prior_runs > 0).then_some(CoveredRunOrdinals {
        from: 1,
        to: prior_runs,
    });

    if entries.is_empty() {
        return Ok(PreparedHandoff {
            prompt_context: None,
            summary: None,
            covered_run_ordinals,
        });
    }

    let first_id = entries
        .first()
        .map(|e| e.item_id.as_str())
        .unwrap_or("none");
    let last_id = entries.last().map(|e| e.item_id.as_str()).unwrap_or("none");
    let coverage = build_coverage_header(
        thread_id,
        &pending.strategy,
        covered_run_ordinals.as_ref(),
        first_id,
        last_id,
    );
    let rendered = select_and_render(thread_id, &coverage, &entries, prompt_budget);
    let prompt_context = redact_handoff_text(values, &rendered);
    let summary = Some(clamp_summary(&prompt_context));

    Ok(PreparedHandoff {
        prompt_context: Some(prompt_context),
        summary,
        covered_run_ordinals,
    })
}

/// Inputs for rendering redacted Track B branch carryover context.
pub(super) struct BranchCarryoverRender<'a> {
    pub thread_id: &'a ThreadId,
    pub active_lines: &'a [LogLine],
    pub current_run_id: &'a RunId,
    pub current_input_ids: &'a [InputId],
    pub values: &'a ApprovalValues,
    pub provider_secrets: &'a [String],
    pub prompt_budget: usize,
}

/// Render redacted, budget-bounded conversation context from pre-filtered active-branch log lines
/// for Track B branch carryover (reusing the exact handoff redaction & intact-item budget).
pub(super) fn render_branch_carryover_from_lines(
    store: &dyn ThreadStore,
    req: BranchCarryoverRender<'_>,
) -> Result<Option<String>, String> {
    let current_inputs: HashSet<&InputId> = req.current_input_ids.iter().collect();
    let (_, entries) = extract_entries(
        store,
        req.thread_id,
        req.active_lines,
        req.current_run_id,
        &current_inputs,
        req.values,
        req.prompt_budget,
    )?;
    if entries.is_empty() {
        return Ok(None);
    }
    let header =
        "[Conversation branch context — prior turns on this active branch before continuing:]";
    let rendered = select_and_render(req.thread_id, header, &entries, req.prompt_budget);
    let mut prompt_context = redact_handoff_text(req.values, &rendered);
    for secret in req.provider_secrets {
        if secret.len() >= 8 && prompt_context.contains(secret.as_str()) {
            prompt_context = prompt_context.replace(secret.as_str(), "[REDACTED]");
        }
    }
    Ok(Some(prompt_context))
}
