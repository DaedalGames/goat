# ACP Deduplication: Shared Guarded Child Spawn, Bounded Line Reader, and Sign-in Inspector Fix

## Goal
Extract shared bounded async line-reading primitives into `goat2-engine-api::process`, extract shared guarded child-process spawn and Grok slot resolution into `crates/goat2-engine-acp/src/probe_support/exec.rs`, delegate duplicate probe helpers in `probe_antigravity.rs` and `grok_probe_diag.rs`, shrink `probe_support.rs` below 900 lines (clearing the 1,000-line Rust file ratchet) and `grok_sign_in.rs` substantially, and close the missing `strip_inspector_args` security gap in `grok_sign_in.rs` (C4 security class).

## Baseline & Audit Evidence
- Baseline commit: `4667088624a150dd9dbab2fc67f70f62e4787a85` (`origin/goat2`, 2026-12-29).
- Observed line counts (`wc -l`, before -> after):
  - `crates/goat2-engine-api/src/process.rs`: 716L -> 897L
  - `crates/goat2-engine-acp/src/probe_support.rs`: 1,243L -> 667L (clears `rust-file-lines-over-1000` ratchet)
  - `crates/goat2-engine-acp/src/probe_support/exec.rs`: new -> 755L
  - `crates/goat2-engine-acp/src/probe_grok.rs`: 925L -> 876L
  - `crates/goat2-engine-acp/src/probe_antigravity.rs`: 974L -> 971L
  - `crates/goat2-engine-acp/src/agents/grok_sign_in.rs`: 989L -> 864L
  - `crates/goat2-engine-acp/src/agents/grok_probe_diag.rs`: 480L -> 471L
  - `crates/goat2-engine-acp/src/agents/antigravity_sign_in.rs`: 594L -> 534L
- Audit findings (inferred from reading code at `4667088624a150dd9dbab2fc67f70f62e4787a85`):
  1. **Duplicate bounded async line reader & drain:**
     - `crates/goat2-engine-acp/src/agents/antigravity_sign_in.rs:68-127,532-535` defined `CappedLine`, `read_capped_line`, and inline 4 KiB EOF drain. `crates/goat2-engine-acp/src/agents/antigravity_sign_in/tests.rs` calls `read_capped_line(&mut reader, ...)` expecting `CappedLine::{Line, TooLong, Eof}` and requires `TooLong` to return immediately on a no-newline flood without waiting for `\n`.
     - `crates/goat2-engine-acp/src/agents/grok_sign_in.rs:435-513` defined a second `read_capped_line` (`Option<String>`) + `truncate_utf8_bytes` + inline 4 KiB EOF drain in `drain_login_stream`.
  2. **Duplicate guarded child spawn & missing `strip_inspector_args` in `grok_sign_in.rs` (C4):**
     - `crates/goat2-engine-acp/src/probe_support.rs:305-445` (`spawn_and_collect`, `collect_command`) and `crates/goat2-engine-acp/src/probe_grok.rs:297-345` (`acp_initialize_only`) duplicated `resolve_launch`, `strip_inspector_args`, `NoConsoleWindow`, `env_clear().envs`, `remove_inspector_node_options`, `vault_fence::refuse_unasked`, `#[cfg(unix)] process_group(0)`, `ProcessTree::spawn`, and `GroupGuard`.
     - `crates/goat2-engine-acp/src/agents/grok_sign_in.rs:515-555` duplicated the spawn sequence EXCEPT it omitted `strip_inspector_args` (C4 security gap).
     - `crates/goat2-engine-acp/src/probe_grok.rs:666-678` and `crates/goat2-engine-acp/src/agents/grok_sign_in.rs:290-302` duplicated active `GrokAuthSlot` lookup from `GROK_SLOT_NAMESPACE_ENV`.
  3. **Duplicate probe helpers:**
     - `crates/goat2-engine-acp/src/probe_antigravity.rs:57-83` duplicated `AntigravityAuthMethod::label` and `AntigravityAuthConfig::issue` from `agents/antigravity_auth.rs`.
     - `crates/goat2-engine-acp/src/agents/grok_probe_diag.rs:109-126` (`parse_semver_tuple`) duplicated semver extraction already provided by `probe_support::parse_generic_cli_version`.

## Decisions
- **Bounded line reader contract (`crates/goat2-engine-api/src/process.rs`):** Export `CappedLine { Line(String), TooLong, Eof }`, `read_capped_line`, `discard_until_newline`, and `drain_to_eof`. On `CappedLine::TooLong`, `read_capped_line` always leaves the stream positioned within the oversized line (never consuming its terminating `\n`). `antigravity_sign_in` aborts immediately on `TooLong`, while `grok_sign_in::drain_login_stream` calls `discard_until_newline` on `TooLong` so excess bytes are discarded without allocation and subsequent lines resume cleanly without line-splitting.
- **`GuardedChild` drop order (`crates/goat2-engine-acp/src/probe_support/exec.rs`):** Declare fields in order `group: GroupGuard`, `tree: ProcessTree`, `child: tokio::process::Child` so cancellation/drop signals `-pgid` before `child` is dropped/reaped, preventing pgid reuse races.
- **Module wiring & re-exports:** `probe_support.rs` declares `#[path = "probe_support/exec.rs"] pub(crate) mod exec;` and re-exports all existing `pub` / `pub(crate)` probe execution symbols so out-of-scope callers remain untouched.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/acp-dedup-probe-exec-and-signin` | ACP dedup lane | `goat2-engine-api::process`, `probe_support` + `exec.rs`, `probe_grok`, `probe_antigravity`, `grok_sign_in`, `grok_probe_diag`, `antigravity_sign_in` | Pending commit (base `4667088624a150dd9dbab2fc67f70f62e4787a85`, 2026-12-29) |

## Verification Proofs
- **Red-first regression (`grok_sign_in` missing `strip_inspector_args`):**
  - Before fix: `CARGO_BUILD_JOBS=2 cargo test --locked -p goat2-engine-acp --lib agents::grok_sign_in::tests::grok_login_spawn_drops_inspector_argv_for_node -- --exact --nocapture` -> **FAILED** (0 passed, 1 failed in 3.08s: `Grok login timed out` because `--inspect-brk=127.0.0.1:0` was not stripped).
  - After fix: same command -> **PASSED** (1 passed, 0 failed in 0.12s).
- **Full crate test suites:**
  - `CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-api -p goat2-engine-acp` -> **PASSED** (0 failed across all unit and integration test binaries: `goat2-engine-acp` lib 969 passed + integration tests incl. `no_inspector` & `no_fork`; `goat2-engine-api` lib 307 passed + integration tests).
- **Static & hygiene gates:**
  - `CARGO_BUILD_JOBS=2 cargo clippy --locked --all-targets -p goat2-engine-api -p goat2-engine-acp -- -D warnings` -> **PASSED** (0 warnings).
  - `cargo fmt --all -- --check` -> **PASSED**.
  - `pnpm check:ratchets` -> **PASSED** (`rust-file-lines-over-1000`: 115 / 118 LOWERABLE).
  - `python3 scripts/check-layers.py --manifests` -> **PASSED** (80 crates, 0 without a layer, 0 layer violations).
  - `.dSYM` count: `0`.
  - Replacement check (`rg`): 0 remaining local copies of `read_capped_line`, `CappedLine`, `truncate_utf8_bytes`, or duplicate `GROK_SLOT_NAMESPACE_ENV` slot parsing in `crates/goat2-engine-acp/src/`.
- `NOT RUN:` Windows/macOS cross-OS builds (Linux cloud VM; covered by PR Fast CI / coordinator train), full `cargo test --workspace` (scoped to modified crates `goat2-engine-api` and `goat2-engine-acp`).

## Open Gaps
- Run `node scripts/check-discipline.ts origin/goat2 HEAD` on committed tip.
- Complete independent Codex `anthropic/claude-opus-5-6` (`high`) C4 review (0 P0/P1 remaining).
- Push branch or deliver verified `git bundle` via `origin.report`.
