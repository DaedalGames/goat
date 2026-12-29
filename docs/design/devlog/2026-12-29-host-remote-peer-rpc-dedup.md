# Host Remote Peer RPC Wrapper Deduplication

## Goal

Eliminate duplicated remote-machine peer RPC handshake, capability check, caller-brain-stamp, bounded WebSocket write/close, and timeout boilerplate across `crates/goat2-host-mcp-dispatch` and `crates/goat2-host-ws/src/ws/`, preserving 100% of C4 fence ordering and idempotency invariants while making new remote RPC endpoints plug in without copy-pasting fence bugs.

## Baseline & Audit Evidence

- Baseline commit: `51d05d16507594844e6505b38eb311d204bf5b93` (`origin/goat2`, 2026-12-29).
- Observed audit across the target files before changes:
  - `crates/goat2-host-mcp-dispatch/src/mcp/remote_dispatch/`: 7 modules (`remote_read.rs`, `remote_queue.rs`, `remote_diagnostics.rs`, `remote_task_cancel.rs`, `remote_control.rs`, `origin_report.rs`, `artifact_transfer_caller.rs`) repeated `verify_caller_active`, `remote_send_ceiling`, `open_and_handshake_peer_rpc`, `supports_*` + `remote_outdated`, `recheck_caller`, `caller_brain_stamp`, `client.stamp`, and 500ms `client.socket.close(None)` teardown.
  - `crates/goat2-host-ws/src/ws/`: `remote_app.rs`, `remote_artifacts.rs`, `remote_board.rs`, and `remote_thread.rs` each duplicated bounded `socket.send(...)`, JSON `pong` replies, and 500ms `socket.close(None)` teardown (`remote_artifacts.rs` also had an unbounded `socket.send(Message::Pong(data))`); `ws/peer/rpc.rs` repeated `not_allowed` response serialization, 3-capability admission predicates, and simple RPC audit logging.

## Decisions

1. **Extension trait for `PeerRpcClient::close_bounded` (`crates/goat2-host-mcp-dispatch/src/mcp/remote_dispatch.rs`)**: `PeerRpcClient` is defined in `goat2-host-peer` (outside write scope), so `PeerRpcClientExt::close_bounded` is defined in `remote_dispatch.rs` (500ms timeout) and imported across all 7 submodules.
2. **Composable C4 peer RPC helpers (`crates/goat2-host-mcp-dispatch/src/mcp/remote_dispatch.rs`)**:
   - `open_capable_peer_rpc`: opens and handshakes `/mesh/rpc`, checks peer capability predicate, and closes boundedly before returning `remote_outdated` unsent.
   - `stamp_peer_rpc` (`PeerRpcAuth::{Read, WriteUnmoded, WriteMode}`): runs post-handshake `recheck_caller` (for moded writes) and `caller_brain_stamp`, closing boundedly on refusal before calling `client.stamp`.
   - `dispatch_stamped_peer_rpc` (`PeerRpcMode`, `StampedPeerRpcOutcome::{NotSent, Sent}`): enforces exact C4 order (`verify_caller_active` before network I/O -> ceiling/optional Plan check -> `open_capable_peer_rpc` -> `prepare` for optional capability fence -> `stamp_peer_rpc` immediately before `send_peer_rpc_releasing`), explicitly separating pre-send refusals (`NotSent`) from post-send transport failures (`Sent(Err)` -> `unknown_outcome` / `outcome_unknown` idempotency hold).
   - `thread_send_remote`, `thread_wait_remote`, `stop_remote`, `origin_report`, and `artifact_transfer_caller` compose `open_capable_peer_rpc`, `stamp_peer_rpc`, and `close_bounded` to preserve attachment streaming, wait promotion, and `STOP_ANY` conditional recheck semantics verbatim.
3. **Shared bounded WS helpers (`crates/goat2-host-ws/src/ws/peer/rpc.rs`, re-exported via `ws/peer/mod.rs`)**:
   - Added generic `write_peer_frame_bounded` plus `write_peer_text_bounded`, `write_peer_pong_bounded`, and `close_peer_socket_bounded` in `crates/goat2-host-ws/src/ws/peer/rpc.rs`.
   - Added a 1-statement `pub(crate) use rpc::{...};` re-export in `crates/goat2-host-ws/src/ws/peer/mod.rs` (required by Rust visibility because `mod rpc;` is private inside `ws::peer`).
   - Migrated `remote_app.rs`, `remote_artifacts.rs`, `remote_board.rs`, `remote_thread.rs`, and `ws/peer/rpc.rs`'s writer task; deduplicated `peer_may_rpc`, `definite_denial_message`, `try_send_rpc_err`, and `audit_simple_rpc_response` in `ws/peer/rpc.rs`.

## Active Branches/SHAs

| Branch | Owner | Scope | Tip SHA (date) |
|---|---|---|---|
| `feat/host-remote-peer-rpc-wrapper-dedup` | remote-peer-rpc-dedup lane | `goat2-host-mcp-dispatch` (`remote_dispatch*`), `goat2-host-ws` (`ws/peer/rpc.rs`, `ws/peer/mod.rs`, `ws/remote_{app,artifacts,board,thread}.rs`) | pending commit (2026-12-29) |

## Verification Proofs

Observed before pre-PR review (working tree on top of `51d05d16507594844e6505b38eb311d204bf5b93`):
- `scripts/disk-preflight.sh` -> exit 0, kache 2.4.0 healthy.
- `cargo fmt --all -- --check` -> exit 0.
- `cargo clippy --locked --all-targets -p goat2-host-mcp-dispatch -p goat2-host-ws -- -D warnings` -> exit 0, 0 warnings.
- `python3 scripts/check-layers.py --manifests` -> exit 0 (`80 crates, 0 without a layer, 0 layer violations`).
- `pnpm check:ratchets` -> exit 0, all ratchets passing.
- `TMPDIR=/tmp RUST_TEST_THREADS=4 cargo test --locked -p goat2-host-mcp-dispatch -p goat2-host-ws --no-fail-fast`:
  - `goat2-host-ws`: 833/833 lib tests + 17/17 integration tests = 850 passed, 0 failed.
  - `goat2-host-mcp-dispatch`: 974/975 lib tests + 2/2 integration tests passed; 1 pre-existing unrelated failure `mcp::thread_groups::tests::force_stop_answers_when_the_engine_never_stops` (`start_paused` virtual clock timing in local `force_stop_local`). (Running with `TMPDIR=/tmp` avoids macOS `/var/folders` canonicalizing under `/private/var`, which `goat2-host-projects` flags as a sensitive workspace root.)
- Replacement check (`rg`):
  - `open_and_handshake_peer_rpc|socket\.close\(None\)` across the 7 `remote_dispatch` modules -> 0 matches.
  - `socket\.send\(|socket\.close\(` across `remote_{app,artifacts,board,thread}.rs` -> 0 matches.
- `.dSYM` count in `target/debug/deps/` -> 0.
- Forbidden scope check (`crates/goat2-host-core/src`, `mcp/environment.rs`, `goat2-host-ws/src/lib.rs`, `*_http.rs`) -> 0 files touched.
- Modified prod `.rs` line count max -> 936 lines (`remote_thread.rs`, all <= 1,000 lines).
- `NOT RUN:` `node scripts/check-discipline.ts origin/goat2 HEAD` (runs right after commit); Cross-Model Pre-PR C4 review (runs next).

## Open Gaps

1. Commit changes and run `node scripts/check-discipline.ts origin/goat2 HEAD`.
2. Run independent Cross-Model C4 Pre-PR Review (`anthropic/claude-opus-5-6`, `high`, `runtimeMode: "full-access"`), resolve any P0/P1 findings (max 2 rounds).
3. Push `feat/host-remote-peer-rpc-wrapper-dedup` and open PR against `goat2` (Stage 1 Batch/Train policy: do not merge).
