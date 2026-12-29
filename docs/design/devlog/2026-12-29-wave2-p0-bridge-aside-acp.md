# Wave 2 Batch 1 P0: ACP MCP Bridge Hangs & `aside-acp` Process-Group/EOF Deadlocks

## Goal
Eliminate hang, leak, and deadlock failure modes in `goat2-acp-mcp-bridge` (P0 #2) and `goat2-aside-acp` (P0 #3):
1. `goat2-acp-mcp-bridge`: deliver trailing SSE payloads at EOF, fail unanswered read-only requests on 0B/202/204/incomplete HTTP responses instead of hanging, and handle `>16 MiB` lines cleanly in `lazy-stdio` without wedging `inflight`, `server_pending`, or idle reclaim.
2. `goat2-aside-acp`: run CLI children in their own process group with `kill_on_drop(true)` and full process-group termination (zero PID-reuse race), bound stdout/stderr pipe read/write awaits, cancel active turns and close pending client requests on stdin EOF, and preserve bounded stderr diagnostics in `cli_stderr.rs`.

## Baseline & Audit Evidence
- Baseline: `origin/goat2` at `fc119ed77b1dd2e1319e658d8effe1eac89f81db` (2026-12-29).
- Observed findings (confirmed red-first before fixes):
  - `crates/goat2-acp-mcp-bridge/src/relay.rs:365-439`: `HttpRelay::read` discarded buffered SSE `bytes`/`data` on EOF when no trailing blank line (`\n\n`) arrived; `HttpRelay::send_raw_with` only failed unanswered requests when `changes == true`, returning `Ok(())` on 0B/202/204/notification-only responses for read-only requests (`tools/list`, `initialize`, repeatable tools) and hanging callers.
  - `crates/goat2-acp-mcp-bridge/src/lazy_stdio.rs:197,301` & `crates/goat2-acp-mcp-bridge/src/lazy_stdio/io.rs:32-72`: `Line::TooLong` (`>16 MiB`) was silently ignored in both client and child directions, leaving `Proxy::inflight` / `Proxy::server_pending` permanently populated and wedging idle reclaim.
  - `crates/goat2-aside-acp/src/cli.rs`: `build_aside_command` lacked `kill_on_drop(true)` and `process_group(0)`; `terminate_child` only signalled one PID (`libc::kill(pid, ...)`) rather than the process group (`-pgid`); `stderr_task.await` and `stdout_task.await` were unbounded if a descendant kept pipe FDs open; `finish_short_command` leaked groups on timeout/drop.
  - `crates/goat2-aside-acp/src/server.rs`: `run_server` did not cancel active turns or close `pending_client_requests` on stdin EOF, and `writer_task` had unbounded `write_all`/`flush` and join awaits.
  - `crates/goat2-aside-acp/src/cli_stderr.rs`: unmatched `Block::None` stderr lines and bare `• Error` / `Error:` multi-line headers (plus lowercase `error:`) were dropped, degrading non-zero CLI failures to generic exit-status errors and breaking `AsideError::classify`.

## Decisions
1. **O(1)-memory streaming top-level JSON scanner on `>16 MiB` lines (`crates/goat2-acp-mcp-bridge/src/lazy_stdio/io.rs`):** Activated only when a line exceeds `MAX_LINE_BYTES` (16 MiB). Tracks JSON string/escape/nesting depth to recover top-level `"id"` (regardless of key order, immune to nested decoy `"id"` fields) and `"method"` presence. Identifiable child responses fail only the matching inflight request (keeping healthy servers alive and idle-reclaimable); unidentifiable oversized child lines while requests/handshake are open call `fail_running` to prevent wedging.
2. **Reap-safe process-group teardown (`crates/goat2-aside-acp/src/cli.rs`):** Spawn with `kill_on_drop(true)` and Unix `process_group(0)`, guard with `goat2_engine_api::process::GroupGuard`, disarm synchronously upon `child.wait()` returning `Ok(_)` before any subsequent `.await`, and in `terminate_child` send `SIGTERM` to `-pgid`, wait via `waitid(P_PID, ..., WEXITED | WNOWAIT | WNOHANG)` while unreaped, then sweep `-pgid` with `SIGKILL` before reaping.
3. **Permanent EOF close for `pending_client_requests` (`crates/goat2-aside-acp/src/server.rs`):** Store `Mutex<Option<HashMap<...>>>` and `.take()` on stdin EOF so concurrent suspension tasks cannot register a fresh 300 s wait after EOF, then cancel all active turns and bound `writer_task` I/O and drain.
4. **Revision-gated bounded diagnostics (`crates/goat2-aside-acp/src/cli_stderr.rs`):** Front-trimmed 16 KiB `DiagnosticTail` with a monotonic revision counter avoids per-line heap copies while preserving plain stderr failure diagnostics and multi-line `Block::Error` continuations through secret redaction.

## Active Branches/SHAs
| Branch | Owner (lane/thread) | Scope | Tip or landed SHA (date) |
|---|---|---|---|
| `goat/b3f7e2a8` | Wave 2 Batch 1 P0 fix lane | `crates/goat2-acp-mcp-bridge/{src,tests}`, `crates/goat2-aside-acp/src/{cli.rs,server.rs,cli_stderr.rs}` + `tests/cli_lifecycle.rs` | Code: `33242df3a0` (2026-12-29, local; not pushed) |

## Verification Proofs
All observed fresh on `33242df3a0` (2026-12-29):
- RED->GREEN regression proofs: all 5 targeted regressions failed on `fc119ed77b1` (`sse_response_without_trailing_blank_line_or_newline_is_delivered_at_eof`, `empty_http_response_for_read_only_request_fails_instead_of_hanging`, `oversized_child_and_client_lines_do_not_wedge_inflight_or_idle_reclaim`, `cancel_and_server_eof_terminate_entire_process_group_including_grandchildren`, `plain_stderr_diagnostics_and_multiline_error_blocks_are_preserved`) and passed after the fixes.
- `cargo fmt --all -- --check` -> exit 0.
- `cargo clippy --locked --all-targets -p goat2-acp-mcp-bridge -p goat2-aside-acp -- -D warnings` -> exit 0 (0 warnings).
- `cargo test --locked -p goat2-acp-mcp-bridge -p goat2-aside-acp` -> exit 0 (249 passed: 88 in `goat2-acp-mcp-bridge`, 161 in `goat2-aside-acp`; 0 failed, 0 ignored).
- `node scripts/check-discipline.ts origin/goat2 HEAD` -> exit 0 (`discipline: 0 finding(s)`).
- `pnpm check:parity` -> exit 0 (`surface parity: 0 finding(s)`, `client parity pairs: 0 finding(s)`).
- `pnpm check:ratchets` -> exit 0 (all ratchets <= ceiling; all touched production Rust files <= 1000 lines; `crates/goat2-host-core/src` `+0L`).
- Independent C-Gate review (Round 1 -> fixed P1 #1, P2 #2/#3/#4, P3 #5 -> Round 2): `VERDICT: PASS` (0 P0/P1/P2).
- `NOT RUN:` Native Windows and macOS test execution (verified on Linux; Unix-only APIs are `#[cfg(unix)]`-gated).

## Open Gaps
- P3 non-blocking nit from C-Gate Round 2: `terminate_child` in `crates/goat2-aside-acp/src/cli.rs` can optionally add `.filter(|&p| p > 0)` when converting `child.id()` to `pgid` (harmless since Unix `spawn` never returns PID 0).
