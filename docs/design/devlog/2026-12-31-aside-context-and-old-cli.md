# Aside threads: size of the context, and why an old CLI fails

## Goal
A local Aside thread shows how full its context is. When the CLI does not start a turn, the person reads why and what to do.

## Baseline & Audit Evidence
Baseline `7e3afcad7e8`, CLI 2.26.1224.1830 on macOS.

- Only the Remote Control way sent `usage_update`, so a local thread always said that no usage was reported.
- `aside session inspect <id> --json` names `session.contextWindow.usedTokens` and `totalTokens`. Eight sessions, two of them
  running, were asked with the numbers alone printed: all had both, and each answer took 98 to 175 ms.
- The engine reports the usage of a turn once, when the turn ends. Asking during a turn would show nothing earlier.
- `reply_ends_with_usage_update` is true only for Antigravity, so the update ends no step of an Aside turn.
- A failed first turn said only "aside CLI exited with status exit status: 1". The stderr parser dropped each line before the
  first call that it did not know. An old CLI writes "error: unknown option" in small letters there. The stderr of the reported
  run was not kept, so that this was its text is a conclusion.

## Decisions
- After each local turn, also a failed or cancelled one, the bridge asks once. It asks only a current CLI, only for the Aside of
  this machine, and only while the app runs, so nothing opens. After 2 s it gives up. Every failure means no update.
- Zero, null or a missing count sends nothing. A missing window is sent as 0, which the client takes for unknown.
- Unknown lines before the first call are kept, up to about 4 KiB, and used only when the CLI fails without an error line of its own.
- When that text shows an old CLI, or there is no text, the version check decides, and the turn shows the text of the
  settings page with the version. Any other text is shown as it is, with secrets taken out.

## Verification
- `cargo test --locked -p goat2-aside-acp` and clippy with `--all-targets` on macOS.
- With a fake CLI: a new session with 0, a resumed one with numbers, null, a closed app that is not asked, an old CLI.
- NOT RUN: a real Aside turn, Linux, Windows, the gauge on a screen.

## Known limits
- A session on another machine (`--host`) shows no size.
- The end of a turn waits for the answer, about 0.1 s.
