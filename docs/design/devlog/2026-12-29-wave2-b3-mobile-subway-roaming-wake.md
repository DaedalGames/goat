# 2026-12-29 — Wave 2 Batch 3: Native Mobile Wake-from-Background, Subway/Roaming Network Loss & Reconnect Parity

- **Lane**: `W2-B3-MOBILE-SUBWAY-ROAMING-WAKE` (Class C3, `$cxc-loop` P->A->B->C->D)
- **Base**: `origin/goat2` (`09b7e17717`)
- **Scope**: Native iOS (`apps/mobile-ios/Sources/Core/Transport/**`, `apps/mobile-ios/Sources/Core/FFI/**`, `apps/mobile-ios/Tests/GoatMobileiOSTests/**`) and Native Android (`apps/mobile-android/app/src/main/java/si/goat/mobile/core/transport/**`, `apps/mobile-android/app/src/main/java/si/goat/mobile/core/rpc/**`, `apps/mobile-android/app/src/main/java/si/goat/mobile/app/**`, `apps/mobile-android/app/src/test/java/si/goat/mobile/**`).
- **Exclusions verified**: `crates/goat2-host-core/src/**` `+0L`; zero overlap with PR #7868 or PR #7873 forbidden file lists; zero UI views modified; all Swift/Kotlin production files `< 800` lines.

## Problem & Root-Cause Audit

1. **iOS Wake-from-Background `@MainActor` Freeze & Unconditional Tunnel Teardown (R2-1 P1-3, R2-5 P1 #8)**
   - `LiveGoatCoreClient.handleSceneDidBecomeActive()` executed `syncSupervisorLifecyclePhase`, `resetHubFailoverFailures`, and `resetPenPathsForRoaming` (`penForgetPaths()` + `penRetireTunnels()`) synchronously on `@MainActor`, freezing the UI when Rust Pen FFI or tunnel teardown blocked and unconditionally nuking healthy tunnels on brief foreground resumes (`< 30s`).
   - `LiveMobileSocketGovernor` did not enable Rust `SupervisorHandle.set_parallel_replacement_enabled(true)`, and `recycleRelaySocketsForDirectRace()` immediately tore down working relay sockets before a replacement socket connected. Furthermore, a failed pending dial while a live socket remained attached overwrote `connectionStatusByEnv[envID]` to `.offline`.
2. **iOS & Android Total Network Loss (`NWPath.unsatisfied` / `ConnectivityManager.NetworkCallback.onLost`) & Rapid Roaming / Captive Portal Churn (R2-5 P1 #8/#9)**
   - iOS `startNetworkPathMonitoring()` ignored `NWPath.Status.unsatisfied`, had no debounce for rapid IPv4/IPv6/interface flaps, and treated captive/constrained Wi-Fi transitions as full direct-upgrade triggers.
   - Android `PenRoamingRecoveryCoordinator.onLost()` only set a boolean flag without notifying `LiveGoatCoreClient`, leaving in-flight RPCs/writes hanging 15–45s until timeout and spinning offline reconnect attempts in subway tunnels. `RoamingNetworkFingerprint` also did not check `NET_CAPABILITY_CAPTIVE_PORTAL`, and `LiveGoatCoreClient` double-called `bridge.resumeWrites()` across `willEnterForeground()` and `didBecomeActive()` without an idempotent `bridgeResumed` guard.
3. **Reconnect `cardCursor` Retention (R2-5 P1 #12)**
   - iOS `emitInitialHostSubscriptions` preferred a potentially stale `rpcSession` replay cursor over a fresher `LiveCardCursorStore` cursor and skipped cold-start hydration fallback on replay.
   - Android `LiveGoatCoreClientCardsStore` and `LiveGoatCoreClientRuntime` treated one-shot fleet list pages (`isListPage == true`) with `remaining > 0` as partial snapshots, clearing `cardsCursorByEnv` and forcing full history refetches on reconnect (violating 1:1 parity with iOS `LiveFleetCardPagesStore`). `LiveGoatCoreClientRuntimeSocketLifecycle` also removed `ws:cards` from `rpcCoordinator` while waiting for `phone_hello` without retaining a fallback cursor in `LiveCardsFirstRequest`.

## Changes

### iOS
- Added `apps/mobile-ios/Sources/Core/Transport/MobileNetworkPathDebouncer.swift`: debounces rapid `NWPath` transitions (`350ms` default, matching Android), detects sustained `.unsatisfied` total network loss after a `1.5s` handover grace window, and flags captive/constrained routes (`protectsWorkingRelayTunnels`).
- Added `apps/mobile-ios/Sources/Core/Transport/LiveGoatCoreClient+ParallelReplacement.swift`:
  - `dialParallelReplacementSocket(for:replaceReason:)` opens replacement sockets beside live sockets without downtime or premature teardown.
  - `handleTotalNetworkLoss(reason:)` aborts stalled in-flight RPCs immediately, pauses offline dial storms, closes dead sockets cleanly, and preserves valid `cardCursor` + retained subscriptions.
  - `retirePenTunnelsForForegroundResume(...)` preserves healthy tunnels on brief foreground resumes via `syncSupervisorForegroundWake` + `penRetireStaleTunnels()`.
  - `resolvedReconnectCardsCursor(for:replayedCursor:)` resolves the freshest valid cursor across reconnects without discarding state.
- Updated `apps/mobile-ios/Sources/Core/Transport/LiveGoatCoreClient+Reconnect.swift`, `LiveGoatCoreClient+Transport.swift`, `LiveGoatCoreClient+FirstCards.swift`, `LiveMobileSocketGovernor.swift`, `UniFFISupervisorBridge.swift`, and `UniFFINativeClientBridge+SocketsAndPairing.swift`:
  - Moved all supervisor/Pen/tunnel work in `handleSceneDidBecomeActive()` and `handleNetworkPathSatisfied(...)` off `@MainActor` onto `reconnectQueue`.
  - Enabled `setSupervisorParallelReplacementEnabled(true)` on supervisor attachment and wired parallel socket handover / failed-replacement preservation in `promoteConnectedSocket` and `handleSocketDisconnected`.

### Android (1:1 Parity)
- Added `apps/mobile-android/app/src/main/java/si/goat/mobile/core/transport/NetworkConnectivityPolicy.kt`: total network loss fast-fail (`handleTotalNetworkLoss`), captive-portal fingerprint check, and healthy foreground connection detection.
- Extracted `apps/mobile-android/app/src/main/java/si/goat/mobile/app/PenRoamingRecoveryCoordinator.kt` from `GoatNativeApplication.kt` (bringing `GoatNativeApplication.kt` down to 617 lines):
  - Added `NET_CAPABILITY_CAPTIVE_PORTAL` detection so captive Wi-Fi transitions never churn working relay tunnels.
  - Added debounced `onLost` confirmation (`1.5s` handover grace) invoking `onNetworkLost()` on sustained total network loss, cancelled cleanly by handover `onAvailable`.
  - Added `hasHealthyConnections` guard in `onForegroundResume()` to preserve healthy tunnels on brief foreground resume.
- Updated `apps/mobile-android/app/src/main/java/si/goat/mobile/core/transport/LiveGoatCoreClientReconnect.kt` and `LiveGoatCoreClient.kt`:
  - Added `networkOffline` gating to pause backoff/watchdog storms during total network loss and resume immediately on `onNetworkAvailable`.
  - Added idempotent `bridgeResumed` `AtomicBoolean` guard around `bridge.resumeWrites(clockMs())`.
- Updated `LiveGoatCoreClientCardsStore.kt`, `LiveGoatCoreClientRuntime.kt`, `LiveCardsFirstRequest.kt`, and `LiveGoatCoreClientRuntimeSocketLifecycle.kt`:
  - Excluded `isListPage` from partial-snapshot cursor clearing (1:1 parity with iOS) and preserved `rpcCoordinator` fallback cursors across `phone_hello` waits.

## Verification (RED -> GREEN & Gates)

- **RED before fix**:
  - iOS `Wave2B3MobileWakeRoamingTests`: 4/4 tests FAILED (9 assertion failures proving `@MainActor` 2.0s freeze, unconditional `penRetireTunnels`, premature relay teardown, and stale cursor replay).
  - Android `Wave2B3MobileWakeRoamingTest`: 2/2 tests FAILED (double `resumeWrites` without `bridgeResumed` guard and cursor cleared by fleet list page).
- **C-Gate R1 Findings Resolved (0 P0, 4 P1, 3 P2, 2 P3 -> all 9 fixed)**:
  - `[P1 #1]` Android `LiveCardsFirstRequest.fallbackCursors`: consumed on `send()`, cleared on local `cards_reset`, `cards_caught_up` (`noteShown`), `forgetCursor`, `wholeList=true` refresh, and `onCardsCursorUpdated(null)`.
  - `[P1 #2]` Android `NetworkConnectivityPolicy.handleTotalNetworkLoss` & `LiveGoatCoreClientReconnect`: freed Rust `ConnectionSupervisor` and bridge socket slots via `onNetworkLostForHost` (`supervisor.onSocketClosed`, `reportHubHealth(DOWN)`), `bridge.onSocketClosed`, and `clearRemoteCardsOwner`; cleared backoff/circuit pause on subway exit (`wasNetworkOffline`).
  - `[P1 #3]` iOS `promoteConnectedSocket`: rejected late connected/hello from stale sockets when a live socket is active; tracked `socketID` per pending RPC and drained only superseded-socket RPCs under lock (zero lock-gap race).
  - `[P1 #4]` iOS `LiveMobileSocketGovernor`: tracked `parallelPendingByEnv` so if primary `sock1` drops while parallel `sock2` is dialing, `releaseSocket` transfers slot ownership to `sock2` cleanly.
  - `[P2 #5]` iOS `armConnectionHeartbeatIfNeeded` / `runConnectionHeartbeat` / `armForegroundReconnectWatchdogIfNeeded`: gated on `!isNetworkMarkedOffline`.
  - `[P2 #6]` iOS background captive transitions skip `markNetworkChangedWhileBackgrounded`; foreground path change avoids double `penForgetPaths`/`penRetireTunnels` and avoids queuing unconsumed Rust supervisor commands.
  - `[P2 #7]` Android `PenRoamingRecoveryCoordinator`: same-`networkKey` non-captive `onCapabilitiesChanged`/`onLinkPropertiesChanged` after `onLost` clears loss timer/flags; added `onBackground()` + 30s short-background threshold & home-host check in `hasHealthyForegroundConnections` (1:1 iOS parity).
  - `[P3 #8]` iOS `MobileNetworkPathDebouncer`: clears `isReportedOffline` only when debounced `onSatisfiedChange` actually commits to fire.
  - `[P3 #9]` Android `LiveGoatCoreClient.ensureBridgeResumed`: resets `bridgeResumed` to `false` if `bridge.resumeWrites` throws so `didBecomeActive()` retries.
- **GREEN after R1 fixes (exact HEAD)**:
  - iOS `swift test --package-path apps/mobile-ios --filter "Wave2B3MobileWakeRoamingTests|Build15RoamingArtifactsInboxRustTests|Build20FfiWire1CoreSupervisorTests|Build23HostRebootReconnectTests|Build33DeadSocketTests|Build33FastRecoveryTests"`: **88/88 passed, 0 failures** (11/11 in `Wave2B3MobileWakeRoamingTests`).
  - Android `./gradlew :app:testPreviewDebugUnitTest` (12 classes: `Wave2B3MobileWakeRoamingTest`, `Beta13ZeroReflectionRoamingTest`, `Beta34HedgedReconnectTest`, `Beta34LinkHealthTest`, `Beta33FastRecoveryTest`, `Beta22HostRebootReconnectTest`, `ResumeReconnectTest`, `CardsHelloFirstTest`, `Beta19FfiWire1RuntimeShellHubTest`, `GoatAndroidLifecycleDriverTest`, `LiveHostRecoveryTest`, `ManualReconnectOverCapTest`): **PASS, 0 failures**.
  - `pnpm check:parity`: **0 findings**.
  - `pnpm check:ratchets`: **ALL PASS** (`ios-swift-file-lines-over-800: 0/0`, `android-kotlin-file-lines-over-800: 0/0`).
  - `node scripts/check-discipline.ts origin/goat2 HEAD`: **0 findings**.
- **NOT RUN**:
  - Simulator / emulator UI screenshot capture (`NOT RUN`: pure transport/reconnect change with zero UI views modified).
  - Full workspace Rust/Cargo test suite (`NOT RUN`: zero Rust files modified).
