# Project servers in the phone apps

## Goal

A person opens a project in the iOS or Android app and sees the local servers that run for it on that computer. They can read a
server's output, copy its address, restart, stop or remove it, stop all of them, and decide that one stays on past the idle limit.

## Baseline & Audit Evidence

Baseline: `df8e14e075c0165834eb1fb032c74899ac989be1` (branch `feat/project-servers-backend`, PR #7556), 2026-12-27. Observed by reading:

- `crates/goat2-host-ws/src/ws/phone_policy.rs:815-820` refused all five `project_server_*` commands to every phone, owner phones too.
  Changed on the host side in `b40a153ccf88`, which this branch contains.
- `crates/goat2-host-projects/src/project_servers/mod.rs:280-288`: the `open` action checks that the server is active and sets its
  last use. It starts no browser on the computer.
- `crates/goat2-client-core/src/rpc/remote_gates_tables.rs` `CLIENT_FRAME_LOCAL_ONLY` lists the frames without a `machine` field, not
  the frames a phone may not send. `contract_verify/tables.rs` `STRICTLY_LOCAL_UI_ONLY_METHODS` is the copy of the phone policy.
- Servers listen on `127.0.0.1` only, so a phone's browser cannot reach them, on the same network either.
- No feed carries the servers. A client asks with `project_server_list`.

## Decisions

- Owner phones may use the commands (coordinator, 2026-12-27). The host side is changed in PR #7556, not here. Scopes: list and logs
  `orchestration:read`, action and stop_all `orchestration:operate`, set_keep_running `orchestration:operate` and `settings:write`.
- The five frames stay in `CLIENT_FRAME_LOCAL_ONLY`, because they have no `machine` field. So a phone reaches only the servers of a
  computer it is connected to itself.
- The phone never opens the loopback address. It copies it. The `open` action is offered as what it does: it starts the idle time again.
- Every rule is in `goat2-client-core` and returns codes. The apps hold words and layout only.
- A phone always names a project. It cannot list or stop the servers of all projects at once.
- After a failed step the list is read again, because a restart or a stop of all can end halfway.
- A build without the Rust library shows no servers, so no rule is written twice.

## Wiring

| # | What a person does | Rust rule (`domains/project_servers`) | FFI (`domains_parity_ffi/project_servers.rs`) | Android and iOS |
|---|---|---|---|---|
| 1 | Connects a computer | `project_servers_available` | `project_servers_available_json` | `ThreadHostAccessStore`, the host catalog |
| 2 | Opens a project | `List` | `project_server_request_json` | view model `load` |
| 3 | Sees the servers | `project_servers` | `project_servers_json` | section |
| 4 | Sees status and why it ended | `status`, `tone`, `reason` | same | row, sheet |
| 5 | Sees what stays on | `keepRunning` | same | badge |
| 6 | Reads the output | `Logs`, `project_server_logs` | `project_server_logs_json` | sheet, refresh, copy |
| 7 | Copies the address | `url` (loopback only) | `project_servers_json` | sheet |
| 8 | Starts the idle time again | `Act open` | `project_server_request_json` | sheet |
| 9 | Restarts | `Act restart` | same | sheet |
| 10 | Stops | `Act stop` | same | sheet |
| 11 | Removes, after a question | `Act remove`, `confirm` | same | sheet, dialog |
| 12 | Stops all, after a question | `StopAll` | same | section, dialog |
| 13 | Keeps it on, after a question | `Keep`, `canKeep` | same | switch, caption, dialog |
| 14 | Gets a refusal or no answer | `project_server_failure` | `project_server_failure_kind` | message, list read again |
| 15 | Uses a phone without the scopes | `contract_verify`, access | access arguments | actions left out, reason shown |

The FFI is in `crates/goat2-client-ffi`, where every export of the client core lives. Android compiles `uniffiDirect` with the library and
`uniffiStub` without it. iOS decides with `canImport(GoatClientCore)`.

## Active Branches/SHAs

| Branch | Scope | Base |
|---|---|---|
| `feat/project-servers-mobile` | client core, FFI, Android, iOS | `b40a153ccf88` (`feat/project-servers-backend`, PR #7556) |
