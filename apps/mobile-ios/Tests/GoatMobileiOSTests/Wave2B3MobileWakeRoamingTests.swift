import Foundation
import XCTest
@testable import GoatMobileiOSCore

/// Wave 2 Batch 3 (R2-1 P1-3/P2-4 + R2-5 P1 #8/#9/#12) regression suite for iOS wake-from-background,
/// parallel replacement, healthy tunnel preservation, cardCursor retention, total network loss, and
/// rapid roaming / captive Wi-Fi debouncing.
final class Wave2B3MobileWakeRoamingTests: XCTestCase {
    private final class WakeRoamingSpyBridge: NativeClientBridgeProtocol, PenRoamingBridgeProtocol, @unchecked Sendable {
        let inner = FakeNativeClientBridge()
        private let lock = NSLock()
        private var _forgetPathsMainThreadCalls = 0
        private var _retireTunnelsMainThreadCalls = 0
        private var _forgetPathsCount = 0
        private var _retireTunnelsCount = 0
        private var _noteNetworkChangedCount = 0
        private var _relaySocketIDs: Set<String> = []
        private var _closedSockets: [(socketID: String, reason: String)] = []
        private var _subscribedTopicsWithCursor: [(socketID: String, environmentID: String, topic: String, paramsJSON: String?, cursor: String?)] = []
        private var _blockForgetPathsGate: DispatchSemaphore?
        private var _forgetPathsEnteredGate: DispatchSemaphore?

        var forgetPathsMainThreadCalls: Int { lock.withLock { _forgetPathsMainThreadCalls } }
        var retireTunnelsMainThreadCalls: Int { lock.withLock { _retireTunnelsMainThreadCalls } }
        var forgetPathsCount: Int { lock.withLock { _forgetPathsCount } }
        var retireTunnelsCount: Int { lock.withLock { _retireTunnelsCount } }
        var noteNetworkChangedCount: Int { lock.withLock { _noteNetworkChangedCount } }
        var closedSockets: [(socketID: String, reason: String)] { lock.withLock { _closedSockets } }
        var subscribedTopicsWithCursor: [(socketID: String, environmentID: String, topic: String, paramsJSON: String?, cursor: String?)] {
            lock.withLock { _subscribedTopicsWithCursor }
        }

        func markRelaySocket(_ socketID: String) {
            lock.withLock { _ = _relaySocketIDs.insert(socketID) }
        }

        func installForgetPathsBlocker(entered: DispatchSemaphore, release: DispatchSemaphore) {
            lock.withLock {
                _forgetPathsEnteredGate = entered
                _blockForgetPathsGate = release
            }
        }

        // MARK: PenRoamingBridgeProtocol

        func penForgetPaths() {
            let isMain = Thread.isMainThread
            let (entered, release) = lock.withLock { () -> (DispatchSemaphore?, DispatchSemaphore?) in
                _forgetPathsCount += 1
                if isMain { _forgetPathsMainThreadCalls += 1 }
                return (_forgetPathsEnteredGate, _blockForgetPathsGate)
            }
            entered?.signal()
            _ = release?.wait(timeout: .now() + 2.0)
        }

        @discardableResult
        func penRetireTunnels() -> UInt32 {
            let isMain = Thread.isMainThread
            lock.withLock {
                _retireTunnelsCount += 1
                if isMain { _retireTunnelsMainThreadCalls += 1 }
            }
            return 1
        }

        func noteDirectHintNetworkChanged() {
            lock.withLock { _noteNetworkChangedCount += 1 }
        }

        @discardableResult
        func cancelPendingSocketOpen(socketID: String, generation: UInt64) -> Bool { true }

        func isSocketOnRelay(socketID: String) -> Bool {
            lock.withLock { _relaySocketIDs.contains(socketID) }
        }

        // MARK: NativeClientBridgeProtocol Forwarding

        func subscribeWake(_ onWake: @escaping @Sendable () -> Void) throws -> UInt64 { try inner.subscribeWake(onWake) }
        func unsubscribeWake(token: UInt64) { inner.unsubscribeWake(token: token) }
        func drainChanges(maxItems: UInt32) -> NativeChangeBatch { inner.drainChanges(maxItems: maxItems) }
        func setActiveSurface(_ surface: NativeClientSurface) { inner.setActiveSurface(surface) }
        func metricsSnapshot() -> FfiBoundaryMetricsSnapshot { inner.metricsSnapshot() }
        func canonicalMethodName(_ method: String) -> String { inner.canonicalMethodName(method) }
        func openManagedSocket(environmentID: String, request: PenOpenSocketRequest) throws {
            try inner.openManagedSocket(environmentID: environmentID, request: request)
        }
        func closeManagedSocket(socketID: String, reason: String) {
            lock.withLock { _closedSockets.append((socketID, reason)) }
            inner.closeManagedSocket(socketID: socketID, reason: reason)
        }
        func sendRawText(socketID: String, text: String) throws { try inner.sendRawText(socketID: socketID, text: text) }
        func sendRpcRequest(
            socketID: String, environmentID: String, method: String, paramsJSON: String,
            clientRequestID: String?, timeoutMs: UInt64?
        ) throws -> String {
            try inner.sendRpcRequest(
                socketID: socketID, environmentID: environmentID, method: method,
                paramsJSON: paramsJSON, clientRequestID: clientRequestID, timeoutMs: timeoutMs
            )
        }
        func cancelRpcRequest(requestID: String) { inner.cancelRpcRequest(requestID: requestID) }
        func subscribeTopic(socketID: String, environmentID: String, topic: String, paramsJSON: String?, cursor: String?) throws {
            lock.withLock { _subscribedTopicsWithCursor.append((socketID, environmentID, topic, paramsJSON, cursor)) }
            try inner.subscribeTopic(socketID: socketID, environmentID: environmentID, topic: topic, paramsJSON: paramsJSON, cursor: cursor)
        }
        func queryShellCards(environmentID: String?, limit: UInt32) throws -> [NativeShellCardRecord] {
            try inner.queryShellCards(environmentID: environmentID, limit: limit)
        }
        func activeMarkdownSnapshot(environmentID: String, threadID: String) -> String? {
            inner.activeMarkdownSnapshot(environmentID: environmentID, threadID: threadID)
        }
        func listActivityItems(environmentID: String?) throws -> [NativeActivityItemRecord] {
            try inner.listActivityItems(environmentID: environmentID)
        }
        func enqueueOutbox(
            entryID: String, clientRequestID: String, environmentID: String, scopeID: String,
            kind: NativeOutboxKind, payloadJSON: String, attachmentPaths: [String]
        ) throws -> NativeOutboxEntryRecord {
            try inner.enqueueOutbox(
                entryID: entryID, clientRequestID: clientRequestID, environmentID: environmentID,
                scopeID: scopeID, kind: kind, payloadJSON: payloadJSON, attachmentPaths: attachmentPaths
            )
        }
        func listOutbox(environmentID: String, scopeID: String) throws -> [NativeOutboxEntryRecord] {
            try inner.listOutbox(environmentID: environmentID, scopeID: scopeID)
        }
        func ackOutboxDelivered(clientRequestID: String) throws { try inner.ackOutboxDelivered(clientRequestID: clientRequestID) }
        func cancelOutbox(entryID: String) throws -> Bool { try inner.cancelOutbox(entryID: entryID) }
        func retryOutbox(entryID: String) throws -> Bool { try inner.retryOutbox(entryID: entryID) }
        func newPhoneIdentity() throws -> PenPhoneIdentityRecord { try inner.newPhoneIdentity() }
        func phoneIdentity(fromNoiseKeyB64 noiseKeyB64: String) throws -> PenPhoneIdentityRecord {
            try inner.phoneIdentity(fromNoiseKeyB64: noiseKeyB64)
        }
        func pairOpen(request: PenPairingDialRequest) throws -> PenPairingOpenedRecord { try inner.pairOpen(request: request) }
        func pairHttp(handleID: String, method: String, path: String, bodyText: String?, timeoutMs: UInt32) throws -> PenPairingHttpResponse {
            try inner.pairHttp(handleID: handleID, method: method, path: path, bodyText: bodyText, timeoutMs: timeoutMs)
        }
        func pairClose(handleID: String) { inner.pairClose(handleID: handleID) }
        func compiledRelays() -> [String] { inner.compiledRelays() }
        func setInboundFrameHandler(_ handler: (@Sendable (_ environmentID: String, _ socketID: String, _ rawJSON: String) -> Void)?) {
            inner.setInboundFrameHandler(handler)
        }
        func setSocketCloseDetailHandler(_ handler: (@Sendable (_ environmentID: String, _ socketID: String, _ code: UInt16, _ reason: String, _ refusalReason: String?) -> Void)?) {
            inner.setSocketCloseDetailHandler(handler)
        }
        func pauseWrites() -> NativeLifecycleReport { inner.pauseWrites() }
        func quiesceAndClose(generation: UInt64, deadlineMs: UInt32) throws -> NativeQuiesceReport {
            try inner.quiesceAndClose(generation: generation, deadlineMs: deadlineMs)
        }
        func willEnterForeground() -> NativeLifecycleReport { inner.willEnterForeground() }
        func didBecomeActive() -> NativeLifecycleReport { inner.didBecomeActive() }
        func trimMemory() -> NativeTrimReport { inner.trimMemory() }
    }

    private func makeStore(envID: String = "env-b3-1") -> NativePairedMachineStore {
        let store = NativePairedMachineStore(backend: InMemoryKeychainForRealHub())
        store.savePairedMachines([
            PersistedPairedMachineRecord(
                environmentID: envID,
                nodeID: "node-\(envID)",
                displayName: "Mac Studio",
                remoteNoisePubB64: Data(repeating: 0x33, count: 32).base64EncodedString(),
                relays: ["https://relay.example.test"],
                direct: ["100.64.0.42:8787"],
                hostAddress: "100.64.0.42:8787",
                routeKindRaw: ConnectionRouteKind.penRelay.rawValue
            ),
        ])
        return store
    }

    // MARK: - R2-1 P1-3: Wake-from-background MUST NOT block @MainActor

    @MainActor
    func testHandleSceneDidBecomeActiveRunsBlockingPenWorkOffMainActor() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let firstSocket = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: firstSocket, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        // Disconnect while backgrounded so foreground resume MUST run roaming path reset.
        client.handleSceneDidEnterBackground()
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: firstSocket, state: "disconnected", detail: "closeCode=1006")],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        let entered = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        bridge.installForgetPathsBlocker(entered: entered, release: release)
        defer { release.signal() }

        // Calling handleSceneDidBecomeActive() on @MainActor must return immediately without executing Pen work on MainActor.
        let started = Date()
        client.handleSceneDidBecomeActive()
        let elapsed = Date().timeIntervalSince(started)

        XCTAssertLessThan(elapsed, 0.25, "handleSceneDidBecomeActive() must not block @MainActor waiting on Pen FFI")
        XCTAssertEqual(bridge.forgetPathsMainThreadCalls, 0, "penForgetPaths() must NEVER run on the main thread")
        XCTAssertEqual(bridge.retireTunnelsMainThreadCalls, 0, "penRetireTunnels() must NEVER run on the main thread")

        XCTAssertEqual(entered.wait(timeout: .now() + 2.0), .success, "penForgetPaths() must run asynchronously off MainActor")
        release.signal()
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()
        XCTAssertGreaterThanOrEqual(bridge.forgetPathsCount, 1)
    }

    // MARK: - R2-1 P1-3 & R2-5 P1 #8: Brief foreground resume preserves healthy tunnels

    func testBriefForegroundResumePreservesHealthyTunnelsWithoutNukingAllTunnels() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let firstSocket = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: firstSocket, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        // Brief background (< 30s) with no network change and a healthy connected socket.
        client.handleSceneDidEnterBackground()
        client.handleSceneDidBecomeActive()
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()

        XCTAssertEqual(
            bridge.retireTunnelsCount, 0,
            "Brief foreground resume with a healthy connected socket must NOT unconditionally nuke all Pen tunnels"
        )
        XCTAssertFalse(
            bridge.closedSockets.contains(where: { $0.socketID == firstSocket }),
            "Healthy socket must remain open during brief foreground resume"
        )
    }

    // MARK: - R2-1 P1-3 & R2-5 P1 #8: Parallel replacement keeps working relay alive when upgrade dial fails

    func testParallelReplacementKeepsWorkingRelayAliveWhenUpgradeDialFails() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let relaySocket = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.markRelaySocket(relaySocket)
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: relaySocket, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        // Make the second (direct upgrade) dial stay pending / fail (e.g., captive Wi-Fi portal).
        bridge.inner.openSocketHandler = { _, _, _ in NativeChangeBatch(changes: [], hasMore: false) }

        client.handleNetworkPathSatisfied(isExpensive: false)
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()

        XCTAssertEqual(bridge.inner.openedSockets.count, 2, "Parallel direct-upgrade socket should be dialed alongside live relay")
        let replacementSocket = try XCTUnwrap(bridge.inner.openedSockets.last).socketID
        XCTAssertFalse(
            bridge.closedSockets.contains(where: { $0.socketID == relaySocket }),
            "Working relay socket must NOT be closed before parallel replacement socket connects"
        )
        XCTAssertEqual(
            client.lock.withLock { client.socketIDByEnv["env-b3-1"] },
            relaySocket,
            "Active socket must remain the working relay socket while parallel replacement dials"
        )

        // Now fail the parallel replacement dial: the working relay socket must stay online!
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: replacementSocket, state: "disconnected", detail: "closeCode=1006")],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        XCTAssertEqual(
            client.lock.withLock { client.socketIDByEnv["env-b3-1"] },
            relaySocket,
            "Failed parallel replacement dial must preserve the live relay socket"
        )
        XCTAssertEqual(
            client.lock.withLock { client.connectionStatusByEnv["env-b3-1"] },
            .online,
            "Failed parallel replacement dial must NOT flip live environment offline"
        )
    }

    // MARK: - R2-5 P1 #12: Preserve fresher valid cardCursor across reconnects

    func testReconnectPreservesFresherValidCardCursorOverStaleReplayCursor() async throws {
        let bridge = WakeRoamingSpyBridge()
        let cursorStore = LiveCardCursorStore.inMemory()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false,
            cardCursorStore: cursorStore
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let sock1 = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()
        bridge.inner.sayHello(environmentID: "env-b3-1", socketID: sock1)
        await client.waitForDrainIdle()

        // Receive card + caught_up with cursor seq 10, then advance cardCursorStore directly to seq 25
        // (simulating cursor store ahead of stale rpcSession entry).
        bridge.inner.emitInboundFrame(
            environmentID: "env-b3-1",
            socketID: sock1,
            rawJSON: #"{"type":"card_changed","card":{"id":"thr-1","title":"Test","updatedAt":"2026-12-29T00:00:00Z"}}"#
        )
        bridge.inner.emitInboundFrame(
            environmentID: "env-b3-1",
            socketID: sock1,
            rawJSON: #"{"type":"cards_caught_up","cursor":{"epoch":"ep-1","cardSeq":10}}"#
        )
        await client.waitForDrainIdle()

        let fresherCursor = try XCTUnwrap(cursorStore.recordCaughtUp(
            environmentID: "env-b3-1",
            cursorObject: ["epoch": "ep-1", "cardSeq": 25],
            isDelta: false,
            rawCardsForAtomicBaseline: nil
        ))

        // Drop socket 1 and reconnect on socket 2.
        bridge.inner.subscribedTopics.removeAll()
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "disconnected", detail: "closeCode=1006")],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        client.retryOfflineMachinesImmediately(reason: "foreground")
        await client.waitForDrainIdle()
        let sock2 = try XCTUnwrap(bridge.inner.openedSockets.last).socketID
        XCTAssertNotEqual(sock1, sock2)
        bridge.inner.sayHello(environmentID: "env-b3-1", socketID: sock2)
        await client.waitForDrainIdle()

        let cardsSub = try XCTUnwrap(bridge.subscribedTopicsWithCursor.last(where: { $0.topic == "subscribe_cards" && $0.socketID == sock2 }))
        XCTAssertEqual(
            cardsSub.cursor,
            fresherCursor,
            "Reconnect must preserve the freshest valid cardCursor instead of replaying a stale or nil cursor"
        )
        XCTAssertFalse(
            (cardsSub.paramsJSON ?? "").contains("projectPage"),
            "Reconnect subscribe_cards with valid after cursor must not include projectPage"
        )
    }

    // MARK: - R2-5 P1 #8/#9: Total network loss (NWPath.unsatisfied) fast-fail + debounce + captive protection

    func testTotalNetworkLossNWPathUnsatisfiedAbortsStalledWritesFastAndResumesOnSatisfied() async throws {
        let bridge = WakeRoamingSpyBridge()
        let cursorStore = LiveCardCursorStore.inMemory()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false,
            cardCursorStore: cursorStore
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let sock1 = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()
        bridge.inner.sayHello(environmentID: "env-b3-1", socketID: sock1)
        bridge.inner.emitInboundFrame(
            environmentID: "env-b3-1",
            socketID: sock1,
            rawJSON: #"{"type":"card_changed","card":{"id":"thr-sub","title":"Subway","updatedAt":"2026-12-29T00:00:00Z"}}"#
        )
        bridge.inner.emitInboundFrame(
            environmentID: "env-b3-1",
            socketID: sock1,
            rawJSON: #"{"type":"cards_caught_up","cursor":{"epoch":"ep-sub","cardSeq":77}}"#
        )
        await client.waitForDrainIdle()
        let savedCursor = try XCTUnwrap(cursorStore.cursor(for: "env-b3-1"))

        // Start a write RPC with a 30s timeout that never gets an answer (subway tunnel!).
        bridge.inner.rpcResponder = nil
        let rpcStarted = Date()
        let pendingWrite = Task<String?, any Error> {
            try await client.performCanonicalRPC(
                environmentID: "env-b3-1",
                method: "send_input",
                paramsJSON: #"{"threadId":"thr-sub","text":"hello from subway"}"#,
                clientRequestID: "req-subway-1",
                timeoutMs: 30_000
            )
        }
        // Wait deterministically for the RPC to register in pendingRPCs.
        let rpcRegistered = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in !client.lock.withLock { client.pendingRPCs.isEmpty } },
            object: nil
        )
        let registeredResult = await XCTWaiter().fulfillment(of: [rpcRegistered], timeout: 2.0)
        XCTAssertEqual(registeredResult, .completed, "RPC should be pending before total network loss")

        // Drive debouncer with `.unsatisfied` (subway tunnel) -> confirms loss fast and aborts in-flight write!
        let debouncer = MobileNetworkPathDebouncer(
            debounceSeconds: 0.03,
            lossConfirmSeconds: 0.05,
            onSatisfiedChange: { isExpensive, isCaptive in
                client.handleNetworkPathSatisfied(isExpensive: isExpensive, isCaptiveOrConstrained: isCaptive)
            },
            onTotalNetworkLoss: {
                client.handleTotalNetworkLoss(reason: "nwpath-unsatisfied")
            }
        )
        debouncer.observe(MobileNetworkPathSnapshot(status: .satisfied, isExpensive: true, interfaceNames: ["pdp_ip0"]))
        debouncer.observe(MobileNetworkPathSnapshot(status: .unsatisfied, isExpensive: false, interfaceNames: []))

        do {
            _ = try await pendingWrite.value
            XCTFail("Pending write RPC must fail fast on total network loss instead of succeeding")
        } catch {
            let elapsed = Date().timeIntervalSince(rpcStarted)
            XCTAssertLessThan(elapsed, 3.0, "In-flight write must fail fast on NWPath.unsatisfied instead of hanging 15-45s")
        }
        await client.waitForDrainIdle()
        XCTAssertTrue(client.isNetworkMarkedOffline)
        XCTAssertEqual(client.lock.withLock { client.connectionStatusByEnv["env-b3-1"] }, .offline)
        XCTAssertFalse(client.hasPendingReconnectTimerForTesting, "No backoff timer storm while totally offline")
        XCTAssertEqual(cursorStore.cursor(for: "env-b3-1"), savedCursor, "Total network loss must preserve valid cardCursor")

        // Exit subway -> `.satisfied` arrives -> reconnects immediately and preserves valid cardCursor!
        bridge.inner.subscribedTopics.removeAll()
        debouncer.observe(MobileNetworkPathSnapshot(status: .satisfied, isExpensive: true, interfaceNames: ["pdp_ip0"]))
        let reconnected = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in bridge.inner.openedSockets.count >= 2 },
            object: nil
        )
        let reconnectResult = await XCTWaiter().fulfillment(of: [reconnected], timeout: 3.0)
        XCTAssertEqual(reconnectResult, .completed, "Expected reconnect dial after subway exit")
        await client.waitForDrainIdle()
        let sock2 = try XCTUnwrap(bridge.inner.openedSockets.last).socketID
        bridge.inner.sayHello(environmentID: "env-b3-1", socketID: sock2)
        await client.waitForDrainIdle()

        let cardsSub = try XCTUnwrap(bridge.subscribedTopicsWithCursor.last(where: { $0.topic == "subscribe_cards" && $0.socketID == sock2 }))
        XCTAssertEqual(cardsSub.cursor, savedCursor, "Reconnect after subway total network loss must preserve cardCursor")
    }

    func testRapidNetworkPathFlappingAndCaptiveTransitionDebouncedWithoutKillingRelay() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let relaySocket = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.markRelaySocket(relaySocket)
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: relaySocket, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        final class CounterBox: @unchecked Sendable {
            private let lock = NSLock()
            private var _satisfied: [(Bool, Bool)] = []
            private var _losses = 0
            func recordSatisfied(_ exp: Bool, _ cap: Bool) { lock.withLock { _satisfied.append((exp, cap)) } }
            func recordLoss() { lock.withLock { _losses += 1 } }
            var satisfied: [(Bool, Bool)] { lock.withLock { _satisfied } }
            var losses: Int { lock.withLock { _losses } }
        }
        let box = CounterBox()
        let debouncer = MobileNetworkPathDebouncer(
            debounceSeconds: 0.08,
            lossConfirmSeconds: 0.20,
            onSatisfiedChange: { exp, cap in
                box.recordSatisfied(exp, cap)
                client.handleNetworkPathSatisfied(isExpensive: exp, isCaptiveOrConstrained: cap)
            },
            onTotalNetworkLoss: { box.recordLoss() }
        )

        // Initial path baseline
        debouncer.observe(MobileNetworkPathSnapshot(status: .satisfied, isExpensive: true, interfaceNames: ["pdp_ip0"]))
        // Brief handover drop + rapid IPv4/IPv6/captive Wi-Fi flap burst within 40ms
        debouncer.observe(MobileNetworkPathSnapshot(status: .unsatisfied, isExpensive: false, interfaceNames: []))
        debouncer.observe(MobileNetworkPathSnapshot(status: .satisfied, isExpensive: false, interfaceNames: ["en0"], supportsIPv4: true, supportsIPv6: false, isCaptivePortalSuspected: true))
        debouncer.observe(MobileNetworkPathSnapshot(status: .satisfied, isExpensive: false, interfaceNames: ["en0"], supportsIPv4: true, supportsIPv6: true, isCaptivePortalSuspected: true))

        let settled = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in !box.satisfied.isEmpty },
            object: nil
        )
        let settleResult = await XCTWaiter().fulfillment(of: [settled], timeout: 2.0)
        XCTAssertEqual(settleResult, .completed, "Expected debouncer to coalesce burst")
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()

        XCTAssertEqual(box.losses, 0, "Brief handover drop followed by satisfied path must NOT trigger total network loss")
        XCTAssertEqual(box.satisfied.count, 1, "Rapid IPv4/IPv6/interface bursts must coalesce into ONE debounced event")
        XCTAssertEqual(box.satisfied.first?.1, true, "Captive portal transition must be marked captive/constrained")
        XCTAssertEqual(bridge.retireTunnelsCount, 0, "Captive portal transition must NOT retire working relay tunnels")
        XCTAssertFalse(
            bridge.closedSockets.contains(where: { $0.socketID == relaySocket }),
            "Captive portal transition must NOT kill working relay socket"
        )
        XCTAssertEqual(client.lock.withLock { client.socketIDByEnv["env-b3-1"] }, relaySocket)
    }

    func testSupervisorBridgeEnablesParallelReplacementOnAttachment() {
        final class ParallelSpySupervisor: NativeSupervisorBridgeProtocol, @unchecked Sendable {
            private let lock = NSLock()
            private var _parallelEnabledCalls: [Bool] = []
            var parallelEnabledCalls: [Bool] { lock.withLock { _parallelEnabledCalls } }
            func setSupervisorParallelReplacementEnabled(_ enabled: Bool, nowMs: UInt64) { lock.withLock { _parallelEnabledCalls.append(enabled) } }
            func syncSupervisorCatalog(_ hosts: [NativeSupervisorHostSpec]) throws {}
            func configureHubFailover(_ config: NativeHubFailoverConfig) throws {}
            func setPreferredHub(_ preferredHubID: String?, nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func setHubFailoverCandidates(preferredHubID: String?, candidates: [NativeHubCandidate], nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func promoteStandbyHub(environmentID: String, nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func reportHubHealth(environmentID: String, health: NativeHubHealth, nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func resetHubFailoverFailures(nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func setHubFailbackProbeAllowed(_ allowed: Bool, nowMs: UInt64) throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func hubFailoverState() throws -> NativeHubFailoverState { NativeHubFailoverState() }
            func hubFailoverNextDeadlineMs(nowMs: UInt64) throws -> UInt64? { nil }
            func hubFailoverWatchedIDs() throws -> [String] { [] }
            func foldMachineInterest(_ input: NativeMachineInterestInput, nowMs: UInt64) throws -> NativeFoldedMachineInterestPlan { NativeFoldedMachineInterestPlan() }
            func foldInterestLevels(_ levels: [NativeMachineInterestLevel], hidden: Bool) throws -> NativeMachineInterestLevel { .summary }
            func syncSupervisorLifecyclePhase(_ phase: NativeSupervisorLifecyclePhase, nowMs: UInt64) {}
            func syncSupervisorNetworkPathChanged(nowMs: UInt64) {}
            func syncSupervisorBackgroundQuiesce(nowMs: UInt64) {}
            func syncSupervisorRevokeHost(_ environmentID: String) {}
        }
        let spy = ParallelSpySupervisor()
        let governor = LiveMobileSocketGovernor()
        governor.attachSupervisorBridge(spy)
        XCTAssertEqual(spy.parallelEnabledCalls, [true], "Attaching supervisor bridge must enable parallel replacement")
    }

    // MARK: - C-Gate R1 P1/P2/P3 Regression Tests

    func testPromoteConnectedSocketRejectsStaleSocketAndPreservesNewSocketRPCs() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let sock1 = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        // Dial parallel replacement sock2 while sock1 is live.
        bridge.inner.openSocketHandler = { _, _, _ in NativeChangeBatch(changes: [], hasMore: false) }
        XCTAssertTrue(client.dialParallelReplacementSocket(for: "env-b3-1", replaceReason: "roaming-direct-upgrade"))
        let sock2 = try XCTUnwrap(bridge.inner.openedSockets.last).socketID
        XCTAssertNotEqual(sock1, sock2)

        // Promote sock2 -> sock1 is superseded and closed.
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock2, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()
        XCTAssertEqual(client.lock.withLock { client.socketIDByEnv["env-b3-1"] }, sock2)

        // A late connected/hello event from stale sock1 must NOT hijack sock2 or close sock2.
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()
        XCTAssertEqual(client.lock.withLock { client.socketIDByEnv["env-b3-1"] }, sock2, "Stale socket must NOT hijack active live socket")
        XCTAssertFalse(bridge.closedSockets.contains(where: { $0.socketID == sock2 }), "Active replacement socket must NOT be closed by stale event")
    }

    func testGovernorPreservesSlotOwnershipWhenPrimaryDropsDuringParallelDial() {
        let governor = LiveMobileSocketGovernor()
        let d1 = governor.requestDial(environmentID: "env-1", socketID: "sock-1", routeKind: .relay, demand: .homeOrExisting)
        guard case .allow(role: .home, evicted: []) = d1 else { return XCTFail("Expected allow for sock-1") }
        governor.confirmConnected(environmentID: "env-1", socketID: "sock-1")

        let d2 = governor.requestDial(environmentID: "env-1", socketID: "sock-2", routeKind: .lan, demand: .homeOrExisting, allowParallelForSameEnv: true)
        guard case .allow(role: .home, evicted: []) = d2 else { return XCTFail("Expected parallel allow for sock-2") }

        // Primary sock-1 drops BEFORE sock-2 connects -> governor must promote pending sock-2 into home slot.
        governor.releaseSocket(environmentID: "env-1", socketID: "sock-1")
        XCTAssertTrue(governor.isSlotHeld(for: "env-1"), "Slot ownership must transfer to pending parallel replacement sock-2")
        XCTAssertEqual(governor.activeSocketCount, 1)

        // sock-2 connects -> slot stays governed.
        governor.confirmConnected(environmentID: "env-1", socketID: "sock-2")
        XCTAssertTrue(governor.isSlotHeld(for: "env-1"))
        XCTAssertEqual(governor.activeSocketCount, 1)
    }

    func testOfflineSubwayDoesNotReArmHeartbeatOrWatchdogOnForegroundResume() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let sock1 = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        client.handleTotalNetworkLoss(reason: "nwpath-unsatisfied")
        await client.waitForDrainIdle()

        // Background + foreground resume while STILL offline in subway must NOT arm heartbeat/watchdog or dial.
        client.handleSceneDidEnterBackground()
        client.handleSceneDidBecomeActive()
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()

        XCTAssertFalse(client.hasConnectionHeartbeatForTesting, "Must not arm heartbeat while network is marked offline")
        XCTAssertFalse(client.hasActiveForegroundWatchdogForTesting, "Must not arm foreground watchdog while network is marked offline")
        XCTAssertEqual(bridge.inner.openedSockets.count, 1, "Must not dial while totally offline in subway")
    }

    func testCaptiveTransitionWhileBackgroundedDoesNotTriggerRoamingResetOnForeground() async throws {
        let bridge = WakeRoamingSpyBridge()
        let client = LiveGoatCoreClient(
            bridge: bridge,
            machineStore: makeStore(),
            reconnectBaseDelaySeconds: 10.0,
            reconnectMaxDelaySeconds: 30.0,
            enableNetworkMonitor: false
        )
        defer { client.handleSceneDidEnterBackground() }

        _ = try await client.loadWorkspaceSnapshot()
        let sock1 = try XCTUnwrap(bridge.inner.openedSockets.first).socketID
        bridge.markRelaySocket(sock1)
        bridge.inner.triggerWake(with: NativeChangeBatch(
            changes: [.socketStateChanged(environmentID: "env-b3-1", socketID: sock1, state: "connected", detail: nil)],
            hasMore: false
        ))
        await client.waitForDrainIdle()

        client.handleSceneDidEnterBackground()
        client.handleNetworkPathSatisfied(isExpensive: false, isCaptiveOrConstrained: true)
        await client.waitForDrainIdle()

        client.handleSceneDidBecomeActive()
        await client.waitForDrainIdle()
        await client.waitForDrainIdle()

        XCTAssertEqual(bridge.retireTunnelsCount, 0, "Captive transition while backgrounded must NOT nuke working relay tunnels on foreground")
        XCTAssertFalse(bridge.closedSockets.contains(where: { $0.socketID == sock1 }))
    }
}
