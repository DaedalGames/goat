//! Test-only semantic consolidation validation and optional tier runner helpers.

use super::super::*;
use super::{
    DreamConsolidationBounds, DreamExecutionTier, DreamModelConsentConfig, DreamModelPolicy,
    DreamProviderPool, DreamSanitizedDocument, DreamSemanticConsolidator, DreamSemanticError,
    DreamSemanticFileProposal, DreamSemanticRequest, build_sanitized_semantic_data_block,
    resolve_dream_model, resolved_model_for_tier,
};

/// Validates a semantic consolidator file proposal against path allowlist, size bounds, secret/PII
/// rules, staged demotion-archive preservation, and the claim-level diff gate against the Tier 0
/// staged output (`tier0_content`) so a semantic model can never drop newly staged episodic facts
/// or staged `<!-- demoted:... -->` archive blocks.
pub(in crate::memory::dream) fn validate_semantic_file_proposal(
    proposal: &DreamSemanticFileProposal,
    allowed_paths: &BTreeSet<String>,
    tier0_content: &str,
    tombstones: &[ForgetTombstone],
    max_output_chars: usize,
) -> Result<(), String> {
    if !allowed_paths.contains(&proposal.path) {
        return Err(format!("disallowed_target_path:{}", proposal.path));
    }
    if proposal.path.contains("..")
        || proposal.path.starts_with('/')
        || proposal.path.starts_with('.')
        || proposal.path == "forgotten.jsonl"
    {
        return Err(format!("invalid_target_path:{}", proposal.path));
    }
    if proposal.proposed_content.chars().count() > max_output_chars {
        return Err("proposal_exceeds_output_char_cap".to_owned());
    }
    if let Err(rules) = scan_for_secrets_and_pii(&proposal.proposed_content) {
        return Err(format!("proposal_secret_or_pii:{}", rules.join(",")));
    }
    // Layer 3: MemoryTrustGate (count-based provenance/pin/demotion forgery & instruction boundary).
    MemoryTrustGate::validate_edit(
        &proposal.path,
        tier0_content,
        &proposal.proposed_content,
        TrustGateMode::UntrustedLlm,
    )
    .map_err(|e| format!("trust_gate_failed:{e:?}"))?;
    // Every SHA-256-verified `<!-- demoted:... -->` archive block staged by Tier 0 MUST survive
    // intact in the semantic proposal so L1 archive dependencies can never be silently dropped.
    let mut tier0_archived = BTreeSet::new();
    collect_demoted_keys_from_markdown(tier0_content, &mut tier0_archived);
    if !tier0_archived.is_empty() {
        let mut proposed_archived = BTreeSet::new();
        collect_demoted_keys_from_markdown(&proposal.proposed_content, &mut proposed_archived);
        if !tier0_archived.is_subset(&proposed_archived) {
            return Err("proposal_dropped_demoted_archive".to_owned());
        }
    }
    // Layer 2: AntiWipeoutGuard + Claim-level diff gate against `tier0_content`.
    AntiWipeoutGuard::default()
        .check_single_file(
            &proposal.path,
            tier0_content,
            &proposal.proposed_content,
            tombstones,
            &BTreeSet::new(),
            CleanupGateOptions::default(),
        )
        .map_err(|e| format!("anti_wipeout_failed:{e:?}"))?;
    validate_claim_level_diff_gate_with_archive(
        &proposal.path,
        tier0_content,
        &proposal.proposed_content,
        tombstones,
        &BTreeSet::new(),
    )
    .map_err(|e| format!("claim_gate_failed:{e:?}"))
}

/// Outcome of attempting optional Tier 1 / Tier 2 semantic consolidation on top of Tier 0 plans.
pub(in crate::memory::dream) struct SemanticTierOutcome {
    pub executed_tier: DreamExecutionTier,
    pub resolved_model: Option<String>,
    pub fallback_reason: Option<String>,
    pub accepted_rewrites: BTreeMap<String, String>,
    pub conflicts: Vec<MemoryDreamConflict>,
}

/// Resolves the Dreaming model tier and, when Tier 1 / Tier 2 is authorized and available, invokes
/// the sandboxed read-only [`DreamSemanticConsolidator`] under hard input/output/time bounds.
///
/// - Model/provider execution failures fall back cleanly to Tier 0 with `fallback_reason`.
/// - Unsafe/policy-violating proposals are explicitly recorded as `MemoryDreamConflict` and never
///   accepted.
#[allow(clippy::too_many_arguments)] // -- internal pipeline helper passing stage-2 references without an extra wrapper struct
pub(in crate::memory::dream) async fn run_optional_semantic_tier(
    policy: &DreamModelPolicy,
    consent: &DreamModelConsentConfig,
    pool: &dyn DreamProviderPool,
    consolidator: &dyn DreamSemanticConsolidator,
    candidates_for_tier: &[(String, bool, String, String, BTreeSet<String>)],
    tombstones: &[ForgetTombstone],
) -> SemanticTierOutcome {
    let pool_candidates = pool.list_candidates();
    let active_hint = pool.active_provider_hint();
    let resolution = resolve_dream_model(policy, consent, &pool_candidates, active_hint.as_ref());

    if matches!(resolution.tier, DreamExecutionTier::Tier0Deterministic) {
        return SemanticTierOutcome {
            resolved_model: None,
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            fallback_reason: resolution.fallback_reason,
            accepted_rewrites: BTreeMap::new(),
            conflicts: Vec::new(),
        };
    }
    if candidates_for_tier.is_empty() {
        return SemanticTierOutcome {
            resolved_model: None,
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            fallback_reason: Some("no_candidates_for_semantic_tier".to_owned()),
            accepted_rewrites: BTreeMap::new(),
            conflicts: Vec::new(),
        };
    }

    let bounds = DreamConsolidationBounds::default();
    let mut allowed_paths = BTreeSet::new();
    let mut documents = Vec::new();
    let mut remaining_chars = bounds.max_input_chars;
    for (path, is_l1, _base, tier0_new, _archived) in candidates_for_tier {
        allowed_paths.insert(path.clone());
        if remaining_chars < 64 {
            continue;
        }
        let block = build_sanitized_semantic_data_block(tier0_new, remaining_chars);
        remaining_chars = remaining_chars.saturating_sub(block.chars().count());
        documents.push(DreamSanitizedDocument {
            path: path.clone(),
            is_l1: *is_l1,
            sanitized_data_block: block,
        });
    }

    let req = DreamSemanticRequest {
        tier: resolution.tier.clone(),
        bounds: bounds.clone(),
        documents,
    };

    let call_res = tokio::time::timeout(bounds.timeout, consolidator.propose(req)).await;
    match call_res {
        Err(_) => SemanticTierOutcome {
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            resolved_model: None,
            fallback_reason: Some("semantic_consolidator_timeout".to_owned()),
            accepted_rewrites: BTreeMap::new(),
            conflicts: Vec::new(),
        },
        Ok(Err(DreamSemanticError::Cancelled)) => SemanticTierOutcome {
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            resolved_model: None,
            fallback_reason: Some("cancelled".to_owned()),
            accepted_rewrites: BTreeMap::new(),
            conflicts: Vec::new(),
        },
        Ok(Err(DreamSemanticError::ModelFailure { reason })) => SemanticTierOutcome {
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            resolved_model: None,
            fallback_reason: Some(format!("model_failure:{reason}")),
            accepted_rewrites: BTreeMap::new(),
            conflicts: Vec::new(),
        },
        Ok(Err(DreamSemanticError::PolicyViolation { reason })) => SemanticTierOutcome {
            executed_tier: DreamExecutionTier::Tier0Deterministic,
            resolved_model: None,
            fallback_reason: Some(format!("policy_violation:{reason}")),
            accepted_rewrites: BTreeMap::new(),
            conflicts: vec![MemoryDreamConflict {
                path: String::new(),
                kind: MemoryDreamConflictKind::UnverifiedClaim,
                existing_fact: String::new(),
                candidate_fact: reason,
                source_turn_id: None,
                resolution: "rejected_unsafe_semantic_proposal".to_owned(),
            }],
        },
        Ok(Ok(proposal)) => {
            let mut accepted_rewrites = BTreeMap::new();
            let mut conflicts = Vec::new();
            for file_prop in proposal.files {
                let lookup = candidates_for_tier
                    .iter()
                    .find(|(p, _, _, _, _)| p == &file_prop.path);
                let tier0_ref = match lookup {
                    Some((_, _, _, tier0_new, _)) => tier0_new.as_str(),
                    None => {
                        conflicts.push(MemoryDreamConflict {
                            path: file_prop.path.clone(),
                            kind: MemoryDreamConflictKind::UnverifiedClaim,
                            existing_fact: String::new(),
                            candidate_fact: format!("disallowed_target_path:{}", file_prop.path),
                            source_turn_id: None,
                            resolution: "rejected_unsafe_semantic_proposal".to_owned(),
                        });
                        continue;
                    }
                };
                match validate_semantic_file_proposal(
                    &file_prop,
                    &allowed_paths,
                    tier0_ref,
                    tombstones,
                    bounds.max_output_chars,
                ) {
                    Ok(()) => {
                        accepted_rewrites.insert(file_prop.path, file_prop.proposed_content);
                    }
                    Err(reason) => {
                        conflicts.push(MemoryDreamConflict {
                            path: file_prop.path,
                            kind: MemoryDreamConflictKind::UnverifiedClaim,
                            existing_fact: String::new(),
                            candidate_fact: reason,
                            source_turn_id: None,
                            resolution: "rejected_unsafe_semantic_proposal".to_owned(),
                        });
                    }
                }
            }
            SemanticTierOutcome {
                resolved_model: resolved_model_for_tier(&resolution.tier),
                executed_tier: resolution.tier,
                fallback_reason: resolution.fallback_reason,
                accepted_rewrites,
                conflicts,
            }
        }
    }
}
