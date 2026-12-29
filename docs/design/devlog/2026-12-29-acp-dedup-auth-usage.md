# ACP Auth & Usage-Limit Deduplication and Grok Anti-Quarantine Hardening

## Goal
Unify prompt auth and usage-limit parsing primitives across `goat2-engine-api` and `goat2-engine-acp` while strictly preserving PR #7726 Aside classifier isolation (C4 security class) and hardening `grok_auth::is_prompt_auth_error` so quoted MCP/tool/plugin/connector 401 errors never quarantine the Grok account.

## Baseline & Audit Evidence
- Baseline commit: `4667088624` (`origin/goat2`), 2026-12-29.
- Preflight (observed): `scripts/disk-preflight.sh` passed (`ok, 288 GB free`, kache 2.4.0 daemon healthy).
- Code inventory (observed by reading scoped files at `4667088624`):
  - `crates/goat2-engine-api/src/lib/account_signal.rs:416-451` defines private `stated_status(lower: &str) -> Option<u16>` using word-boundary `word()`; `crates/goat2-engine-api/src/lib.rs:84-86` already re-exports `pub use account_signal::*;`.
  - `crates/goat2-engine-acp/src/usage_limit.rs:5` imports `crate::agents::antigravity_recovery::is_valid_rfc3339_timestamp`; lines `204-224` duplicate a hand-rolled `has_http_429_marker` table without word boundaries; lines `486-490` perform an inline `MAX_JSON_NODES = 64` `collect_json_strings` walk.
  - `crates/goat2-engine-acp/src/engine/shared_account.rs:41,55-58` repeats the same `MAX_DATA_NODES = 64` `collect_json_strings` walk; line `48` holds the PR #7726 early return `if read.is_sign_in() || read.usage_limit.is_some() || self.flavor.reads_account_failures() { return read; }`.
  - `crates/goat2-engine-acp/src/agents/grok_auth.rs:296-339` repeats the `budget = 64` `collect_json_strings` walk, hardcodes 10 `401` substrings without word boundaries (`"http 401"`, ..., `"401 unauthorized"`), and does NOT guard against quoted MCP/tool/plugin/connector prefixes (C4 quarantine hazard).
  - `crates/goat2-engine-acp/src/usage_limit_aside.rs:88` defines `pub(super) fn is_explicit_mcp_or_tool_prefix(msg_lower: &str) -> bool` (module `aside` inside `usage_limit.rs`).

## Decisions
1. **Strict RFC 3339 decoupling (`usage_limit.rs`):** Delegate date/leap/timezone validation to `goat2_engine_api::parse_rfc3339_ms`, while retaining strict RFC 3339 guards (`len` 20..=40, `:SS` at byte 16, hour != `24`, epoch `ms >= 0`) because `parse_rfc3339_ms` also accepts ISO-8601 `HH:MMZ`, `24:00:00`, and pre-1970 dates.
2. **Word-boundary `stated_http_status` & `has_stated_http_status` (`account_signal.rs`):** Export both functions directly from `account_signal.rs` (zero edits to `lib.rs`). Normalize case lazily via `Cow` (zero allocations when already lowercased). Check only the requested `status` in `has_stated_http_status` (400..600) so an earlier 401/403 in the same string cannot shadow a 429 check. Add `"statuscode "` / `"status_code "` leads and `(429, " rate limit")` / `(429, " rate limited")` tails while keeping `(429, " too many requests")` strict (avoiding false positives like `"line 429 too many arguments"`) and keeping all Aside-only markers out of shared code.
3. **Shared `collect_prompt_error_texts` (`usage_limit.rs`):** Add `pub(crate) fn collect_prompt_error_texts(error: &PromptError) -> Vec<String>` bounding `error.message` to `MAX_SCAN_BYTES` and walking `error.data` with `MAX_JSON_NODES = 64` and `MAX_JSON_DEPTH = 8`; make `collect_json_strings` private and reuse `collect_prompt_error_texts` across `usage_limit.rs`, `engine/shared_account.rs`, and `agents/grok_auth.rs`.
4. **C4 Anti-Quarantine Hardening (`grok_auth.rs`):** Expose `pub(crate) fn is_explicit_mcp_or_tool_prefix` from `usage_limit.rs` (wrapping `aside::is_explicit_mcp_or_tool_prefix` with zero edits to `usage_limit_aside.rs`). In `grok_auth::is_prompt_auth_error`, reject explicit MCP/tool/plugin/connector prefixes on `error.message` before checking `-32000`/`401` codes, skip any `error.data` segment matching that prefix, and replace the 10 hardcoded `401` markers with `goat2_engine_api::has_stated_http_status(&lower, 401)`.
5. **PR #7726 Invariant:** Zero edits to `usage_limit_aside.rs`, `agents/aside.rs`, `antigravity_recovery.rs`, `antigravity_flavor.rs`, or `engine/shared_account.rs`'s `reads_account_failures()` early-return gate.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/acp-dedup-auth-usage-limits` | ACP dedup lane | `account_signal.rs`, `usage_limit.rs`, `usage_limit_tests.rs`, `shared_account.rs`, `grok_auth.rs` | `4667088624` (baseline, 2026-12-29) |

## Verification Proofs
- Preflight (observed): `scripts/disk-preflight.sh` -> `ok, 288 GB free`, kache 2.4.0 daemon ok.
- Red-first C4 regression proof (observed before fix): `cargo test --locked -p goat2-engine-acp grok_auth::tests::quoted_mcp_or_tool_auth_errors_and_partial_401_numbers_never_quarantine_grok` -> FAILED (`MCP server github failed: HTTP 401 Unauthorized` falsely classified as Grok auth error).
- Formatting (observed): `cargo fmt --all -- --check` -> exit 0.
- Unit tests (observed):
  - `cargo test --locked -p goat2-engine-api` -> 296 passed, 0 failed (including `account_signal::stated_http_status_tests`).
  - `cargo test --locked -p goat2-engine-acp --lib -- --skip agents::grok_sign_in::tests::timeout_kills_grandchild_process_group` -> 963 passed; the 5 timing-sensitive antigravity probe/sign-in tests re-run with `--test-threads=1` -> 5 passed, 0 failed (968/968 passed, including all `usage_limit`, `grok_auth`, `shared_account`, `aside`, `grok`, and `antigravity_recovery` unit tests).
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-acp --test '*'` -> all integration test binaries passed, 0 failed.
- Lint (observed): `cargo clippy --locked --all-targets -p goat2-engine-api -p goat2-engine-acp -- -D warnings` -> exit 0, 0 warnings.
- `.dSYM` check (observed): `ls target/debug/deps/*.dSYM 2>/dev/null | wc -l` -> `0`.
- Ratchets & layers (observed): `pnpm check:ratchets` -> PASS; `python3 scripts/check-layers.py --manifests` -> `80 crates, 0 without a layer, 0 layer violations`.
- File size & write scope check (observed): `account_signal.rs` (563L), `usage_limit.rs` (509L), `shared_account.rs` (141L), `grok_auth.rs` (496L); all <= 1,000L; `crates/goat2-host-core/src` = 0 lines touched; 0 new `ClientFrame`/`HostFrame` variants; 0 remaining consumers of `stated_status`, `has_http_429_marker`, `MAX_DATA_NODES`, `usage_limit::collect_json_strings` (`pub(crate)`), or `usage_limit`'s `antigravity_recovery::is_valid_rfc3339_timestamp` import.
- NOT RUN: `agents::grok_sign_in::tests::timeout_kills_grandchild_process_group` (pre-existing out-of-scope FIFO stall on macOS under this harness); full workspace `cargo test --workspace` (scoped to changed crates `goat2-engine-api` and `goat2-engine-acp`; Fast CI runs on PR head).

## Open Gaps
- Run `node scripts/check-discipline.ts origin/goat2 HEAD`, complete independent Opus 5.6 C4 security review (0 P0/P1), push branch, open PR against `goat2` (do NOT merge), and call `origin.report`.
