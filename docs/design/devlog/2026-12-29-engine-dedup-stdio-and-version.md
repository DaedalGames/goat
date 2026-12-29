# Engine Deduplication: Bounded Stdio Readers, `ProbeChildGuard`, and CLI Version Parsing

## Goal
Consolidate duplicated bounded stdout/JSONL readers, `ProbeChildGuard`, and 128-line verbatim `strip_ansi` + `parse_cli_version` copies across `goat2-engine-api`, `goat2-engine-codex`, `goat2-engine-claude`, and `goat2-engine-sdk`, while fixing two C3/C4 defects:
1. Permanent 16–80 MiB `Vec<u8>` buffer retention and silently dropped unterminated EOF lines in `crates/goat2-engine-sdk/src/jsonl.rs`.
2. Unconditional `libc::kill(-pgid, SIGKILL)` after child reap (PGID reuse hazard) in `crates/goat2-engine-claude/src/probe/child.rs`.

## Baseline & Audit Evidence
- Baseline commit: `52ab93e2ca` (`origin/goat2`, Train #2 including `#7780` `process::read_capped_line` and `#7782` `supports_adaptive_thinking` offline manifest capabilities).
- Observed now: `scripts/disk-preflight.sh` -> OK (86 GB free), `dev-machine-check` OK (kache 2.4.0).
- Code audit (`52ab93e2ca`):
  - `crates/goat2-engine-codex/src/transport.rs:130-197` and `crates/goat2-engine-claude/src/engine/io.rs:8-75`: verbatim 67-line duplicates of `MAX_RECORD_BYTES`, `READER_BUF_CAPACITY`, and `read_bounded_lines`.
  - `crates/goat2-engine-sdk/src/jsonl.rs:36-37,304-350`: 3rd copy of `MAX_RECORD_BYTES` and LF-delimited bounded reader; omitted `line.shrink_to(64 KiB)` (retaining up to 80 MiB heap capacity after large/oversized records) and returned immediately on EOF without delivering an unterminated trailing line or reporting an oversized EOF line.
  - `crates/goat2-engine-claude/src/probe/child.rs:8-30` and `crates/goat2-engine-sdk/src/pi/probe.rs:206-222`: duplicated bounded stdout-to-EOF drainers.
  - `crates/goat2-engine-claude/src/probe/child.rs:215-262`: `ProbeChildGuard` duplicated `goat2_engine_api::GroupGuard` with raw `libc::kill(-pgid, SIGKILL)` and fired unconditionally even after `guard.child.wait().await` reaped the leader (`crates/goat2-engine-claude/src/probe/control.rs:384`), creating a PGID reuse hazard.
  - `crates/goat2-engine-claude/src/probe/child.rs:266-311`: local `read_capped_line` duplicating `goat2_engine_api::process::read_capped_line` (merged in `#7780`).
  - `crates/goat2-engine-claude/src/probe/version.rs:5-136` and `crates/goat2-engine-sdk/src/pi/probe.rs:25-162`: verbatim 128-line copies of CSI-only `strip_ansi` + `parse_version` / `parse_cli_version`, duplicating `goat2_engine_api::terminal_text::strip_ansi` (which strips CSI, OSC, and 2-char escapes).

## Decisions
- **Engine-API placement**:
  - Added `MAX_RECORD_BYTES`, `READER_BUF_CAPACITY`, `read_bounded_lines`, `read_bounded_stdout_bytes`, and `read_bounded_stdout` in `crates/goat2-engine-api/src/output_cap.rs` (composing `crate::process::drain_to_eof` for excess stdout draining).
  - Added `MAX_VERSION_SCAN_BYTES` and `parse_cli_version` (using `strip_ansi` for CSI + OSC + 2-char escapes) in `crates/goat2-engine-api/src/terminal_text.rs`.
  - Kept `crates/goat2-engine-api/src/lib.rs`, `private_fs.rs`, `home.rs`, `process.rs`, `spawn_guard.rs`, `windows_shim.rs`, `tool_redaction.rs`, `tool_media.rs`, `lib/*`, and `crates/goat2-host-core/src` completely untouched (0 lines).
- **Minimal parent-module unused-import cleanup**:
  - Removing duplicate `BufReader`/`fill_buf`/`read` code from `crates/goat2-engine-claude/src/engine/io.rs` and `crates/goat2-engine-claude/src/probe/child.rs` made the parent modules' glob-fed `tokio::io` imports unused in `--lib` (`cargo clippy --all-targets -- -D warnings` failed on `engine.rs:62` and `probe.rs:22`). Gated `AsyncBufReadExt`/`BufReader` under `#[cfg(test)]` in `engine.rs:62` and `AsyncReadExt` under `#[cfg(test)]` (removing unused `AsyncBufReadExt`) in `probe.rs:22`. Verified 0 open PRs touch either file.
- **`ProbeChildGuard` PGID reuse fix**:
  - Backed `ProbeChildGuard` with `goat2_engine_api::GroupGuard`. `kill_or_disarm()` checks `self.child.id().is_some()`: if still unreaped, calls `self.group.kill_now()` + `self.tree.kill(&mut self.child)`; if already reaped (`id().is_none()`), calls `self.group.disarm()` + `self.tree.close()` so neither `cleanup()` nor `Drop` can ever signal a reused PGID.
- **`probe/child.rs::read_capped_line`**:
  - Composed `goat2_engine_api::process::read_capped_line` with cumulative `total_read` / `max_total` enforcement.
- **Preserved `#7782`**:
  - `crates/goat2-engine-claude/src/probe/version.rs` `manifest_models` (`supports_adaptive_thinking` offline inference) and tests left 100% intact.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `feat/engine-dedup-stdio-and-version` | current lane | engine-api, codex, claude, sdk dedup + C3/C4 fixes | committing pre-review SHA (base `52ab93e2ca`, 2026-12-29) |

## Verification Proofs
- **Red-first regression proofs (before fixes, observed now)**:
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-sdk unterminated_trailing_eof_record_is_delivered_before_close` -> FAILED RED (`expected trailing unterminated EOF record before close, got Closed("engine closed its output")`).
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-claude --lib probe_child_guard_does_not_signal_reused_pgid_after_child_reaped` -> FAILED RED (`reaped ProbeChildGuard signalled reused PGID ...: bystander exited with Ok(Ok(ExitStatus(unix_wait_status(9))))`).
- **Green proofs (after fixes, observed now)**:
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-api --lib -- output_cap terminal_text` -> 23 passed, 0 failed (includes `read_bounded_lines_shrinks_buffer_after_large_and_oversized_records`, split CRLF, invalid UTF-8, unterminated EOF, bounded stdout draining, and CSI+OSC `parse_cli_version`).
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-sdk --lib jsonl` -> 13 passed, 0 failed (includes `unterminated_trailing_eof_record_is_delivered_before_close` and `oversized_records_and_unterminated_oversized_eof_report_malformed_and_continue`).
  - `RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-claude --lib guard_tests` -> 2 passed, 0 failed (proves `cleanup()` and `Drop` disarm after reap without signalling reused PGID, and unreaped process group + grandchild are killed).
  - `cargo fmt --all -- --check` -> PASS.
  - `cargo clippy --locked --all-targets -p goat2-engine-api -p goat2-engine-codex -p goat2-engine-claude -p goat2-engine-sdk -- -D warnings` -> PASS (0 warnings).
  - `pnpm check:ratchets` -> PASS (`rust-file-lines-over-1000: 113 / 118`).
  - `python3 scripts/check-layers.py --manifests` -> PASS (0 violations).
  - `CLAUDE_CONFIG_DIR=/tmp/nonexistent-goat2-test-dir RUST_TEST_THREADS=4 cargo test --locked -p goat2-engine-api -p goat2-engine-codex -p goat2-engine-claude`:
    - `goat2-engine-api`: 312 unit + 24 integration tests passed, 0 failed.
    - `goat2-engine-claude`: 317 unit + all integration tests passed, 0 failed (`CLAUDE_CONFIG_DIR` isolated because host `~/.claude/settings.json` contains `_proxy`, triggering untouched `closed_network::settings_override` in 8 pre-existing tests).
    - `goat2-engine-codex`: all unit + integration tests passed, 0 failed.
  - `goat2-engine-sdk`: 310/311 unit tests + all 24 integration test binaries passed. The single unit failure `muse::probe::cli_path_tests::muse_pin_auth_protocol_and_post_init_failures_are_terminal` (`left: "bad-version\nresponse\nresponse\n"`, `right: "bad-version\nresponse\n"`) was proven pre-existing on unmodified `origin/goat2` (`52ab93e2ca`) with `BASELINE_EXIT=101` (untouched `#7648` `skills::discover` invoking the fixture script a second time after `handshake`).
  - Replacement check (`rg`), line count check (all modified files `<= 974L`), `crates/goat2-host-core/src` diff (0 lines), `.dSYM` count (`0`): PASS.
- `NOT RUN:` `node scripts/check-discipline.ts origin/goat2 HEAD` (running right after initial commit), cross-model C4 review (next step), Windows-only `#[cfg(windows)]` tests (covered by CI).

## Open Gaps
- Commit, run `node scripts/check-discipline.ts origin/goat2 HEAD`, and run cross-model C4 review (`anthropic/claude-opus-5-6` high, `full-access`).
- Address any review findings, re-verify on exact head, push branch, open Stage 1 PR (do not merge), and report.
