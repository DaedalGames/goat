# Android thread capture and report attachments

## Scope and plan

Base `bb7743ebc17a5aca5dfbb3517fb565afcf903f06`. The owner reported a crash when taking a screenshot
in an active chat and a file tile below a folded report. The image establishes the tile. No exception
trace came with the report.

| Boundary | Observation at the base | Verification |
|---|---|---|
| Host | `crates/goat2-host-mcp-dispatch/src/mcp/remote_dispatch/deliver_report.rs:196` delivers the report to the receiving agent. | Preserve files, history and agent access. |
| Core | `crates/goat2-client-core/src/internal_delivery.rs:450` classifies the frame. The parser returns reports and outside text. | Run the Rust client suite and exercise its Android bindings. |
| Clients | `apps/mobile-ios/Sources/Features/Threads/Detail/ThreadMessageComponents.swift:288` and `apps/web/src/components/chat/TimelineUserMessageRow.tsx:132` render the report alone. Android adds a separate strip in `ThreadInternalDeliveryViews.kt:141`. | Render an upload, a report and a delivered file in one Android test thread. |
| Platform | `apps/mobile-android/gradle/libs.versions.toml:4` selects Compose UI 1.7.6. The thread uses a reversed list and nested scrolling. | Exercise Android capture search and image requests separately during changes to the feed. Check normal rendering in both themes. |

GOAT 1 `bd37d35b333b06b79ef3de8c69716730300e1510` frames reports as text in
`apps/server/src/remoteReports/reportFrame.ts:80–87`. Ordinary attachments in
`apps/mobile/src/features/threads/ThreadFeed.tsx:1105` remain visible. That client's list at
lines 3089–3096 uses React Native, with no Compose capture implementation to lift.

## Audit and reproduction

- Local and remote reports enter the log as child inputs. The receiving agent still needs the files.
  User uploads and files attached to a final answer (`crates/goat2-host-kit/src/reply_files.rs:71–103`)
  use separate rows. Tool previews read image blocks in `Beta18TurnItemParsers.kt:119–156` and
  `ThreadToolImages.swift:139–154`. The only extra standalone strip found for reports was on Android.
- The Android app registers no screenshot callback or screenshot media observer. Camera launches,
  incoming shares and file viewers require their own actions. The pairing and secret windows set
  secure flags independently. The ordinary thread does not need a new permission.
- With the tests in `4b0ec0f1ca9` on the original app, Android 14 Robolectric exposed the report file
  and returned no second tile after a command folded. A diagnostic run caught the main-thread
  exception `LayoutNode should be attached to an owner` in Compose UI 1.7.6
  `ComposeScrollCaptureCallback.android.kt:169`. The retained callback drew a detached coordinator.
  Searching for capture targets before and after streaming updates passed in the same run.

## Implementation

- The first pass at `44c7c07d74f` removed the report strip. Review of `d8813b31d23` found that a
  person pasting the same report text could lose their own visible upload. The additional test failed
  on that build. At `89455760e02`, Android passes the files of a user row to the report card and
  leaves out those of the internal row. The Rust parser still recognizes both messages. The agent
  keeps the original files and no file types are blocked.
- `d8813b31d23` selects Compose UI and Foundation 1.8.3 through the BOM. The callback draws from
  the current root view at line 168. The two sheet anchor queries follow the Foundation API names.
  The license generator read the production release runtime dependency graph. It also picked up
  14 existing runtime packages missing from the previous catalog.

## Checks

- `cargo test --locked -p goat2-client-core` passed 1,119 tests and
  `cargo test --locked -p goat2-host-kit --lib reply_files::tests` passed 3.
- Android `:app:testPreviewDebugUnitTest` with the host Rust library passed 45 focused tests,
  including sheet navigation, tool images and a queued photo. The final three regression cases in
  `Beta29ScrollComposerStabilityTest` passed again after shortening the fixtures. The screenshot
  test requests two tiles inside the original viewport and checks their returned bounds.
- `node scripts/check-discipline.ts`, `pnpm check:parity`, `pnpm check:ratchets`,
  `node scripts/check-native-mobile-ratchets.ts --android` and
  `python3 scripts/check-layers.py --manifests` passed on the lane.
- NOT RUN: iOS and web runtime tests. Neither client changed.
- NOT RUN: physical Galaxy capture. Only an emulator was available. The reproduction establishes a
  scroll capture failure. It cannot identify the owner's exception without a stack trace.
