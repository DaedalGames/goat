# E5: Bot, Scheduler & Control-Runtime Deduplication and 7-Monolith Split

## Goal

Eliminate duplicated passive-channel harvesting, timestamp/truncation helpers, and REPL HTTP CORS/bearer-auth boilerplate across `goat2-host-bot`, `goat2-host-scheduler`, and `goat2-host-control-runtime`, and split 7 `>1,000L` monoliths from `rust-file-lines-over-1000` so every modified or new production Rust file stays `<= 1,000` lines while preserving all C4 security and extensibility invariants.

## Baseline & Audit Evidence

- **Baseline (`origin/goat2`):** `4bc33b8cce27ead7bef0936cb943c97cc210584e` (2026-12-29).
- **Observed baseline line counts (`wc -l` on `4bc33b8cce27ead7bef0936cb943c97cc210584e`):**
  - `crates/goat2-host-bot/src/bot/proactive/harvester.rs`: 1,714L
  - `crates/goat2-host-bot/src/bot/guards.rs`: 1,456L
  - `crates/goat2-host-bot/src/bot/board_collab.rs`: 1,333L
  - `crates/goat2-host-scheduler/src/team_routines.rs`: 1,295L
  - `crates/goat2-host-control-runtime/src/control/repl.rs`: 1,167L
  - `crates/goat2-host-scheduler/src/runner/dispatch.rs`: 1,030L
  - `crates/goat2-host-bot/src/bot/auto_hub/transfer/replication.rs`: 1,027L
- **Observed duplicate helpers (`rg` on baseline):**
  - Local `rfc3339` in `harvester.rs:1437` and `cache_keepwarm.rs:150` duplicating `goat2_host_kit::util::rfc3339_from_ms`.
  - Local `truncate_chars` in `harvester.rs:1461` duplicating `goat2_host_kit::process_bg::truncate_chars`.
  - Duplicate RFC 3339 millisecond parsers in `harvester.rs:1443` and `watchdog/reports.rs:5`.
  - Duplicated Slack & Discord outer due-channel iteration, backoff, draft/signal emission, and watermark persistence in `harvester.rs:1041-1360`.
  - Duplicated CORS preflight / origin-header attachment in `control/repl.rs` vs `control/fleet_http/cors.rs`.
  - Repeated item/result/error builders across `harvester.rs`, `harvester/github.rs`, `team_routines/executor.rs`, `runner/dispatch.rs`, and `control/repl.rs`.

## Decisions

1. **Passive Harvester Platform Trait (`crates/goat2-host-bot/src/bot/proactive/harvester/passive.rs`):** Shared outer due-channel iteration, `PassiveChannel`, `emit_passive_message` (draft/signal emission), and `failure_backoff_ms` `(5_000i64 << failures.min(6)).min(300_000)` via `PassivePlatform`, while keeping `SlackPlatform` (bounded newest-first window draining via `next_slack_drain_latest`, `state_fingerprint`/`etag` gap tracking, `advance_iso_cursor` timestamp tie-breaking, `PageMiss::Later` hold-back, `REFUSED_WAIT_MS`) and `DiscordPlatform` (monotonic snowflake cursors via `compare_snowflakes`, `author_is_bot`, `MAX_MESSAGES_PER_CHANNEL`) strictly separate.
2. **Helper Unification Without Touching `goat2-host-kit/src/util.rs`:** Reused existing `goat2_host_kit::util::rfc3339_from_ms` (rounding `now_ms - FIRST_RUN_MS` down to whole seconds in `harvester/github.rs` per review P3 #1 to avoid sub-second boundary cutoff drift), `goat2_host_kit::process_bg::truncate_chars` (note: truncated briefing titles/summaries/drafts now end in `…` instead of `...`; cause keys and hashes use untruncated input), and `goat2_host_kit::util::token_eq`. Kept one `pub(crate) fn parse_rfc3339_ms` in `harvester.rs` and re-exported it as `rfc3339_ms` in `watchdog/reports.rs`.
3. **REPL CORS & Auth Deduplication (`crates/goat2-host-control-runtime/src/control/repl.rs` + `repl/response.rs` + `repl/tests.rs`):** Delegated preflight and `Access-Control-Allow-Origin`/`Vary: Origin` handling to `crate::control::fleet_http::{cors_preflight_response, attach_origin_cors}`, preserving `403 FORBIDDEN` on disallowed `Origin`, `Cache-Control: no-store`, `Pragma: no-cache`, `X-Content-Type-Options: nosniff`, constant-time `goat2_host_kit::util::token_eq`, `ReplCursorRunGuard` RAII `Drop` cleanup, `SecretVaultPolicy::Disabled`, and JSON object-key redaction via `redact_host_value`. Added `repl_route_cors_preflight_enforces_exact_origin_allowlist`.
4. **Cohesive Splits of All 7 Monoliths:**
   - `proactive/harvester.rs` (639L) + `harvester/{github.rs (485L), passive.rs (675L), github_signals.rs (356L)}`
   - `guards.rs` (549L) + `guards/{observer.rs (251L), timer.rs (406L), finish.rs (317L)}`
   - `board_collab.rs` (725L) + `board_collab/{ledger.rs (504L), wake.rs (125L)}`
   - `auto_hub/transfer/replication.rs` (613L) + `replication/{reserve.rs (274L), receipts.rs (193L)}` (separates standby reservation/probing and receipt verification/Clean certification from block streaming)
   - `team_routines.rs` (286L) + `team_routines/{loader.rs (323L), executor.rs (647L)}` (preserves nonce-framed step output sandboxing, `runtime_mode_rank` privilege ceiling, `admit_from_senders`, Pool brain fence, and `ActiveRunGuard` recursion protection)
   - `runner/dispatch.rs` (620L) + `runner/dispatch/ticker.rs` (310L) (separates ticker loop / Hub-gated claiming from single-firing dispatch; deduplicates terminal gate/team outcome recording and failed run builders)
   - `control/repl.rs` (353L) + `control/repl/{response.rs (308L), tests.rs (581L)}`

## Active Branches/SHAs

| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/bot-scheduler-control-dedup-and-splits` | E5 dedup & monolith splits | `goat2-host-bot`, `goat2-host-scheduler`, `goat2-host-control-runtime` | `329ed78f546853e81d59f7692906d170b9acd964` (review round 1, 2026-12-29); final tip updated with P3 #1/#5 polish + devlog |

## Verification Proofs

- **Observed on `329ed78f546853e81d59f7692906d170b9acd964`:**
  - `pnpm check:ratchets` -> PASS (`rust-file-lines-over-1000` dropped to `110 / 118`, clearing all 7 monoliths; 0 ratchet regressions).
  - `node scripts/check-discipline.ts origin/goat2 HEAD` -> PASS (`discipline: 0 finding(s)`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-control-runtime` -> PASS (`18 passed; 0 failed`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-scheduler` -> `209 passed; 1 failed` on initial parallel run (`part8_autonomy_tests::a_team_step_that_timed_out_stays_a_scheduled_run_until_it_finishes`), re-run directly -> PASS (`1 passed; 0 failed`, plus `team_routines` `5 passed; 0 failed`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-bot` -> `626 passed; 2 failed` (`bot::pool::tests::issue_6394_sleeps_not_auto_promoted_and_voters_demote_and_repromote` passed on retry `1 passed; 0 failed`; `bot::waits_ssrf::tests::dns_failure_is_network_not_blocked` failed because the build VM proxy DNS resolves `does-not-exist.invalid` to `198.18.128.33`, which `SsrfPolicy::Strict` blocks — unrelated to touched files).
  - Independent Cross-Model C4 Review (Codex `anthropic/claude-opus-5-6`, `high`, `full-access`): **APPROVED** (`0 P0, 0 P1, 0 P2, 5 P3`).
- **Observed after P3 #1 (`harvester/github.rs` whole-second rounding) and P3 #5 (`control/repl/tests.rs` `Vary: Origin` + `Pragma: no-cache` assertions):**
  - `cargo fmt --all -- --check` -> PASS.
  - `python3 scripts/check-layers.py --manifests` -> PASS (`80 crates, 0 without a layer, 0 layer violations`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo clippy --locked --all-targets -p goat2-host-bot -p goat2-host-scheduler -p goat2-host-control-runtime -- -D warnings` -> PASS (`0 warnings, 0 errors`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-control-runtime` -> PASS (`18 passed; 0 failed`).
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-bot --lib bot::proactive` -> PASS (`139 passed; 0 failed`).
  - Replacement check (`rg`) -> 0 remaining duplicate `rfc3339` / `truncate_chars` / `rfc3339_ms` / REPL CORS helpers; 0 `.dSYM` bundles; 0 lines changed in `crates/goat2-host-core/src` and `crates/goat2-host-kit/src`.
- **NOT RUN:**
  - `scripts/disk-preflight.sh` exited 1 at machine-readiness check (`kache` and `libssl-dev` not installed on this build VM; free disk space was `249 GB`, well above the 40 GB floor).
  - Full downstream `cargo check -p goat2-host` (outside the 3 scoped crates).
  - Re-running the full 628-test `goat2-host-bot` suite after the 2-line P3 #1 rounding tweak in `harvester/github.rs` (the full `bot::proactive` 139-test subset ran fresh and passed).

## Open Gaps

- **P3 (out of scope for E5):** `crates/goat2-host-bot/src/bot/proactive/unanswered.rs:45-49` and `crates/goat2-host-bot/src/bot/work_ledger/safety.rs:78-80` still parse RFC 3339 inline; a follow-up cleanup can move `parse_rfc3339_ms` to a neutral `host-bot` or `host-kit` utility module and unify all four callers once `goat2-host-kit/src/util.rs` is free.
- **P3 (environment):** `bot::waits_ssrf::tests::dns_failure_is_network_not_blocked` fails on VMs whose proxy DNS sinkholes `.invalid` domains to `198.18.0.0/15`; CI runners with normal NXDOMAIN DNS cover it.
