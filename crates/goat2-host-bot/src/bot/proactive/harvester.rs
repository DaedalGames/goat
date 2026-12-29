//! Three-source incremental watermarked activity harvesters:
//! 1. Recent Threads (`Store::cards_after` + epoch/reset recovery, zero transcript scans).
//! 2. GitHub Connector (`ForgeHost::harvest_repo_activity` conditional REST ETag + `allow_reserve: false`,
//!    plus `ForgeHost::pull_request_watch_fingerprints` for same-SHA CI check & review changes).
//! 3. Opted-in Passive Slack & Discord Context Sweep (strictly read-only, oldest-first pagination,
//!    `neutralize_channel_text`, zero writes to `<dataDir>/memory/`, zero auto-replies).

use std::collections::{BTreeMap, HashMap, HashSet};

use goat2_contracts::{
    CardCursor, LatestRunOutcome, ProactiveBotSettings, ProactiveBriefingItem, ProactiveDraft,
    ProactiveSourceKind, ProactiveUrgencyTier, ThreadCard, ThreadKind, ThreadStatus,
};
use goat2_host_core::core::Host;
use goat2_host_forge::host::{ForgeHostError, HarvestedRelease, HarvestedWorkflowRun};
use goat2_host_kit::process_bg::truncate_chars;
use goat2_host_ports::core::workspace_data::WorkspaceData as _;

use super::memory_sync::{StructuredProjectActivity, StructuredThreadState, sanitize_slug};
use super::store::{ProactiveStore, SourceWatermark, sha256_hex};

const MAX_THREADS_PER_SWEEP: usize = 40;
const MAX_THREADS_PER_PROJECT: usize = 20;

mod github;
mod github_signals;
mod passive;

use github::{HOST_COOLDOWN_MS, HOST_KIND, harvest_github, host_cooldown_ms};
pub use passive::classify_passive_channel_text;
use passive::{harvest_discord_passive, harvest_slack_passive};

/// Aggregated output from one incremental harvest sweep across all enabled sources.
#[derive(Debug, Default)]
pub struct HarvestBatch {
    pub items: Vec<ProactiveBriefingItem>,
    pub drafts: Vec<ProactiveDraft>,
    pub pending_watermarks: Vec<SourceWatermark>,
    pub project_memory_updates: BTreeMap<String, Vec<StructuredProjectActivity>>,
    pub sources_scanned: Vec<String>,
    pub incomplete_sources: Vec<String>,
    pub token_cost_est: u32,
}

/// What one check reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarvestScope {
    /// A change in a local thread: no network.
    ThreadsOnly,
    AllEnabled,
}

/// The first check of a source looks back one day and no further.
pub(super) const FIRST_RUN_MS: i64 = 24 * 60 * 60 * 1000;

/// Exponential failure backoff shared by GitHub repo harvest and passive channel sweeps (5s..5m).
pub(super) fn failure_backoff_ms(failures: u32) -> i64 {
    (5_000i64 << failures.min(6)).min(300_000)
}

/// Parses an RFC 3339 timestamp into Unix epoch milliseconds.
pub(crate) fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// Marks the first run on this machine: the thread cursor goes to now, and only threads that need
/// the person and changed in the last day become items. Returns whether this was the first run.
pub(super) fn seed_first_run(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    now_ms: i64,
) -> Result<bool, String> {
    if store.baseline_ms()?.is_some() {
        return Ok(false);
    }
    let first = store.get_watermark("threads", "global")?.is_none();
    let mut batch = HarvestBatch::default();
    if first {
        harvest_threads(host, store, settings, now_ms, &mut batch);
    }
    batch.pending_watermarks.push(SourceWatermark {
        source_kind: "baseline".into(),
        source_id: "global".into(),
        updated_at_ms: now_ms,
        ..Default::default()
    });
    store.commit_harvest_batch_atomic(
        &batch.items,
        &[],
        &batch.pending_watermarks,
        // Held for the morning briefing, so turning proactive on never interrupts by itself.
        super::store::DedupStatus::Deferred,
        now_ms,
    )?;
    Ok(first)
}

/// Runs the harvesters of `scope` respecting caps, watermarks, and muted lists. `manual` is the
/// person's own "Run now", which also tries a host that is waiting after a failure.
pub async fn harvest_sources(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    scope: HarvestScope,
    manual: bool,
    now_ms: i64,
) -> HarvestBatch {
    let mut batch = HarvestBatch::default();

    if settings.sources.threads_enabled {
        harvest_threads(host, store, settings, now_ms, &mut batch);
    }
    if scope == HarvestScope::ThreadsOnly {
        return batch;
    }
    if settings.sources.github_enabled {
        harvest_github(host, store, settings, manual, now_ms, &mut batch).await;
    }
    if settings.sources.slack_enabled && !settings.sources.slack_channel_ids.is_empty() {
        harvest_slack_passive(host, store, settings, now_ms, &mut batch).await;
    }
    if settings.sources.discord_enabled && !settings.sources.discord_channel_ids.is_empty() {
        harvest_discord_passive(host, store, settings, now_ms, &mut batch).await;
    }

    batch
}

// ---------------------------------------------------------------------------
// Source 1: Recent Threads (zero transcript scans, epoch + reset safe)
// ---------------------------------------------------------------------------

fn harvest_threads(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    now_ms: i64,
    batch: &mut HarvestBatch,
) {
    batch.sources_scanned.push("threads".into());
    let wm = store
        .get_watermark("threads", "global")
        .ok()
        .flatten()
        .unwrap_or_else(|| SourceWatermark {
            source_kind: "threads".into(),
            source_id: "global".into(),
            ..Default::default()
        });

    let cursor = wm
        .epoch
        .as_deref()
        .zip(wm.cursor.as_deref().and_then(|c| c.parse::<u64>().ok()))
        .map(|(epoch, card_seq)| CardCursor {
            epoch: epoch.to_owned().into(),
            card_seq,
            remotes: Default::default(),
        });

    let read = host.store().cards_after(cursor.as_ref());
    let is_reset = read.reset.is_some();
    let mut cards = read.cards;
    let first_run = wm.cursor.is_none();
    let head = read.cursor.card_seq;
    if first_run {
        cards.retain(|card| {
            (card.needs_you.is_some() || card.status == ThreadStatus::Failed)
                && parse_rfc3339_ms(&card.updated_at).is_some_and(|at| at >= now_ms - FIRST_RUN_MS)
        });
    }
    let next_epoch = Some(read.cursor.epoch.as_str().to_owned());

    if is_reset {
        // Ascending `(updated_at, id)` order on reset so capped catch-up never skips items.
        cards.sort_by(|a, b| {
            a.updated_at
                .cmp(&b.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
    } else {
        // Ascending `card_seq` order so watermark advances strictly to last processed card.
        cards.sort_by_key(|c| c.card_seq);
    }

    let project_names: HashMap<String, String> = host
        .forge_state()
        .projects()
        .as_ref()
        .ok()
        .map(|p| {
            p.list(false)
                .into_iter()
                .map(|proj| (proj.id.as_str().to_owned(), proj.title.as_str().to_owned()))
                .collect()
        })
        .unwrap_or_default();

    let mut per_project_counts: HashMap<String, usize> = HashMap::new();
    let mut processed = 0usize;
    let mut last_processed_seq: Option<u64> = wm.cursor.as_deref().and_then(|c| c.parse().ok());
    let mut truncated = false;

    for card in &cards {
        if processed >= MAX_THREADS_PER_SWEEP {
            truncated = true;
            break;
        }
        // Never self-ingest bot root conversations or archived threads.
        if card.kind == ThreadKind::Bot || card.archived_at.is_some() {
            last_processed_seq = Some(card.card_seq);
            continue;
        }
        let project_id = card
            .project_id
            .as_ref()
            .map(|p| p.as_str())
            .unwrap_or("workspace");
        if settings.muted_projects.iter().any(|m| m == project_id) {
            last_processed_seq = Some(card.card_seq);
            continue;
        }
        // Before its title or question is read: neither an item nor project memory may name it.
        if host.keeps_workspace_data(&card.id) {
            last_processed_seq = Some(card.card_seq);
            continue;
        }
        let proj_count = per_project_counts.entry(project_id.to_owned()).or_insert(0);
        if *proj_count >= MAX_THREADS_PER_PROJECT {
            // Stop at the first unprocessed card so the global `card_seq` watermark never
            // advances past an unharvested card (resumes here on the next sweep).
            truncated = true;
            break;
        }

        if let Some((item, mem_state)) = classify_thread_card(card, project_id, &project_names) {
            *proj_count += 1;
            processed += 1;
            let slug = sanitize_slug(
                project_names
                    .get(project_id)
                    .map(String::as_str)
                    .unwrap_or(project_id),
            );
            let date = iso_date_prefix(&card.updated_at);
            batch.project_memory_updates.entry(slug).or_default().push(
                StructuredProjectActivity::Thread {
                    short_id: short_id(card.id.as_str()),
                    state: mem_state,
                    updated_date: date,
                },
            );
            batch.items.push(item);
        }
        last_processed_seq = Some(card.card_seq);
    }

    if truncated {
        batch.incomplete_sources.push("threads".into());
    }
    if first_run {
        // Everything before now is history, whatever the caps above left out.
        last_processed_seq = Some(head);
    }

    let updated_wm = SourceWatermark {
        source_kind: "threads".into(),
        source_id: "global".into(),
        epoch: next_epoch.or(wm.epoch),
        cursor: last_processed_seq.map(|s| s.to_string()),
        cursor_tie_ids: Vec::new(),
        etag: None,
        state_fingerprint: wm.state_fingerprint,
        open_pr_fps_json: None,
        consecutive_failures: 0,
        backoff_until_ms: None,
        updated_at_ms: now_ms,
    };
    batch.pending_watermarks.push(updated_wm);
}

fn classify_thread_card(
    card: &ThreadCard,
    project_id: &str,
    project_names: &HashMap<String, String>,
) -> Option<(ProactiveBriefingItem, StructuredThreadState)> {
    let project_label = project_names
        .get(project_id)
        .map(String::as_str)
        .unwrap_or(project_id);
    let updated_ms = parse_rfc3339_ms(&card.updated_at).unwrap_or(0);
    let title_clean = truncate_chars(card.title.trim(), 96);

    let make_item = |cause_key: String,
                     urgency: ProactiveUrgencyTier,
                     fallback_title: &str,
                     summary_src: &str,
                     why: &str| ProactiveBriefingItem {
        cause_key,
        source_kind: ProactiveSourceKind::Threads,
        urgency,
        title: if title_clean.is_empty() {
            fallback_title.into()
        } else {
            title_clean.clone()
        },
        summary: truncate_chars(summary_src.trim(), 180),
        source_label: format!("{project_label} · Thread"),
        mute_source_id: project_id.to_owned(),
        updated_at_ms: updated_ms,
        thread_id: Some(card.id.as_str().to_owned()),
        external_url: None,
        repo: None,
        project_id: card.project_id.as_ref().map(|p| p.as_str().to_owned()),
        draft_id: None,
        why_surfaced: why.into(),
        watch: None,
    };

    // A question whose words ask nothing ("NEEDS INPUT: none", "없음") is no reason to call the
    // person: it falls through to the thread's other states.
    let asks_nothing = card.needs_you.as_ref().is_some_and(|needs| {
        needs.kind == goat2_contracts::RequestKind::Question
            && goat2_host_ports::bot::empty_prompt::EmptyPromptFilter::asks_nothing(&needs.summary)
    });
    if let Some(needs) = card.needs_you.as_ref().filter(|_| !asks_nothing) {
        let state_hash =
            sha256_hex(format!("needs_you:{}:{}", card.updated_at, needs.summary).as_bytes());
        let item = make_item(
            format!("thread_needs_you:{}:{}", card.id, &state_hash[..12]),
            ProactiveUrgencyTier::Interrupt,
            "Thread waiting for your input",
            &needs.summary,
            "Thread is waiting for your decision or input",
        );
        return Some((item, StructuredThreadState::NeedsYou));
    }

    if card.status == ThreadStatus::Failed
        || matches!(card.latest_run_outcome, Some(LatestRunOutcome::Failed))
    {
        let ts = card
            .latest_run_completed_at
            .as_deref()
            .unwrap_or(&card.updated_at);
        let state_hash = sha256_hex(format!("failed:{ts}").as_bytes());
        let excerpt = if card.latest_answer_excerpt.trim().is_empty() {
            "Run ended with an error."
        } else {
            card.latest_answer_excerpt.as_str()
        };
        let item = make_item(
            format!("thread_failed:{}:{}", card.id, &state_hash[..12]),
            ProactiveUrgencyTier::Interrupt,
            "Thread run failed",
            excerpt,
            "Recent thread run failed",
        );
        return Some((item, StructuredThreadState::Failed));
    }

    if matches!(card.latest_run_outcome, Some(LatestRunOutcome::Completed))
        && card.latest_run_completed_at.is_some()
    {
        let ts = card
            .latest_run_completed_at
            .as_deref()
            .unwrap_or(&card.updated_at);
        let state_hash = sha256_hex(format!("completed:{ts}").as_bytes());
        let excerpt = if card.latest_answer_excerpt.trim().is_empty() {
            "Completed recent work."
        } else {
            card.latest_answer_excerpt.as_str()
        };
        let item = make_item(
            format!("thread_completed:{}:{}", card.id, &state_hash[..12]),
            ProactiveUrgencyTier::Digest,
            "Thread completed",
            excerpt,
            "Thread finished work since last check",
        );
        return Some((item, StructuredThreadState::Completed));
    }

    None
}

fn advance_iso_cursor(
    cursor: &mut Option<String>,
    tie_ids: &mut Vec<String>,
    item_ts: &str,
    tie_id: &str,
) {
    match cursor.as_deref() {
        Some(prev) if prev == item_ts => {
            if !tie_ids.iter().any(|t| t == tie_id) {
                tie_ids.push(tie_id.to_owned());
            }
        }
        Some(prev) if prev > item_ts => {}
        _ => {
            *cursor = Some(item_ts.to_owned());
            tie_ids.clear();
            tie_ids.push(tie_id.to_owned());
        }
    }
}

fn iso_date_prefix(raw: &str) -> String {
    if raw.len() >= 10 {
        raw[..10].to_owned()
    } else {
        "unknown".to_owned()
    }
}

fn short_id(raw: &str) -> String {
    raw.chars().take(12).collect()
}

/// Optional fallback snapshot for manual `force_include_recent = true` runs when no new delta arrived.
pub fn snapshot_recent_open_threads(
    host: &Host,
    settings: &ProactiveBotSettings,
) -> Vec<ProactiveBriefingItem> {
    let project_names: HashMap<String, String> = host
        .forge_state()
        .projects()
        .as_ref()
        .ok()
        .map(|p| {
            p.list(false)
                .into_iter()
                .map(|proj| (proj.id.as_str().to_owned(), proj.title.as_str().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let cards = host.store().cards();
    let mut items = Vec::new();
    for card in cards
        .into_iter()
        .filter(|c| c.archived_at.is_none())
        .take(12)
    {
        if card.kind == ThreadKind::Bot {
            continue;
        }
        let pid = card
            .project_id
            .as_ref()
            .map(|p| p.as_str())
            .unwrap_or("workspace");
        if settings.muted_projects.iter().any(|m| m == pid) || host.keeps_workspace_data(&card.id) {
            continue;
        }
        if let Some((item, _)) = classify_thread_card(&card, pid, &project_names) {
            items.push(item);
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::passive::{
        MAX_MESSAGES_PER_CHANNEL, MAX_SLACK_BACKLOG_PAGES, give_up_old_backlog,
        next_slack_drain_latest,
    };
    use super::*;

    #[test]
    fn slack_bounded_window_drain_converges_over_200_message_backlog_without_drops() {
        // Simulate 200 Slack messages (ts "1700000001.000000" .. "1700000200.000000") fetched
        // newest-first with page size 30 and MAX_SLACK_BACKLOG_PAGES = 5 (150 per sweep).
        let all_ts: Vec<String> = (1..=200)
            .map(|i| format!("{:010}.000000", 1_700_000_000 + i))
            .collect();
        let mut cursor: Option<String> = None;
        let mut drain_latest: Option<String> = None;
        let mut processed_all: Vec<String> = Vec::new();

        for _sweep in 0..20 {
            // Filter strictly (oldest < ts) and (latest > ts) matching Slack conversations.history.
            let mut window: Vec<String> = all_ts
                .iter()
                .filter(|ts| cursor.as_deref().is_none_or(|o| ts.as_str() > o))
                .filter(|ts| drain_latest.as_deref().is_none_or(|l| ts.as_str() < l))
                .cloned()
                .collect();
            if window.is_empty() {
                break;
            }
            // Newest-first pagination capped at MAX_SLACK_BACKLOG_PAGES * 30 = 150.
            window.reverse();
            let page_cap = MAX_SLACK_BACKLOG_PAGES * 30;
            let reached_boundary = window.len() <= page_cap;
            let collected: Vec<String> = window.into_iter().take(page_cap).collect();
            let oldest_seen = collected.last().cloned();
            if !reached_boundary {
                drain_latest =
                    next_slack_drain_latest(oldest_seen.as_deref(), drain_latest.as_deref());
                continue;
            }
            let mut asc = collected;
            asc.reverse();
            let hit_cap = asc.len() > MAX_MESSAGES_PER_CHANNEL;
            for ts in asc.into_iter().take(MAX_MESSAGES_PER_CHANNEL) {
                processed_all.push(ts.clone());
                cursor = Some(ts);
            }
            if !hit_cap {
                drain_latest = None;
            }
        }

        assert_eq!(processed_all, all_ts);
        assert_eq!(drain_latest, None);
    }

    #[test]
    fn passive_channel_classifier_detects_blockers_and_drops_noise() {
        let urgent =
            classify_passive_channel_text("We are blocked on PR #42 deploy — can you check?");
        assert_eq!(
            urgent.map(|(u, _, d)| (u, d)),
            Some((ProactiveUrgencyTier::Nudge, true))
        );
        let ko = classify_passive_channel_text("긴급 배포 확인 부탁드립니다");
        assert_eq!(
            ko.map(|(u, _, d)| (u, d)),
            Some((ProactiveUrgencyTier::Nudge, true))
        );
        let digest = classify_passive_channel_text(
            "Decision: we will merge the release branch tomorrow morning.",
        );
        assert_eq!(
            digest.map(|(u, _, d)| (u, d)),
            Some((ProactiveUrgencyTier::Digest, false))
        );
        assert!(classify_passive_channel_text("lol nice!").is_none());
    }

    #[test]
    fn iso_cursor_tracks_ties_without_dropping_same_timestamp_items() {
        let mut cursor = None;
        let mut ties = Vec::new();
        advance_iso_cursor(&mut cursor, &mut ties, "2026-12-12T08:00:00Z", "pr:10");
        advance_iso_cursor(&mut cursor, &mut ties, "2026-12-12T08:00:00Z", "pr:11");
        assert_eq!(cursor.as_deref(), Some("2026-12-12T08:00:00Z"));
        assert_eq!(ties, vec!["pr:10", "pr:11"]);
        advance_iso_cursor(&mut cursor, &mut ties, "2026-12-12T08:01:00Z", "pr:12");
        assert_eq!(cursor.as_deref(), Some("2026-12-12T08:01:00Z"));
        assert_eq!(ties, vec!["pr:12"]);
    }

    fn needs_card(kind: &str, summary: &str) -> ThreadCard {
        serde_json::from_value(serde_json::json!({
            "appliedSeq": 1,
            "botId": null,
            "cardSeq": 1,
            "children": { "running": 0, "total": 0 },
            "engine": {
                "providerInstanceId": "fake",
                "modelSelection": { "instanceId": "fake", "model": "example" },
                "runtimeMode": "auto",
                "cwd": "example"
            },
            "engineRef": null,
            "epoch": "example",
            "followUpMode": "steer",
            "id": "thr_1",
            "kind": "user",
            "needsYou": { "kind": kind, "summary": summary },
            "parent": null,
            "projectId": null,
            "status": "needs_you",
            "title": "Fix the build",
            "updatedAt": "2026-12-12T10:00:00Z",
            "latestAnswerExcerpt": "",
            "archivedAt": null
        }))
        .expect("card")
    }

    /// A question that asks nothing ("NEEDS INPUT: none" and its translations) never surfaces as
    /// Needs You; a real question, and any approval, still does.
    #[test]
    fn an_empty_needs_input_question_is_not_needs_you() {
        let names = HashMap::new();
        for nothing in ["NEEDS INPUT: none", "없음", "**NEEDS INPUT:** なし", "n/a"] {
            let found = classify_thread_card(&needs_card("question", nothing), "p", &names);
            assert!(
                !matches!(found, Some((_, StructuredThreadState::NeedsYou))),
                "{nothing}"
            );
        }
        for (kind, summary) in [
            ("question", "NEEDS INPUT: which branch should I deploy?"),
            ("approval", "none"),
            ("question", ""),
        ] {
            let found = classify_thread_card(&needs_card(kind, summary), "p", &names);
            assert!(
                matches!(found, Some((_, StructuredThreadState::NeedsYou))),
                "{kind} {summary:?}"
            );
        }
    }

    #[test]
    fn a_backlog_older_than_three_days_is_given_up() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let now = 1_800_000_000_000;
        let ts = |days: i64| format!("{}.000000", (now - days * DAY) / 1000);
        let left = |cursor: i64, bottom: Option<i64>, top: Option<i64>| {
            let mut wm = SourceWatermark {
                cursor: Some(ts(cursor)),
                state_fingerprint: bottom.map(ts),
                etag: top.map(ts),
                ..Default::default()
            };
            give_up_old_backlog(&mut wm, ProactiveSourceKind::Slack, now);
            (wm.cursor.unwrap(), wm.state_fingerprint, wm.etag)
        };
        // No backlog, or a young one: a long weekend is still told.
        assert_eq!(left(9, None, None), (ts(9), None, None));
        assert_eq!(left(3, Some(2), Some(0)), (ts(3), Some(ts(2)), Some(ts(0))));
        // An old one that Slack never cut short: the computer was off, and the next checks read it all.
        assert_eq!(left(5, Some(2), None), (ts(5), Some(ts(2)), None));
        // The gap is older than a day: on from what was handled, or from a day back.
        assert_eq!(left(5, Some(2), Some(0)), (ts(0), None, None));
        assert_eq!(left(5, Some(3), Some(2)), (ts(1), None, None));
        // Part of the gap is from the last day: only that part is left.
        assert_eq!(left(5, Some(0), Some(0)), (ts(1), Some(ts(0)), Some(ts(0))));
    }
}
