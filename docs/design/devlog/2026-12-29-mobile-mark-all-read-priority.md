# Mobile: Mark all as read and Priority

Phase 1 below was measured on `8d6554eaa5`, before any production change. Phase 2 is at the end.

## What the owner saw, on iPhone

1. Mark all as read does not mark the threads read on other devices.
2. Old threads suddenly move up into Priority.

## Root causes

| # | Client | Cause | Where | Proof |
|---|---|---|---|---|
| 1 | iOS | The list window (10 ordinary rows at first) also hides unread Priority rows, and Mark all as read is planned from the rows left in the window. With 25 unread threads, 10 are sent. | `ThreadListPartition.swift:237-256,361`, `ThreadListPartition+LaunchFold.swift:624-634`, `ThreadsViewModel+Reads.swift:41-47` | failing test |
| 2 | iOS | Follows from 1: when the threads that were read settle, the unread ones behind them take their places in Priority. They do not move up at the tap itself. | same | failing test |
| 3 | iOS | A Priority hold is only added, never dropped when its row leaves. A read thread returns when its settled state is again what it was. | `ThreadsViewModel.swift:483-488` | failing test |
| 4 | iOS | Woke is worked out from visits kept in memory. After a restart, a snoozed thread that failed counts as woke although its card says read. | `LiveGoatCoreClientFrames+ThreadList.swift:317-331` | failing test |
| 5 | iOS, Android | A read that cannot be sent is reported and dropped. Nothing sends it after a reconnect. | `ThreadsViewModel+Reads.swift:119-146`, `ThreadReadMarks.kt:59-71`, `ThreadsPriorityReads.kt:26-40` | failing test on each |
| 6 | iOS, Android | A zero-idle host sends active, pinned and failed unread threads first, then the most recent ones up to a budget of 35. Older unread threads arrive with later pages, so Mark all as read misses them and they join Priority when their page loads. | `rollups/group.rs:100-105`, `thread_groups/wire.rs:59-63`, `list_fill.rs:11-15` | iOS failing test, Android by reading |
| 7 | Android | A failed thread that was read keeps a place in Priority until it is settled, and Clear read cannot remove it. | `ThreadsListV2SearchAndPriority.kt:222-239` | failing test |

## The four clients

Desktop shows the web client, so both columns share one implementation (`apps/web`, `packages/goat2-client`).

| | Desktop | Web | iOS | Android |
|---|---|---|---|---|
| Mark all covers | Every loaded Priority row, its folded unread threads, held launched threads and jobs. Pinned rows are left out. | Same as Desktop | Only Priority rows inside the list window, with their folded threads and counted groups. Pinned rows are left out. | Every loaded Priority row, with folded threads and counted groups. Pinned rows are left out. |
| Unread threads that are not loaded | Unread top-level threads come with the first answer. Held launched ones are loaded at the tap (`heldLaunches.ts:46-63`). | Same | Missed, unless under a counted coordinator | Missed, unless under a counted coordinator |
| Read state is saved | On the owning host (`ui-state.json`, `lastReadSeq`), plus pending positions in local storage | Same | On the owning host. The local overlay is in memory only. | On the owning host. The local overlay is in memory only. |
| Reaches other clients | The host sends the card again, also to a client that resumes later (`host_runs.rs:908`) | Same | Same, once sent | Same, once sent |
| Owning machine offline | Kept and sent again every 30 s and on card changes (`remoteReadSync.ts`) | Same. If the connected host itself is away, the read fails and is not kept. | Error, row comes back, nothing kept | Error, row comes back, nothing kept |
| Conflicting reads | The host keeps the highest sequence. A reply after the tap has a higher one and stays unread. | Same | Same | Same |
| What gives a place in Priority | Request, running or waiting, unread, woke, or a hold from the rows last shown | Same | Same rules, but holds never end by themselves and woke forgets visits | Same rules, plus failed and not settled, read or not |
| Sorted by | Rank, then the last message the person wrote (or creation), then key | Same | Same. Falls back to the update time when a card has neither. | Same |

Defects in the reference that are not to be copied:

- Desktop and Web cut saved read positions to 100 when they load (`uiState.ts:154-157`), before they know which were sent. After more than 100 offline reads, a restart can lose some. An existing test requires the cut (`uiState.test.ts`, "caps bloated legacy").
- Desktop and Web retry on a 30 s timer. The phones must not poll.

## Test results on the base

- iOS `MarkAllReadPriorityTests`: 7 run, 6 fail as expected, 1 passes (an older read does not hide a newer reply). `LaunchedReadsTests`: 20 pass.
- Android `MarkAllReadPriorityTest`: 3 run, 2 fail as expected, 1 passes (all 25 loaded rows are covered). `ThreadReadsTest`: 7 pass.
- Web: 5 files, 46 tests pass.
- Host: `mark_read_many` 2 pass, including that a mark never goes back. `remote_dispatch_pen2` filtered to mark_read: 3 pass.
- NOT RUN: a real phone or a paired scratch host, the full suites, ratchets, performance measurements.

## Proposed fix

1. **Read queue in `goat2-client-core`**, used by both apps through the FFI. One entry per machine and thread with the highest sequence, stored on the phone. An entry goes when its host confirms it or refuses it for good. At most 500 per command and one command per machine at a time. It sends on a tap, on a connection's hello and when a linked machine comes back. No timer. While a read waits, its thread shows as read unless the card has a higher sequence.
2. **Priority rules in the shared crate**: rank, holds and order. Holds are made again from the rows shown, as on web. The apps ask once for a list, never once for a row.
3. **iOS plan from every Priority row**, while the window still limits what is drawn.
4. **Threads that are not loaded** are read with `mark_group_read`, one command per group with unread threads in the chosen machine and project, up to the counts on screen. Hosts without groups already send every unread thread.
5. **Shared golden vectors** for reads, holds, rank and order, replayed by Rust, web, iOS and Android.

Wire frames stay as they are, so older apps and hosts keep working. A host without `mark_read_many` gets single marks.

Limit: a group read names a state of the host that ends when the host restarts, so it cannot be kept for later. For a machine that is offline, only loaded threads can be queued.

## Performance plan

Measure before and after with the same build settings and data: 2,000 threads, 500 of them unread, on two machines.

| Measure | How |
|---|---|
| List load and layout time | XCTest measure on the partition and view model, JVM equivalent on Android |
| Commands for one tap | Counted by the fake connection |
| Full-list requests after a tap | Counted, must be 0 |
| Timers and wakeups while idle | Counted in tests, then confirmed on a device |
| Scrolling and CPU | Simulator and emulator, in slots the coordinator gives |

Known before: 25 unread threads on iOS use 1 command and cover 10 threads.

## Open decisions

1. Android's failed rule is required by `AndroidBeta5IntegratorInvariantsTest.kt:97`. Proposed: follow web and change that test.
2. The web cut to 100 is required by its test. Proposed: cut only after the cards arrive, and never an unsent read.
3. Pinned unread threads are left out of Mark all as read on every client. Proposed: leave this as it is.

## Phase 2: what changed (base `5fdcd83582`, with #7572)

The three open decisions were approved as proposed. On this base the iOS tests still failed 6 of 7 before the fix.

- **Read queue** (`goat2-client-core/src/domains/thread_reads`). Both apps save it on the phone. It sends at a tap, on a host's status, and when a linked machine is heard again. A machine that did not answer is asked again only on news from its host, 30 s later at the earliest. No timer.
- **A waiting read hides its unread mark** until the card has a higher sequence. When the host refuses the read, the mark comes back.
- **Priority** is placed by `place_priority_rows` in `goat2-client-wire`, with one call for a list. The Swift and Kotlin copies of rank, hold and order are deleted.
- **iOS** plans from all of Priority, makes its holds again from the rows of Priority, takes the read state of a failed thread from its card, and saves when a snoozed thread was last read.
- **Android**: a failed thread that was read leaves Priority.
- **Web and Desktop**: saved read positions are no longer cut to 100 at load. Only confirmed ones are pruned, after the cards arrive.
- **Threads that are not loaded** are read with `mark_group_read`, one command per project.

Limits:

- A group read covers a whole project. It is skipped when a loaded unread thread of that project is not in the plan, as a pinned one. Its other unread threads that are not loaded then stay unread. It also reads snoozed unread threads that are not loaded.
- Counts of an offline machine cannot be kept, so only its loaded threads are queued.

Two existing tests changed: `AndroidBeta5IntegratorInvariantsTest` (approved), and one assertion of `LaunchedReadsTests.testAGroupIsNotReadBeforeTheHostSaysHelloAgain`, which required that a read made offline is dropped.

## Review

Independent Opus 5.6 (high), three rounds, source only.

| Round | Commit | Result |
|---|---|---|
| 1 | `9b17af4bf4` | 1 P1: the Read action of one row on Android did not use the queue. 6 P2, 6 P3. |
| 2 | `5ff37d2e38` | 1 P1: the Swift stand-in no longer compiled. 3 P2, 4 P3. |
| 3 | `6eaa7dba0f` | Approved, 0 P0, P1 or P2. 3 P3 left. |

Changed after round 3, and not reviewed: where Android keeps whether a host forwards reads, and the merge of `goat2`.

Left for later:

- A refusal can miss the tap that made the read, when another tap's call carries it. The list shows the thread as unread again, but there is no message.
- A row that was let go while it still runs is not held after its next news is read. Android and iOS agree, web holds it.
- When both routes already have waiting reads, a read that moves from one to the other is not saved again. After a restart it waits for the first one.
- The queue has no shared vectors of its own. Its Kotlin and Swift stand-ins, used only in builds without the Rust library, are kept in line by hand.

## Performance

2,000 threads, 500 of them unread. Debug builds on one Mac, the old and the new code in turn, medians. iOS: a Simulator, 10 runs each. Android: a JVM with the real Rust library, the second of two rounds with 3 runs each. The first round ran while the Mac was busy and was slower.

| | iOS before | iOS after | Android before | Android after |
|---|---|---|---|---|
| Load the list | 97 ms | 98 ms | 134 ms | 145 ms |
| Lay out the list | 44.9 ms | 35.5 ms | 3.8 ms | 5.1 ms |
| One card changes | 7.5 ms | 7.6 ms | 0.5 ms | 0.5 ms |
| Mark all as read | 390 ms | 384 ms | 47 ms | 63 ms |
| Commands for the tap | 2 (two computers) | 2 | 1 (one computer) | 1 |
| Lists asked for again | 0 | 0 | 0 | 0 |

- Android pays for handing 500 rows and reads to the Rust library. The core is asked only about rows that can have a place, so the cost follows the unread, running and held rows, and not the length of the list.
- Nothing was added that runs on a timer. The queue sends on a tap, a host's status, a connection, or when a linked machine is back.
- An earlier version was slower on iOS (one call into Rust for each thread) and was fixed before these runs.
- Not measured: a phone, scrolling, CPU over time, wakeups while idle.

## Verification

On the merge with `goat2` (`05efcf2afc`):

- Rust client-core, wire and FFI: 1,832 pass. Clippy and rustfmt are clean.
- Android: 7,199 tests, 37 skipped, 1 failed. `PerfCReactivityQuiesceTest` fails on `AgentApprovalsScreen.kt` from #7723, and both files are the same on `goat2`. Before the merge all 7,061 passed. The read and Priority tests also pass with the real Rust library.
- iOS on a Simulator: 104 targeted tests pass. The package and its tests also compile without the Rust library, with warnings as errors.
- Web: 13,618 unit tests pass, and the type check is clean.
- Ratchets, parity and discipline: clean.
- The new Android tests for the first review were run on the code before their fixes, and 3 of 4 failed there. The fourth, for Mark unread, passed there because another fault hid the one it covers.

NOT RUN: the full iOS suite (the Simulator timed out before the first test, three times, and eight tests outside this change fail and two hang on the old code too), `swift test`, web browser tests, the Android dev and production variants, a phone or a paired host, scrolling, CPU over time, idle wakeups, screenshots.
