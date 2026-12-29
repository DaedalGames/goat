# MOB-2: both native Threads lists use the shared Rust rules

## Goal
Make the iOS and Android Threads lists get their sections, launch fold, bot visibility, Priority order, search ranking, project
view and read plans from `crates/goat2-client-core/src/domains/thread_groups`, and delete the Swift and Kotlin copies in the same
pull request. This follows [the Rust rules of PR 1](./2026-12-29-mob2-thread-list-partition-ssot.md); rule numbers below are the
rows of its parity table.

## Baseline & Audit Evidence
- Base: `1ad71be510c6` on `goat2`.
- Plan audit, two rounds by gemini-4-hydrogen at high effort: FAIL, then GO-WITH-FIXES. All findings were folded into the plan.
- Android with the Rust library, untouched base, `:app:testPreviewDebugUnitTest`: 6545 tests, 459 failed, 16 skipped. In the JUnit
  files kept from the base runs, which cover more than that one task, 352 of 499 failures are `FfiCloudAuthException.Conflict`:
  the library keeps one sign-in registry per process and the tests of one JVM share it.
- iOS on macOS with the Rust library, list code of the base: 2482 passed, 14 failed, 7 skipped, then
  `Build26NewTaskListInboxTests.testALinkInADecisionOpensItsThread` hung. The tests after it did not run, so this is not a full baseline.
- The base did not compile on macOS with the library: `UniFFINativeClientBridge+SocketsAndPairing.swift` passed a `PenPathKind`
  where a `String` is expected. This change fixes it.

## Decisions
Made by the lane unless noted.

Rust changes that the two apps needed:

| Change | Why |
|---|---|
| A project is matched by its name only when the card says nothing about where the thread works | A thread in another folder with the same name moved into the project |
| Read plans name each coordinator with its unread children | iOS and Rust read those children twice |
| `keeps_reads` lets a thread be read while its computer is away, but never a whole group | iOS keeps such reads and sends them later |
| A woke child under a row is part of the read plans | It lifted its row into Priority, and nothing could clear it |
| The Threads divider does not depend on an empty Settled shelf | Both apps draw it that way |
| A named launcher machine is looked up on that machine only | A child folded under an unrelated thread with the same id (web `launchFold.ts`) |
| The host's running and needs-you counts stay when it sends launch pages | The line under a coordinator lost them |
| The prompt time is 0 when a card has neither prompt nor creation time | Web `threadSort.ts` |
| The bots fold lets a thread go when the clock was set back | It stayed for the whole step back |

Behaviour that changes in an app:

- Android, rule 12: under a project filter, active work of other projects stays listed, as on iOS.
- iOS: Priority rows without any time sort by scope key, as on the web. They kept their input order before.
- iOS, rule 16: search uses the four tiers (exact, prefix, part of the title, other fields) in place of the fuzzy score.
- iOS: a project shows its count with a plus sign while threads without a project are still being read, as Android does.
- iOS: a thread that has only `parentThreadID` is hidden as a subagent. Live cards were read that way already.

Without the Rust library there is no list and no second set of rules. Such a build stops with a message that names the scripts to
run. When the library is there and fails, the last good list of the same view stays on screen and the failure is logged.

## Replacement Check
Android, deleted at `f8a19cc06f` and found in no file under `app/src` outside tests: `ThreadsBotVisibility`, `SharedProjectSections`,
`rankThreadsForSearch`, `retainPageOneNeedsYouAndRunning`, `staysFoldedUnderLauncher`, `computeLaunchLifts`, `placeInPriority`,
`buildMarkAllReadPlan`, `buildClearReadPlan`, `orderedForShelf`, `launchedGroupOf`, `withoutJobThreads`,
`resolveLauncherChildCounts`, and the bridge calls `placePriorityRows`, `orderThreads` and `projectSections` with their stand-ins.
The word `projectSections` is left in one comment, which names the web function. Android production code: 791 lines added, 1710 deleted.

iOS: open.

## Active Branches/SHAs
| Branch | Owner | Scope | Tip |
|---|---|---|---|
| `feat/mob2-mobile-thread-list-ssot-cutover-2` | MOB-2 lane | Rust, Android, iOS | `f8a19cc06f` (2026-12-30), Android not compiled yet |

## Verification Proofs
- Rust, working tree before `f8a19cc06f`: `cargo test --locked -p goat2-client-core --lib` -> 1000 passed, 0 failed.
- NOT RUN on the final commit yet: every check of the lane.

## Open Gaps
1. Android has not been compiled or tested after the change.
2. The iOS change is not committed.
3. The opt-in Android job of `native-android.yml` runs without the library, so it needs a second run for the list tests.
4. The base failures of the library-linked Android suite stay. They need a sign-in registry that tests can reset.
