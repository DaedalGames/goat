import SwiftUI

/// Where a step stands that only a person can do.
struct RemoteBrowserStep: Equatable {
    var isOpen = false
    var isCompleted = false
    /// The person has taken the step over, nothing is on its way, and the computer can hear that it is done.
    var canFinish = false
}

/// A step to do in the agent's browser tab. The thread's card hands it to the browser view that it opens.
@MainActor @Observable
public final class RemoteBrowserHandoff: Hashable {
    let tabID: String?
    private(set) var isFinishing = false
    var errorMessage: String?
    /// The browser view is on screen, so it shows what goes wrong. The thread is under it.
    @ObservationIgnored var isShown = true
    private var isSent = false
    private var isAccepted = false
    @ObservationIgnored private let readStep: @MainActor () -> RemoteBrowserStep
    /// Tells the agent to go on. Returns whether the computer accepted it. It gets this object, so that it does not keep it.
    @ObservationIgnored private let complete: @MainActor (RemoteBrowserHandoff) async -> Bool

    init(
        tabID: String?, step: @escaping @MainActor () -> RemoteBrowserStep,
        complete: @escaping @MainActor (RemoteBrowserHandoff) async -> Bool
    ) {
        self.tabID = tabID
        readStep = step
        self.complete = complete
    }

    var step: RemoteBrowserStep { readStep() }

    /// The step was completed from here. One that ended in another way leaves the view open.
    var isDone: Bool { isAccepted || (isSent && step.isCompleted) }

    /// Gives back control first: the agent cannot use the tab while this phone controls it.
    func finish(in viewModel: RemoteBrowserViewModel) async {
        guard !isFinishing, step.canFinish else { return }
        isFinishing = true
        errorMessage = nil
        defer { isFinishing = false }
        guard await viewModel.handBackControl() else {
            // The controls above show an error of their own.
            if viewModel.errorMessage == nil { errorMessage = RemoteBrowserL10n.string(.releaseFailed) }
            return
        }
        // Someone can have answered it on another device in the meantime.
        guard step.canFinish else { return }
        isSent = true
        isAccepted = await complete(self)
        isSent = false
    }

    nonisolated public static func == (lhs: RemoteBrowserHandoff, rhs: RemoteBrowserHandoff) -> Bool { lhs === rhs }
    nonisolated public func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
}

extension RemoteBrowserViewModel {
    /// Returns whether this phone holds no control any more. A request for control that is on its way counts, and so does an
    /// earlier release that the computer has not confirmed.
    func handBackControl() async -> Bool {
        guard isInControl || isControlBusy || activeLease != nil || !pendingReleases.isEmpty else { return true }
        return await releaseControl()
    }
}

/// Under the browser view while a step is open: tells the agent to go on, then leaves.
struct RemoteBrowserHandoffBar: View {
    @Environment(\.goatPalette) private var palette
    @Environment(\.locale) private var locale
    let handoff: RemoteBrowserHandoff
    let viewModel: RemoteBrowserViewModel
    let onLeave: () -> Void
    /// The person has been on the tab of the step. Another one can come up when it closes, as after a sign-in.
    @State private var wasOnTab = false

    var body: some View {
        let step = handoff.step
        VStack(spacing: 8) {
            if step.isOpen {
                if let message = handoff.errorMessage {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(palette.danger.color)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                GoatPrimaryButton(
                    RemoteBrowserL10n.string(.stepDone, locale: GoatL10n.effectiveTypographyLocale(environmentLocale: locale)),
                    isFullWidth: true, isDisabled: handoff.isFinishing || !step.canFinish || !wasOnTab
                ) {
                    Task { await handoff.finish(in: viewModel) }
                }
                .accessibilityIdentifier("remote-browser-step-done")
            }
        }
        .padding(.horizontal, 12)
        .padding(.bottom, step.isOpen ? 10 : 0)
        .onChange(of: viewModel.loadState == .live && (handoff.tabID == nil || viewModel.activeTabId == handoff.tabID), initial: true) { _, isOnTab in
            if isOnTab { wasOnTab = true }
        }
        .onChange(of: handoff.isDone) { _, isDone in
            if isDone { onLeave() }
        }
        .onChange(of: handoff.errorMessage) { _, message in
            if let message { AccessibilityNotification.Announcement(message).post() }
        }
        .onAppear { handoff.isShown = true }
        .onDisappear { handoff.isShown = false }
    }
}
