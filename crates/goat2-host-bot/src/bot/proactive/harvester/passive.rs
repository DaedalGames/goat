//! Unified passive Slack & Discord context sweep: shares due-channel iteration, failure backoff,
//! draft/signal emission, and watermark persistence via [`PassivePlatform`], while keeping
//! Slack bounded window draining (`next_slack_drain_latest`, timestamp tie-breaking) and Discord
//! monotonic snowflake cursors (`compare_snowflakes`) strictly distinct.

use std::collections::BTreeMap;

use goat2_contracts::{
    ProactiveBotSettings, ProactiveBriefingItem, ProactiveDraft, ProactiveDraftPlatform,
    ProactiveDraftStatus, ProactiveSourceKind, ProactiveUrgencyTier, ProactiveWatchRule,
};
use goat2_host_channels::discord_passive::compare_snowflakes;
use goat2_host_channels::watch::PageMiss;
use goat2_host_core::core::Host;
use goat2_host_kit::process_bg::truncate_chars;
use goat2_host_ports::untrusted::neutralize_channel_text;

use super::{FIRST_RUN_MS, HarvestBatch, advance_iso_cursor, failure_backoff_ms, parse_rfc3339_ms};
use crate::bot::proactive::channels::{self, Platforms, can_draft, label};
use crate::bot::proactive::store::{ProactiveStore, SourceWatermark, sha256_hex};
use crate::bot::proactive::watches::{rules_for, signal};

pub(super) const MAX_MESSAGES_PER_CHANNEL: usize = 30;
pub(super) const MAX_SLACK_BACKLOG_PAGES: usize = 5;
/// How far behind a channel's reading may fall while a backlog is worked off.
const MAX_BEHIND_MS: i64 = 3 * 24 * 60 * 60 * 1000;
/// How long a channel is left alone after the platform refused it.
const REFUSED_WAIT_MS: i64 = 60 * 60 * 1000;

/// Platform-invariant identity and presentation metadata for a passive channel source.
#[derive(Clone, Copy)]
struct PassiveSpec {
    source: ProactiveSourceKind,
    draft_platform: ProactiveDraftPlatform,
    key_prefix: &'static str,
    display_name: &'static str,
    cause_prefix: &'static str,
}

const SLACK_SPEC: PassiveSpec = PassiveSpec {
    source: ProactiveSourceKind::Slack,
    draft_platform: ProactiveDraftPlatform::Slack,
    key_prefix: "slack",
    display_name: "Slack",
    cause_prefix: "slack_msg",
};

const DISCORD_SPEC: PassiveSpec = PassiveSpec {
    source: ProactiveSourceKind::Discord,
    draft_platform: ProactiveDraftPlatform::Discord,
    key_prefix: "discord",
    display_name: "Discord",
    cause_prefix: "discord_msg",
};

/// A Slack or Discord channel being read in the current sweep.
struct PassiveChannel {
    id: String,
    /// `<platform>:<id>`, as mutes name it.
    key: String,
    shown: String,
    connection: String,
    draftable: bool,
    /// What the person asked to look out for here.
    rules: Vec<ProactiveWatchRule>,
}

/// Platform-normalized message fields passed to the shared draft/item emitter.
struct PassiveMessage<'a> {
    raw_text: &'a str,
    author: &'a str,
    msg_id: &'a str,
    thread_ts: Option<&'a str>,
    updated_at_ms: i64,
}

/// Platform-specific channel sweep contract plugged into [`harvest_passive`].
///
/// Slack implements bounded newest-first window draining with timestamp tie-breaking; Discord
/// implements ascending monotonic snowflake cursors (`compare_snowflakes`).
trait PassivePlatform {
    const SPEC: PassiveSpec;

    fn is_held_back(&self, _connection: &str) -> bool {
        false
    }

    async fn sweep_channel(
        &mut self,
        host: &Host,
        platforms: &dyn Platforms,
        channel: &PassiveChannel,
        wm: SourceWatermark,
        now_ms: i64,
        batch: &mut HarvestBatch,
    ) -> SourceWatermark;
}

/// Runs the shared outer due-channel loop, connection resolution, hold-back skipping, and
/// watermark persistence for one passive channel platform.
async fn harvest_passive<P: PassivePlatform>(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    now_ms: i64,
    batch: &mut HarvestBatch,
    platform: &mut P,
) {
    let platforms = channels::platforms(host);
    let running = platforms.connections(host, P::SPEC.source);
    if running.is_empty() {
        return;
    }
    batch.sources_scanned.push(P::SPEC.key_prefix.into());

    for wm in due_channels(store, settings, P::SPEC.source, now_ms) {
        let id = wm.source_id.clone();
        let key = format!("{}:{id}", P::SPEC.key_prefix);
        let connection =
            channels::reader(host, P::SPEC.source, &settings.sources, &id, &running).await;
        let Some(connection) = connection.filter(|c| !platform.is_held_back(c)) else {
            // Its turn comes first the next time, because its row is not touched.
            batch.incomplete_sources.push(key);
            continue;
        };
        let channel = PassiveChannel {
            shown: label(&settings.sources, P::SPEC.source, &id),
            draftable: can_draft(host, P::SPEC.source, &connection),
            rules: rules_for(settings, &key, now_ms),
            id,
            key,
            connection,
        };
        let mark = platform
            .sweep_channel(host, platforms.as_ref(), &channel, wm, now_ms, batch)
            .await;
        batch.pending_watermarks.push(mark);
    }
}

/// Shared signal classification and draft/item emission for a neutralized passive message.
/// Returns `false` when the neutralized text is empty; `true` otherwise (even when no signal
/// matched, so callers counting non-empty messages advance consistently).
fn emit_passive_message(
    batch: &mut HarvestBatch,
    spec: PassiveSpec,
    channel: &PassiveChannel,
    msg: PassiveMessage<'_>,
    now_ms: i64,
) -> bool {
    let safe_text = neutralize_channel_text(msg.raw_text);
    if safe_text.trim().is_empty() {
        return false;
    }
    let Some(found) = signal(&safe_text, &channel.rules) else {
        return true;
    };
    let state_hash =
        sha256_hex(format!("{}:{}:{}", spec.key_prefix, channel.id, msg.msg_id).as_bytes());
    let cause_key = format!(
        "{}:{}:{}:{}",
        spec.cause_prefix,
        channel.id,
        msg.msg_id,
        &state_hash[..8]
    );
    let draft_id = (found.needs_draft && channel.draftable).then(|| {
        let id = format!("drf_{}", uuid::Uuid::new_v4().simple());
        batch.drafts.push(ProactiveDraft {
            id: id.clone(),
            briefing_id: String::new(),
            platform: spec.draft_platform,
            connection_id: channel.connection.clone(),
            channel_id: channel.id.clone(),
            channel_name: channel.shown.clone(),
            thread_ts: msg.thread_ts.map(ToOwned::to_owned),
            reply_to_message_id: Some(msg.msg_id.to_owned()),
            author_label: msg.author.to_owned(),
            source_excerpt: truncate_chars(&safe_text, 220),
            draft_text: suggest_private_draft(&safe_text),
            status: ProactiveDraftStatus::Pending,
            external_message_id: None,
            error_message: None,
            created_at_ms: now_ms,
            spent_at_ms: None,
        });
        id
    });
    batch.items.push(ProactiveBriefingItem {
        cause_key,
        source_kind: spec.source,
        urgency: found.urgency,
        title: format!(
            "{} {}: message from {}",
            spec.display_name, channel.shown, msg.author
        ),
        summary: truncate_chars(&safe_text, 200),
        source_label: format!("{} {}", spec.display_name, channel.shown),
        mute_source_id: channel.key.clone(),
        updated_at_ms: msg.updated_at_ms,
        thread_id: None,
        external_url: None,
        repo: None,
        project_id: None,
        draft_id,
        why_surfaced: found.why,
        watch: found.watch,
    });
    true
}

/// Where a channel without a reading position starts: one day back, as every other source does.
fn first_cursor(source: ProactiveSourceKind, now_ms: i64) -> String {
    const DISCORD_EPOCH_MS: i64 = 1_420_070_400_000;
    let from = now_ms - FIRST_RUN_MS;
    match source {
        ProactiveSourceKind::Discord => ((from - DISCORD_EPOCH_MS).max(0) << 22).to_string(),
        _ => format!("{}.000000", from / 1000),
    }
}

/// A backlog that still is not worked off after [MAX_BEHIND_MS], in checks the platform cut short, is more
/// than it lets through. One that is only deep, after days offline, is read to its end.
/// Reading goes on a day back, so that briefings tell news. What was handled already is not read again.
pub(super) fn give_up_old_backlog(
    wm: &mut SourceWatermark,
    source: ProactiveSourceKind,
    now_ms: i64,
) {
    let (Some(bottom), Some(_)) = (&wm.state_fingerprint, &wm.etag) else {
        return;
    };
    let limit = format!("{}.000000", (now_ms - MAX_BEHIND_MS) / 1000);
    if wm.cursor.as_ref().is_none_or(|cursor| *cursor >= limit) {
        return;
    }
    let from = first_cursor(source, now_ms);
    wm.cursor_tie_ids.clear();
    if *bottom > from {
        wm.cursor = Some(from);
    } else {
        // The gap is all older than that.
        wm.cursor = wm.etag.take().max(Some(from));
        wm.state_fingerprint = None;
    }
}

/// The reading positions of the channels to read now, the one whose last turn is longest ago first. A
/// platform that allows few reads a minute may not get to all of them in one check, and neither a busy
/// channel nor one that fails may keep the others waiting.
fn due_channels(
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    source: ProactiveSourceKind,
    now_ms: i64,
) -> Vec<SourceWatermark> {
    let kind = match source {
        ProactiveSourceKind::Discord => "discord_channel",
        _ => "slack_channel",
    };
    let mut due: Vec<SourceWatermark> = settings
        .sources
        .channel_ids(source)
        .iter()
        .filter(|id| settings.reads_channel(source, id))
        .map(|id| {
            let mut wm = store
                .get_watermark(kind, id)
                .ok()
                .flatten()
                .unwrap_or_else(|| SourceWatermark {
                    source_kind: kind.into(),
                    source_id: id.clone(),
                    ..Default::default()
                });
            if wm.cursor.is_none() {
                wm.cursor = Some(first_cursor(source, now_ms));
                wm.state_fingerprint = None;
                wm.etag = None;
            }
            give_up_old_backlog(&mut wm, source, now_ms);
            wm
        })
        .filter(|wm| wm.backoff_until_ms.is_none_or(|until| now_ms >= until))
        .collect();
    due.sort_by_key(|wm| wm.updated_at_ms);
    due
}

// ---------------------------------------------------------------------------
// Source 3A: Slack Passive Context Sweep (bounded newest-first window drain)
// ---------------------------------------------------------------------------

/// Turns one Slack message into an item when it matters. False for one that says nothing: a bot's,
/// or empty.
fn take_slack_message(
    batch: &mut HarvestBatch,
    channel: &PassiveChannel,
    ts: &str,
    msg: &serde_json::Value,
    now_ms: i64,
) -> bool {
    // Skip bots/apps.
    if msg.get("botId").is_some() || msg.get("isBot").and_then(|v| v.as_bool()).unwrap_or(false) {
        return false;
    }
    let raw_text = msg.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let author = msg
        .get("user")
        .or_else(|| msg.get("author"))
        .and_then(|v| v.as_str())
        .unwrap_or("teammate");
    let thread_ts = msg.get("threadTs").and_then(|v| v.as_str()).unwrap_or(ts);
    emit_passive_message(
        batch,
        SLACK_SPEC,
        channel,
        PassiveMessage {
            raw_text,
            author,
            msg_id: ts,
            thread_ts: Some(thread_ts),
            updated_at_ms: now_ms,
        },
        now_ms,
    )
}

/// How a walk over a Slack channel's new messages ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// Down to the reading position.
    Whole,
    /// [MAX_SLACK_BACKLOG_PAGES] read, and there are more.
    TooDeep,
    /// Slack let no more pages through.
    Missed(PageMiss),
}

#[derive(Default)]
struct SlackPlatform {
    /// Connections that let nothing more through for now.
    held_back: Vec<String>,
}

impl PassivePlatform for SlackPlatform {
    const SPEC: PassiveSpec = SLACK_SPEC;

    fn is_held_back(&self, connection: &str) -> bool {
        self.held_back.iter().any(|c| c == connection)
    }

    async fn sweep_channel(
        &mut self,
        host: &Host,
        platforms: &dyn Platforms,
        channel: &PassiveChannel,
        wm: SourceWatermark,
        now_ms: i64,
        batch: &mut HarvestBatch,
    ) -> SourceWatermark {
        let mut by_ts: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        let mut next_page: Option<String> = None;
        let mut walk = Walk::TooDeep;
        for _ in 0..MAX_SLACK_BACKLOG_PAGES {
            let mut params = serde_json::json!({ "channelId": channel.id, "limit": 30 });
            for (name, value) in [
                ("oldest", &wm.cursor),
                ("latest", &wm.state_fingerprint),
                ("cursor", &next_page),
            ] {
                if let Some(value) = value {
                    params[name] = serde_json::Value::from(value.as_str());
                }
            }
            let page = platforms
                .slack_page(host, &channel.connection, params)
                .await;
            let page = match page {
                Ok(page) => page,
                Err(miss) => {
                    walk = Walk::Missed(miss);
                    break;
                }
            };
            for msg in page["messages"].as_array().into_iter().flatten() {
                if let Some(ts) = msg["ts"].as_str() {
                    by_ts.insert(ts.to_owned(), msg.clone());
                }
            }
            next_page = page["nextCursor"].as_str().map(ToOwned::to_owned);
            if page["hasMore"] != true || next_page.is_none() {
                walk = Walk::Whole;
                break;
            }
        }
        if walk != Walk::Whole {
            batch.incomplete_sources.push(channel.key.clone());
        }
        if walk == Walk::Missed(PageMiss::Later) {
            self.held_back.push(channel.connection.clone());
        }

        let mark = SourceWatermark {
            consecutive_failures: 0,
            backoff_until_ms: None,
            updated_at_ms: now_ms,
            ..wm.clone()
        };
        let drain_latest = || {
            next_slack_drain_latest(
                by_ts.keys().next().map(String::as_str),
                wm.state_fingerprint.as_deref(),
            )
        };
        match walk {
            Walk::Missed(miss) if by_ts.is_empty() => {
                let failures = wm.consecutive_failures.saturating_add(1);
                let (wait_ms, turn_ms) = match miss {
                    PageMiss::Refused => (REFUSED_WAIT_MS, now_ms),
                    // Its turn comes before that of the channels read in this check, and after that
                    // of those that were not asked.
                    PageMiss::Failed | PageMiss::Later => {
                        (failure_backoff_ms(failures), now_ms - 1)
                    }
                };
                SourceWatermark {
                    consecutive_failures: failures,
                    backoff_until_ms: Some(now_ms + wait_ms),
                    updated_at_ms: turn_ms,
                    ..wm
                }
            }
            // These messages are read again, oldest first, once the bottom is reached.
            Walk::TooDeep if wm.etag.is_none() => SourceWatermark {
                state_fingerprint: drain_latest(),
                ..mark
            },
            // Slack may let only one short page through a minute, so what was read counts right away
            // and is not asked for again.
            Walk::Missed(_) | Walk::TooDeep => {
                for (ts, msg) in &by_ts {
                    take_slack_message(batch, channel, ts, msg, now_ms);
                }
                SourceWatermark {
                    etag: wm.etag.clone().max(by_ts.keys().next_back().cloned()),
                    state_fingerprint: drain_latest(),
                    ..mark
                }
            }
            Walk::Whole => {
                let mut processed = 0usize;
                let mut capped = false;
                let mut last_ts = wm.cursor.clone();
                let mut tie_ids = wm.cursor_tie_ids.clone();
                for (ts, msg) in &by_ts {
                    if wm.cursor.as_ref() == Some(ts) && wm.cursor_tie_ids.contains(ts) {
                        continue;
                    }
                    if processed >= MAX_MESSAGES_PER_CHANNEL {
                        capped = true;
                        batch.incomplete_sources.push(channel.key.clone());
                        break;
                    }
                    if take_slack_message(batch, channel, ts, msg, now_ms) {
                        processed += 1;
                    }
                    advance_iso_cursor(&mut last_ts, &mut tie_ids, ts, ts);
                }
                if capped {
                    // The rest of this window is read in the next check.
                    SourceWatermark {
                        cursor: last_ts,
                        cursor_tie_ids: tie_ids,
                        ..mark
                    }
                } else {
                    if let Some(top) = &wm.etag {
                        advance_iso_cursor(&mut last_ts, &mut tie_ids, top, top);
                    }
                    SourceWatermark {
                        cursor: last_ts,
                        cursor_tie_ids: tie_ids,
                        state_fingerprint: None,
                        etag: None,
                        ..mark
                    }
                }
            }
        }
    }
}

/// Reads the listed Slack channels. A reading position has three parts:
/// - `cursor`: everything up to here was handled.
/// - `state_fingerprint`: while a backlog is worked off, the next walk starts below this message. Slack
///   answers newest first, so each walk narrows the gap down to `cursor` without skipping any.
/// - `etag`: everything from `state_fingerprint` up to this message was handled already, in walks Slack
///   cut short. Once the gap is closed, reading goes on from here.
pub(super) async fn harvest_slack_passive(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    now_ms: i64,
    batch: &mut HarvestBatch,
) {
    let mut slack = SlackPlatform::default();
    harvest_passive(host, store, settings, now_ms, batch, &mut slack).await;
}

// ---------------------------------------------------------------------------
// Source 3B: Discord Passive Context Sweep (REST v10, ascending snowflake)
// ---------------------------------------------------------------------------

struct DiscordPlatform;

impl PassivePlatform for DiscordPlatform {
    const SPEC: PassiveSpec = DISCORD_SPEC;

    async fn sweep_channel(
        &mut self,
        host: &Host,
        platforms: &dyn Platforms,
        channel: &PassiveChannel,
        wm: SourceWatermark,
        now_ms: i64,
        batch: &mut HarvestBatch,
    ) -> SourceWatermark {
        let Some(messages) = platforms
            .discord_messages(
                host,
                &channel.connection,
                &channel.id,
                wm.cursor.as_deref(),
                MAX_MESSAGES_PER_CHANNEL as u8,
            )
            .await
        else {
            batch.incomplete_sources.push(channel.key.clone());
            let failures = wm.consecutive_failures.saturating_add(1);
            let backoff_ms = failure_backoff_ms(failures);
            return SourceWatermark {
                consecutive_failures: failures,
                backoff_until_ms: Some(now_ms + backoff_ms),
                updated_at_ms: now_ms,
                ..wm
            };
        };

        let mut last_snowflake = wm.cursor.clone();
        for msg in messages.iter().take(MAX_MESSAGES_PER_CHANNEL) {
            if msg.author_is_bot {
                if last_snowflake
                    .as_deref()
                    .is_none_or(|prev| compare_snowflakes(&msg.id, prev).is_gt())
                {
                    last_snowflake = Some(msg.id.clone());
                }
                continue;
            }
            emit_passive_message(
                batch,
                DISCORD_SPEC,
                channel,
                PassiveMessage {
                    raw_text: &msg.content,
                    author: &msg.author_username,
                    msg_id: &msg.id,
                    thread_ts: None,
                    updated_at_ms: parse_rfc3339_ms(&msg.timestamp).unwrap_or(now_ms),
                },
                now_ms,
            );
            last_snowflake = Some(msg.id.clone());
        }

        if messages.len() >= MAX_MESSAGES_PER_CHANNEL {
            batch.incomplete_sources.push(channel.key.clone());
        }

        SourceWatermark {
            source_kind: "discord_channel".into(),
            source_id: channel.id.clone(),
            epoch: None,
            cursor: last_snowflake,
            cursor_tie_ids: Vec::new(),
            etag: None,
            state_fingerprint: None,
            open_pr_fps_json: None,
            consecutive_failures: 0,
            backoff_until_ms: None,
            updated_at_ms: now_ms,
        }
    }
}

pub(super) async fn harvest_discord_passive(
    host: &Host,
    store: &ProactiveStore,
    settings: &ProactiveBotSettings,
    now_ms: i64,
    batch: &mut HarvestBatch,
) {
    let mut discord = DiscordPlatform;
    harvest_passive(host, store, settings, now_ms, batch, &mut discord).await;
}

/// Deterministic zero-token passive channel signal classifier (EN + KO).
/// Returns `Some((urgency, reason, needs_draft_reply))` or `None` for low-signal chatter.
pub fn classify_passive_channel_text(
    text: &str,
) -> Option<(ProactiveUrgencyTier, &'static str, bool)> {
    let lower = text.to_lowercase();
    let urgent_keywords = [
        "blocked",
        "blocker",
        "urgent",
        "broken",
        "outage",
        "incident",
        "hotfix",
        "can you review",
        "please review",
        "need your",
        "블로커",
        "긴급",
        "장애",
        "확인 부탁",
        "리뷰 부탁",
    ];
    if urgent_keywords.iter().any(|kw| lower.contains(kw)) {
        return Some((
            ProactiveUrgencyTier::Nudge,
            "High-signal blocker or action request in opted-in channel",
            true,
        ));
    }
    let has_question = text.contains('?');
    let action_keywords = [
        "review", "deploy", "release", "merge", "pr #", "decision", "approved", "배포", "머지",
        "결정", "리뷰", "질문",
    ];
    if has_question && action_keywords.iter().any(|kw| lower.contains(kw)) {
        return Some((
            ProactiveUrgencyTier::Nudge,
            "Question needing attention in opted-in channel",
            true,
        ));
    }
    if action_keywords.iter().any(|kw| lower.contains(kw)) && text.chars().count() >= 18 {
        return Some((
            ProactiveUrgencyTier::Digest,
            "Team decision or project highlight in opted-in channel",
            false,
        ));
    }
    None
}

fn suggest_private_draft(source_excerpt: &str) -> String {
    let snippet = truncate_chars(source_excerpt.trim(), 72);
    format!("Thanks for flagging this (\"{snippet}\") - checking now and will follow up shortly.")
}

pub(super) fn next_slack_drain_latest(
    oldest_seen_in_window: Option<&str>,
    current_drain_latest: Option<&str>,
) -> Option<String> {
    match (oldest_seen_in_window, current_drain_latest) {
        (Some(seen), Some(cur)) if seen < cur => Some(seen.to_owned()),
        (Some(seen), None) => Some(seen.to_owned()),
        (_, cur) => cur.map(ToOwned::to_owned),
    }
}
