# Engine Dedup: MCP Elicitation, WorkspaceTrust, Safe Failures, `now_ms`, and Dead Wrappers

## Goal
Eliminate duplicated cross-engine infrastructure across `goat2-engine-api`, `goat2-engine-codex`,
`goat2-engine-claude`, `goat2-engine-sdk`, `goat2-engine-opencode`, and `goat2-host-engines` while
preserving fail-closed security invariants and clean provider extensibility:
1. Single `WorkspaceTrust` type in `goat2-engine-api` with redacted `Debug` (`"WorkspaceTrust"` only,
   zero path leakage), deleting all 3 local `workspace_trust.rs` copies.
2. Single MCP form-elicitation projection (`mcp_elicitation_form_questions`), default extraction
   (`mcp_elicitation_default_content`), and fail-closed scalar coercion
   (`mcp_elicitation_answers_to_content`) in `goat2-engine-api`, reused by Claude and Codex.
3. Shared `SafeFailureCategory`, `SafeFailure`, `safe_failure`, and `usage_limited_event` in
   `goat2-engine-sdk`, reused across Muse and OpenCode.
4. Reuse `goat2_engine_api::now_ms` in place of 3 local definitions/wrappers, and delete dead
   re-export wrappers `crates/goat2-engine-sdk/src/muse/usage.rs` and
   `crates/goat2-engine-codex/src/usage.rs` with all callers migrated to `goat2_usage::*`.

## Baseline & Audit Evidence
- Baseline commit on `origin/goat2`: `51d05d16507594844e6505b38eb311d204bf5b93` (2026-12-29).
- Observed before edits:
  - 3 verbatim `WorkspaceTrust` definitions: `crates/goat2-engine-codex/src/workspace_trust.rs`,
    `crates/goat2-engine-claude/src/workspace_trust.rs`, and
    `crates/goat2-engine-sdk/src/workspace_trust.rs` (only Claude implemented redacted `Debug`).
  - Duplicated MCP elicitation form-question projection and scalar coercion across
    `crates/goat2-engine-claude/src/engine/requests.rs:142-291` and
    `crates/goat2-engine-codex/src/approvals/elicitation.rs:306-434`.
  - Duplicated `safe_failure` (4 core failure categories) across
    `crates/goat2-engine-sdk/src/muse/failure.rs:260-288` and
    `crates/goat2-engine-opencode/src/common/failures.rs:264-295`, and duplicated `usage_limited`
    event emission across `crates/goat2-engine-sdk/src/translator.rs:64-85` and
    `crates/goat2-engine-opencode/src/sink.rs:320-340`.
  - 3 local `now_ms` helpers/wrappers: `crates/goat2-engine-codex/src/engine.rs:734`,
    `crates/goat2-engine-codex/src/auth_flows.rs:87`, and
    `crates/goat2-host-engines/src/providers/account_select.rs:23`.
  - 2 dead re-export wrappers: `crates/goat2-engine-sdk/src/muse/usage.rs` (3 internal callers) and
    `crates/goat2-engine-codex/src/usage.rs` (10 internal/test callers, 0 external crate callers).
  - Pre-existing host/test observations on `51d05d16507594844e6505b38eb311d204bf5b93` (unrelated to
    this branch):
    - `crates/goat2-engine-claude/src/probe/closed_network.rs:48-66` reads `~/.claude/settings.json`
      when `CLAUDE_CONFIG_DIR` is unset, causing 8 fake-CLI probe tests to fail on hosts with proxy
      settings unless `CLAUDE_CONFIG_DIR` is isolated (all 309/309 pass with `CLAUDE_CONFIG_DIR`
      isolated).
    - `crates/goat2-engine-sdk/src/muse/cli_path_tests.rs:49-75`
      (`muse_pin_auth_protocol_and_post_init_failures_are_terminal`) fails pre-existingly since
      `c2aeb377b0` (#7648) added parallel `skills::discover(&pinned, None)` in `muse/probe.rs:169`.

## Decisions
- Placed `WorkspaceTrust` in `crates/goat2-engine-api/src/lib/session_spec.rs` and MCP elicitation
  helpers in `crates/goat2-engine-api/src/lib/session.rs` (both already `pub use *` from
  `crates/goat2-engine-api/src/lib.rs`, avoiding any edit to `lib.rs` and keeping sibling dedup
  lanes conflict-free).
- Kept `pub use goat2_engine_api::WorkspaceTrust;` at the roots of `goat2-engine-codex`,
  `goat2-engine-claude`, and `goat2-engine-sdk` where external crates/integration tests import
  `goat2_engine_*::WorkspaceTrust`, while deleting all 3 duplicate definitions (0 duplicate types).
- Unified `mcp_elicitation_form_questions` using the stricter fail-closed rules from both drivers:
  non-object property entries are skipped, blank `fallback_message` falls back to `header`, empty
  `enum`/`oneOf` on a `boolean` field falls back to `Yes`/`No`, and invalid/non-finite scalar
  strings (`"maybe"`, `"1.5"` for integer, `"NaN"`/`"inf"` for number) stay verbatim instead of
  silently coercing. Codex `form_response` now also fails closed to `{"action":"cancel"}` when
  `form(raw)` rejects the schema.
- Placed `SafeFailureCategory`, `SafeFailure`, `safe_failure`, and
  `usage_limited_event(event, normalize_reset_at)` in `crates/goat2-engine-sdk/src/lib.rs` so
  OpenCode preserves `parse_explicit_reset_at` timezone safety and its `SchemaEnforcement` variant
  without modifying any `v1/*` or `v2/*` files.
- Migrated all callers of deleted `codex/src/usage.rs`, `sdk/src/muse/usage.rs`, and
  `account_select::now_ms` directly to `goat2_usage::*` and `goat2_engine_api::now_ms` (0 remaining
  consumers). Note: `crates/goat2-engine-codex/src/engine/actor_internal.rs` was pre-existing at
  1,011 lines on `origin/goat2` and kept at 1,011 lines (+2/-2 token migration).

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/engine-dedup-elicitation-trust-wrappers` | engine-dedup-elicitation-trust lane | Shared `WorkspaceTrust`, MCP elicitation helpers, SDK/OpenCode safe failure + `usage_limited_event`, `now_ms` + dead usage wrapper removal | pending commit (2026-12-29) |

## Verification Proofs
- Observed pre-review (working tree before initial commit):
  - `bash scripts/disk-preflight.sh` -> exit 0 (125 GB free, kache 2.4.0 ok).
  - `python3 scripts/check-layers.py --manifests` -> exit 0 (`80 crates, 0 without a layer, 0 layer violations`).
  - `pnpm check:ratchets` -> exit 0 (all ratchets pass; 5 lowerable).
  - `cargo fmt --all -- --check` -> exit 0.
  - `cargo clippy --locked --all-targets -p goat2-engine-api -p goat2-engine-codex -p goat2-engine-claude -p goat2-engine-sdk -p goat2-engine-opencode -p goat2-host-engines -- -D warnings` -> exit 0 (0 warnings).
  - `cargo test --locked -p goat2-engine-api` -> exit 0 (298 passed, incl. `workspace_trust_tests` and `mcp_elicitation_tests`).
  - `cargo test --locked -p goat2-engine-codex` -> exit 0 (all unit & integration tests passed).
  - `CLAUDE_CONFIG_DIR=/nonexistent cargo test --locked -p goat2-engine-claude` -> exit 0 (309 unit + all integration tests passed).
  - `cargo test --locked -p goat2-engine-opencode` -> exit 0 (654 passed, 2 live tests ignored).
  - `cargo test --locked -p goat2-engine-sdk` -> 310/311 passed (incl. new `shared_failure_tests`; 1 pre-existing failure in `muse::probe::cli_path_tests::muse_pin_auth_protocol_and_post_init_failures_are_terminal` from `c2aeb377b0`).
  - `cargo test --locked -p goat2-host-engines --lib providers::account_select` + `providers::cloud_accounts` -> exit 0 (7 + 18 passed).
  - `ls target/debug/deps/*.dSYM 2>/dev/null | wc -l` -> `0`.
  - `git diff -- crates/goat2-host-core/src | wc -l` -> `0`.
- Pending after commit & Opus 5.6 C3 review: `node scripts/check-discipline.ts origin/goat2 HEAD`,
  final exact-head re-verification, and Stage 1 GitHub Fast CI.
- NOT RUN: full workspace `cargo test --workspace`, live provider E2E tests (`live_opencode`,
  `live_opencode2_io`).

## Open Gaps
1. Complete independent C3 pre-PR review via Codex `anthropic/claude-opus-5-6` (`high`), resolve any
   P0/P1 findings, re-verify on exact head, push branch, and open Stage 1 PR against `goat2`
   (do not merge; coordinator merges via `ci:train`).
