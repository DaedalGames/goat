# Aside CLI on Windows: finding it, and true sign-in states

## Goal
GOAT finds and starts the Aside CLI on Windows, says "signed out" only when that is known, and never opens a closed Aside
by itself.

## Baseline & Audit Evidence
Baseline `eddded590c5`. Observed on Windows 11 on 2026-12-31 with Aside 2.0.2653.51 and its CLI 2.26.1229.110. "CLI source"
is the readable program text inside the signed CLI.

- The official installer (`https://releases.aside.com/install.ps1`) puts a native `aside.exe` in
  `%LOCALAPPDATA%\Aside\CLI\current` and adds it to the user PATH. GOAT did not know that folder.
- The check and the bridge looked for the CLI in different ways.
- `aside usage` prints "Sign in first: run 'aside login' (or start Aside Browser)." when it cannot use the local service of
  Aside and nobody ran `aside login`. The text of a real sign-out is "Account u0 is signed out. Sign in to it in Aside
  Browser." (CLI source). GOAT took the first for a sign-out and did not know the second.
- Without `--account`, `usage` prefers the account of `aside login`. A local turn uses the account of the app (CLI source).
- A start failure, a timeout, an old CLI and an unknown answer were all shown as signed out. The shared mapping turned an
  unknown sign-in with a warning into `logged_out`, a closed Aside included.
- Reported on 2026-12-31 from a second Windows machine: CLI 1.26.906.1630 beside a current app. `aside usage --json` ends with
  "error: unknown option '--json'".

### Commands GOAT runs by itself
From the CLI source, the same on macOS and Windows. Linux has no Aside app, so nothing can open there.

| Command | When | Opens a closed Aside | Now |
| --- | --- | --- | --- |
| `--version` | check, settings page | no | once per CLI file and process |
| `usage --json` | check | no | after the version, for a local turn only while Aside runs |
| `account list --json` | settings page, check | yes | only while Aside runs |
| `host list --json`, `host profiles --json` | settings page | yes | only while Aside runs |
| `skills list --json` | every new or resumed session, so every check | yes | only while Aside runs, else after the first turn |
| `session stop` | start of the bridge, for runs a crash left behind | yes | only while Aside runs, else the journal keeps them |

`exec`, `session resume`, `steer`, `queue` and `delete` follow an action of a person and are unchanged.

## Decisions
- `goat2_engine_api::aside_cli` finds and starts the CLI for the check and the bridge, from the given environment only. On
  Windows: a native program on PATH, an npm shim on PATH, the official folder. No script goes through `cmd.exe`.
- "Is Aside running" is `GET http://127.0.0.1:21420/health`, which the CLI asks too. No proxy, no redirect, 3 s (Windows needs 2 s
  to report a closed port). Only a JSON answer with `ready: true` counts, and it proves nothing about the sign-in.
- The oldest CLI is 2.26.1224.1901, the first with `aside usage --json` in Aside's changelog. That build cannot be downloaded any
  more. 2.26.1220.1820 lacks the command, 2.26.1228.557 has it. An older CLI gets no other question, because it reads an
  unknown word as a task.
- The update message points to Settings > Developers in Aside. The changelog of 2.26.1206.513 says that the Windows CLI
  "updates to the latest version again", so `aside update` may fail in older ones.
- When the used account is signed out and another one is signed in, the message says so. GOAT never switches accounts.
- The status shows the version of the CLI instead of the bridge's own 0.1.0.

### Changes on macOS and Linux
- macOS follows the same states and the same rule for commands that open Aside. Someone who used `aside login` and closed Aside
  now reads "closed" where the check said ready, because a local turn does not use that sign-in.
- With Aside closed, the settings page also stops asking for hosts, even if `aside login` could answer.
- The check now looks in `~/.local/bin` first, as the bridge did.
- Linux: a failed check without a clear answer is unknown, no longer signed out.

## Verification
Throwaway host from this branch on Windows, own data folder and port, and a fake CLI that records every command.

| Case | Shown | Commands sent |
| --- | --- | --- |
| Baseline, Aside closed | signed out | `usage`, `skills list` (opens Aside) |
| Aside closed, check and settings page | closed, sign-in unknown | `--version` |
| Host with the old PATH, baseline | signed out | none |
| Host with the old PATH | CLI found, closed | `--version` |
| App there, CLI missing | CLI missing | none |
| CLI 1.26.906.1630 | too old, sign-in unknown | `--version` |
| Used account signed out, no other | signed out | list, usage |
| Used account signed out, other signed in | says exactly that | list, usage |
| Other account chosen in GOAT | ready, turn answered | `--account u1` in check and turn |
| npm shim | ready, turn answered, `& "quote" %PATH%` unchanged | the same |
| CLI cannot reach Aside, hangs, odd answer, cannot start | unknown with the reason | |
| Another program on the port | unknown | `--version` |
| Aside starts during a turn | leftover run stopped, then skills listed | `exec` first |

Real CLI, Aside closed: "closed". No Aside process in 30 s of sampling, no change in its data folder.

`cargo test -p goat2-engine-api -p goat2-aside-acp` and clippy for both and `goat2-engine-acp`: pass on Windows.

- NOT RUN: real sign-in state, live models and a real turn. Nobody is signed in to Aside on the test machine.
- NOT RUN: a real Aside that is open, and its health answer. The shape comes from the CLI source.
- NOT RUN: the Unix tests changed here, on a Unix machine before the push. CI runs them.
- NOT RUN: macOS by hand.

## Open
- The sign-in handoff of other providers and the Aside browser engine have their own lookup of the CLI and do not know the
  official Windows folder.
