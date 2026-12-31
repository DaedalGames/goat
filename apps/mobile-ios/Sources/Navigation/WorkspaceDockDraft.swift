import Foundation
import Observation

/// What is typed in the field of the dock. The words stay in the dock until the screen it opens takes them, so nothing is lost when the
/// person comes back from the list of projects or the chat does not load.
@MainActor
@Observable
final class WorkspaceDockDraft {
    struct Message: Equatable {
        let tab: WorkspaceTab
        let text: String
        /// False only fills the composer of the screen, where files and the model are chosen.
        let sends: Bool
    }

    static let shared = WorkspaceDockDraft()
    /// How long a screen that is still loading may take before the message waits there for the person.
    static let sendLimit: Duration = .seconds(10)
    private static let defaultsKey = "workspace-dock-drafts"

    private(set) var pending: Message?
    /// The keyboard is up for the field of the dock and not for a field of the tab.
    var isFocused = false
    private var texts: [String: String] {
        didSet { defaults.set(texts, forKey: Self.defaultsKey) }
    }
    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        texts = defaults.dictionary(forKey: Self.defaultsKey) as? [String: String] ?? [:]
    }

    subscript(tab: WorkspaceTab) -> String {
        get { texts[tab.rawValue] ?? "" }
        set { texts[tab.rawValue] = newValue.isEmpty ? nil : newValue }
    }

    func hand(_ tab: WorkspaceTab, sends: Bool) {
        let text = self[tab].trimmingCharacters(in: .whitespacesAndNewlines)
        pending = text.isEmpty ? nil : Message(tab: tab, text: text, sends: sends)
    }

    func take(for tab: WorkspaceTab) -> Message? {
        guard let message = pending, message.tab == tab else { return nil }
        pending = nil
        self[tab] = ""
        return message
    }

    /// The person is back at the tabs and no screen took the message.
    func keep() { pending = nil }

    /// True once [ready] holds. False when the screen went away, the words changed or it took too long.
    static func waits(until ready: () -> Bool, while unchanged: () -> Bool) async -> Bool {
        let deadline = ContinuousClock.now + sendLimit
        while !ready() {
            guard unchanged(), ContinuousClock.now < deadline, (try? await Task.sleep(for: .milliseconds(50))) != nil else { return false }
        }
        return unchanged()
    }
}

extension NewTaskDraftViewModel {
    /// The first message of a thread typed in the dock.
    func takeDockMessage(from dock: WorkspaceDockDraft = .shared) async {
        guard text.isEmpty, let message = dock.take(for: .threads) else { return }
        text = message.text
        guard message.sends, await WorkspaceDockDraft.waits(until: { canSend }, while: { text == message.text }) else { return }
        await send()
    }
}

extension GoatBotFullViewModel {
    /// A message to GOAT typed in the dock. It is only sent by itself when nothing else waits in this chat: words left here before would go
    /// with it, and with an open approval it could read as the answer.
    func takeDockMessage(from dock: WorkspaceDockDraft = .shared) async {
        while dock.pending?.tab == .bots, !isChatSettled {
            guard (try? await Task.sleep(for: .milliseconds(50))) != nil else { return }
        }
        guard let message = dock.take(for: .bots) else { return }
        guard !hasDraft, composerQuote == nil, queuedEdit == nil else {
            composerText = [composerText, message.text].filter { !$0.isEmpty }.joined(separator: "\n")
            return
        }
        composerText = message.text
        guard message.sends, await WorkspaceDockDraft.waits(until: { canSubmit }, while: { composerText == message.text }), approvals.isEmpty else { return }
        sendWithComposerTriggers()
    }
}
