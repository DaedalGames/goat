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
1. **Strict RFC 3339 decoupling (`usage_limit.rs`):** Delegate date/leap/timezone validation to `goat2_engine_api::parse_rfc3339_ms`, while retaining strict RFC 3339 guards (`len` 20..=40, `:SS` at byte 16, hour != `24`, `&bytes[..4] >= b"1970".as_slice()`) matching the previous validator across 100% of inputs (including 1970-01-01/1969-12-31 timezone-offset boundaries).
2. **Word-boundary `stated_http_status` & `has_stated_http_status` (`account_signal.rs`):** Export both functions directly from `account_signal.rs` (zero edits to `lib.rs`, explicitly required by task specification). Normalize case lazily via `Cow` (zero allocations when already lowercased). Check only the requested `status` in `has_stated_http_status` (400..600) so an earlier 401/403 cannot shadow a 429 check, and update `AccountSignal::read` so `refusals_in_text == false` checks `[429, 529]` directly instead of letting a text-only 401 shadow 429. Include `http_status`, `error_code`, `errorcode`, `statuscode`, `status_code` leads and `429` tails (`too many requests`, `too many tokens`, `resource_exhausted`, `rate limit`, `rate limits`, `rate limited`, `rate exceeded`) while keeping all Aside-only markers out of shared code.
3. **Shared `collect_prompt_error_texts` (`usage_limit.rs`):** Add `pub(crate) fn collect_prompt_error_texts(error: &PromptError) -> Vec<String>` bounding `error.message` to `MAX_SCAN_BYTES` and walking `error.data` with `MAX_JSON_NODES = 64` and `MAX_JSON_DEPTH = 8`; make `collect_json_strings` private and reuse `collect_prompt_error_texts` across `usage_limit.rs`, `engine/shared_account.rs`, and `agents/grok_auth.rs`.
4. **C4 Anti-Quarantine Hardening (`grok_auth.rs`, `usage_limit.rs`):** Expose `pub(crate) fn is_explicit_mcp_or_tool_prefix` from `usage_limit.rs` (wrapping `aside::is_explicit_mcp_or_tool_prefix` with zero edits to `usage_limit_aside.rs`). Add `grok_auth::is_quoted_tool_error` checking all lines of `error.message` and collected `error.data` strings (including wrapped prefixes `prompt failed:`/`request failed:`/`turn failed:`, `mcp:`/`tool:`/`tool <name>:`/`returned`/`failed to call mcp/tool`) plus bounded non-empty tool/MCP attribution JSON keys (`tool`, `toolName`, `tool_name`, `toolOutput`, `tool_output`, `mcpServer`, `mcp_server`, `mcpTool`, `mcp_tool`). Guard BOTH `grok_auth::is_prompt_auth_error` (before `-32000`/`401` and markers) AND `usage_limit::prompt_account_signal("grok", ...)` (before `AccountSignal::from_error`, preserving `-32003` rate limits) so quoted tool/MCP failures never emit an auth prompt or quarantine account signal.
5. **PR #7726 Invariant:** Zero edits to `usage_limit_aside.rs`, `agents/aside.rs`, `antigravity_recovery.rs`, `antigravity_flavor.rs`, `crates/goat2-engine-api/src/lib.rs`, or `engine/shared_account.rs`'s `reads_account_failures()` early-return gate.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/acp-dedup-auth-usage-limits` | ACP dedup lane | `account_signal.rs`, `usage_limit.rs`, `usage_limit_tests.rs`, `shared_account.rs`, `grok_auth.rs` | `44a329dfe0` (R1), updating to R2 (2026-12-29) |

## Verification Proofs
- Preflight (observed): `scripts/disk-preflight.sh` -> `ok, 288 GB free`, kache 2.4.0 daemon ok.
- Red-first C4 regression proof (observed before fix): `cargo test --locked -p goat2-engine-acp grok_auth::tests::quoted_mcp_or_tool_auth_errors_and_partial_401_numbers_never_quarantine_grok` -> FAILED (`MCP server github failed: HTTP 401 Unauthorized` falsely classified as Grok auth error).
- Round 1 Opus 5.6 C4 review on `44a329dfe0`: `CHANGES_REQUESTED` (0 P0, 2 P1, 2 P2, 4 P3) — all P1/P2 and P3-1/P3-2 fixed; P3-4 (`pub fn stated_http_status`) kept exported per task specification.
- Formatting (observed after R1 fixes): `cargo fmt --all -- --check` -> exit 0.
- Unit & integration tests (observed after R1 fixes):
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-api` -> 296 unit + all integration tests passed, 0 failed.
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-acp --lib -- --skip agents::grok_sign_in::tests::timeout_kills_grandchild_process_group` -> 968/969 passed; the 1 timing-sensitive test `code_login_rejects_huge_no_newline_stdout_boundedly` passed solo (`1/1`, 2.19s) -> 969/969 passed.
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-acp --test '*'` -> all integration test binaries passed, 0 failed.
- Lint (observed after R1 fixes): `cargo clippy --locked --all-targets -p goat2-engine-api -p goat2-engine-acp -- -D warnings` -> exit 0, 0 warnings.
- `.dSYM` check (observed after R1 fixes): `ls target/debug/deps/*.dSYM 2>/dev/null | wc -l` -> `0`.
- File size & write scope check (observed after R1 fixes): `account_signal.rs` (595L), `usage_limit.rs` (514L), `shared_account.rs` (141L), `grok_auth.rs` (677L); all <= 1,000L; `crates/goat2-host-core/src` = 0 lines touched; 0 new `ClientFrame`/`HostFrame` variants; 0 remaining consumers of replaced helpers.
- NOT RUN: `agents::grok_sign_in::tests::timeout_kills_grandchild_process_group` (pre-existing out-of-scope FIFO stall on macOS under this harness); full workspace `cargo test --workspace` (scoped to changed crates `goat2-engine-api` and `goat2-engine-acp`; Fast CI runs on PR head).

## Open Gaps
- Re-run `pnpm check:ratchets`, `python3 scripts/check-layers.py --manifests`, `node scripts/check-discipline.ts origin/goat2 HEAD`, complete Round 2 Opus 5.6 C4 security review (0 P0/P1), push branch, open PR against `goat2` (do NOT merge), and call `origin.report`.
