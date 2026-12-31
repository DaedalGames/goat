# Android report and cross-thread delivery rows

## Goal

Show the title and status above the computer and a one-line preview. Keep opening the source and expanding the message separate, with at least 48dp for each action. Target about 58dp at the default reading size and allow more room for larger fonts.

## Baseline and audit

On 2026-12-31 the branch `goat2_report-row-android` started at `fdf5020d277546f37dc11bd88f3a2c9fbf56e843`. Neither Kotlin path overlapped any of the 54 open PRs checked through GitHub, including full file lists for the three PRs with more than 100 files.

- At this revision, `apps/mobile-android/app/src/main/java/si/goat/mobile/features/threads/detail/ThreadInternalDeliveryViews.kt:215-319,474-568` places a two-line preview under the header. The source and toggle use different actions. `ThreadDeliveryRow.kt:26-57` routes resolved bots separately.
- GOAT 1 at `916b5ccc1b2b6d4ecd991ab1573172bab8fb1cc4`, `apps/server/src/remoteReports/reportFrame.ts:13-30,80-87`, carries machine, status, runtime attribution and quoted text. It supplies no native Compose geometry to lift.
- The default seed in `scripts/lib/mobile-e2e/fixtures.ts:76-86` begins with prose. `ThreadInternalDeliveryParser.kt:69-73` and `crates/goat2-client-core/src/internal_delivery/remote_reports.rs:232-254,419-422` require a leading frame and report headers. Use the same canonical frames on both builds, supplied only to the isolated Replay host.

## Measurements and decisions

Baseline on Android API 34 in Robolectric with native graphics, 412dp width and 2 pixels per dp. A temporary test source set mounted the production report and cross-thread composables with long text. Each surface measured 209 pixels (104.5dp). The source actions measured 20.5dp and 18dp high. The 48dp chevrons lacked action descriptions and expansion state. At 300dp with twice the font size, a long computer name displaced both title and status. The baseline Rust-backed navigation and reactive-title tests both passed.

The design review selected separate source and disclosure regions so a 48dp source target cannot overlap the preview. The audit identified child wake summaries as distinct from ordinary previews. A failure can follow a long child title and be absent from the expanded body. Preserve that line, including workspace preparation failure.

The expanded navigation test failed against the unchanged Android production source at the minimum hit-area assertion (Beta15PrBoardBotParityTest.kt, checkActions). The baseline DevCutoverDebug APK includes the x86_64 client library and was saved before editing either production file.

## Implementation and verification

The report and ordinary cross-thread paths share a two-column header in `ThreadInternalDeliveryViews.kt`. The source opens from the title side and the chevron side includes the preview. A row without a destination toggles as one button. Existing localized state and action labels supply TalkBack semantics. No new copy or resource keys were needed. Other notice kinds retain their existing layout. `ThreadDeliveryRow.kt` distinguishes child outcomes.

- Observed on the isolated paired Android 15 emulator before editing production sources. Light and Dark showed three linked reports. The accessibility layer already expanded the old source targets to 48dp despite their smaller Compose layout bounds.
- The production change passed the same minimum size assertion. The updated `Beta15PrBoardBotParityTest` checks disjoint bounds and the open, expand and collapse sequence for both types. Its reactive-title test and the existing child parser test passed too.
- Native graphics at 412dp measured 58.5dp for each two-line row with a computer, 56dp without one. The two linked actions measured 155dp and 233dp wide, each 58.5dp high. Both expanded source links measured 48dp high. At 300dp and 200% font size the status can wrap. The preview stays on one line. The separate failure summary remains visible.
- The x86_64 Android FFI build passed 16KB alignment. The Rust-backed JVM tests used `native/goat-pen-rs/scripts/build-host-test-ffi.sh`. The DevCutoverDebug APK and three focused tests plus one temporary measurement ran with zero failures before commit. Final commit proof and review are recorded in the PR.
- NOT RUN: signed release build, full Android suite and train checks. This change targets a Compose view and its focused tests.

At `b8c0d0f29a6bd0ea3449d0d13b29ecc99f379c2e`, the test file retained its physical line count but exceeded the existing effective-line ceiling by six. Consolidated the lookup and assertion code without dropping the two navigation or expansion cases.

## Independent review and repair

Review of `104134d455447e3db93685d5a886016e5c7bf7f8` found a P1. The outcome of a failed child disappeared on expansion. Reproduced with `crates/goat2-client-core/tests/fixtures/client-rules.json:235` through the Rust classifier, `ThreadDeliveryRow` and the Compose card. The closed row showed the workspace preparation failure. The expanded row showed only the missing-branch detail. The extended Rust-backed navigation test failed at its expanded-summary assertion, one failure in four runs including the measurement.

The expanded cross-thread body now retains an independent summary above the Markdown. A summary that already starts the body appears only once. Non-cross-thread notices keep the previous logic. The existing test checks closed, open and reclosed failure states and a normal message with its own first-line preview.
