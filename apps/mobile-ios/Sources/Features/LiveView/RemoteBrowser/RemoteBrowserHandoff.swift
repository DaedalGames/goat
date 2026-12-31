import SwiftUI

/// Where a step stands that only a person can do.
struct RemoteBrowserStep: Equatable {
    var isOpen = false
    var isBusy = false
    /// The person has taken the step over, and the computer can hear that it is done.
    var canFinish = false
}

/// A step to do in the agent's browser tab. The thread's card hands it to the browser view that it opens.
@MainActor @Observable
public final class RemoteBrowserHandoff: Hashable {
    let tabID: String?
    private let readStep: () -> RemoteBrowserStep
    /// Tells the agent to go on. Returns whether the computer accepted it.
    @ObservationIgnored var complete: () async -> Bool = { false }
    /// The browser view is on screen, so it shows what goes wrong. The thread is under it.
    @ObservationIgnored var isShown = true
    var errorMessage: String?

    init(tabID: String?, step: @escaping () -> RemoteBrowserStep) {
        self.tabID = tabID
        readStep = step
    }

    var step: RemoteBrowserStep { readStep() }

    nonisolated public static func == (lhs: RemoteBrowserHandoff, rhs: RemoteBrowserHandoff) -> Bool { lhs === rhs }
    nonisolated public func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
}

/// Under the browser view while a step is open: tells the agent to go on, then leaves.
struct RemoteBrowserHandoffBar: View {
    @Environment(\.goatPalette) private var palette
    @Environment(\.locale) private var locale
    let handoff: RemoteBrowserHandoff
    let viewModel: RemoteBrowserViewModel
    let onLeave: () -> Void
    @State private var isFinishing = false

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
                    isFullWidth: true, isDisabled: isFinishing || step.isBusy || !step.canFinish
                ) { finish() }
                .accessibilityIdentifier("remote-browser-step-done")
            }
        }
        .padding(.horizontal, 12)
        .padding(.bottom, step.isOpen ? 10 : 0)
        .onChange(of: step.isOpen) { _, isOpen in
            if isFinishing, !isOpen { onLeave() }
        }
        .onDisappear { handoff.isShown = false }
    }

    private func finish() {
        isFinishing = true
        handoff.errorMessage = nil
        Task {
            // The agent cannot use the tab while this phone controls it.
            if viewModel.hasControlLease { _ = await viewModel.releaseControl() }
            if await !handoff.complete() { isFinishing = false }
        }
    }
}
