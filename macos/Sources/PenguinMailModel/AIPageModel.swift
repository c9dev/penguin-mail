import Foundation
import Observation
import PenguinMailFFI

/// Settings > AI as Rust describes it: the groups, and each change handed
/// back by its key. A switch shows its new state at once and is settled by
/// what Rust answers; an answer older than the newest question is ignored,
/// as in `ProtectionModel`, and one that arrives after the window closed
/// says nothing.
@MainActor @Observable
public final class AIPageModel {
    public private(set) var page: AiPageData?
    /// The Connections, Found and Used For groups.
    public let connections = AIConnectionsModel()
    /// Web Search and MCP Servers.
    public let tools = AIToolsModel()
    /// Skills and Other AI Apps.
    public let outside = AIOutsideModel()
    /// What a language name that failed its check said, until the next
    /// change that works.
    public private(set) var languageError: String?

    /// Other was chosen and no name typed yet. Rust keeps nothing for
    /// that, so the field shows from here until a name or another
    /// language is saved.
    @ObservationIgnored private var choosingOther = false
    @ObservationIgnored private var newest = 0
    @ObservationIgnored private(set) var closed = false
    /// How the page is read and how a change is made. The settings window
    /// points them at its handle; tests hold the answers here.
    @ObservationIgnored var loader: (@MainActor () async throws -> AiPageData)?
    @ObservationIgnored var changer: (@MainActor (String, AiValue) async throws -> AiPageData)?

    public init() {}

    /// Reads the page from Rust.
    public func load() async {
        guard let loader else { return }
        newest += 1
        let ticket = newest
        guard let answer = try? await loader() else { return }
        guard !closed, ticket == newest else { return }
        page = withOther(answer)
    }

    /// `answer`, with the name field showing when Other was just chosen.
    private func withOther(_ answer: AiPageData) -> AiPageData {
        guard choosingOther, answer.language.name.isEmpty else {
            choosingOther = false
            return answer
        }
        var shown = answer
        shown.language.selected = shown.language.other
        shown.language.showsName = true
        return shown
    }

    /// A switch of any group on the page: the one entry the pane draws
    /// every switch through, so no group can be left unwired.
    public func setSwitch(_ key: String, _ on: Bool) {
        Task { await change(key, .on(on: on)) }
    }

    /// Hands a change to Rust. `true` when it took.
    @discardableResult
    public func change(_ key: String, _ value: AiValue) async -> Bool {
        guard let changer, !closed else { return false }
        if case .index(let index) = value, key == "language", let page, index == page.language.other {
            choosingOther = true
            show(key, value)
            return true
        }
        if key == "language" || key == Self.languageName { choosingOther = false }
        newest += 1
        let ticket = newest
        show(key, value)
        do {
            let answer = try await changer(key, value)
            guard !closed, ticket == newest else { return true }
            page = withOther(answer)
            if key == Self.languageName { languageError = nil }
            return true
        } catch {
            guard !closed else { return false }
            if key == Self.languageName {
                languageError = (error as? FfiError)?.reason ?? error.localizedDescription
            }
            // The page goes back to what Rust holds, which is what the
            // failed change left it as.
            if ticket == newest { await load() }
            return false
        }
    }

    /// Takes a tool back from Always Allowed, so it asks again.
    public func askAgain(_ tool: AllowedToolData) async {
        await change(Self.askAgainKey, .text(text: tool.key))
    }

    public func close() {
        closed = true
        connections.close()
        tools.close()
        outside.close()
        loader = nil
        changer = nil
    }

    public static let languageName = "language-name"
    static let askAgainKey = "ask-again"

    /// Shows a change before Rust answers: a switch on its new state, the
    /// rounds at their count, a tool gone from Always Allowed.
    private func show(_ key: String, _ value: AiValue) {
        guard var page else { return }
        switch value {
        case .on(let on):
            page.safety = Self.set(page.safety, key, on)
            page.reasoning = Self.set(page.reasoning, key, on)
            page.conversation.details = Self.set(page.conversation.details, key, on)
        case .count(let count) where key == page.conversation.rounds.key:
            page.conversation.rounds.value = min(max(count, page.conversation.rounds.min), page.conversation.rounds.max)
        case .index(let index) where key == "language":
            page.language.selected = index
            page.language.showsName = index == page.language.other
        case .text(let text) where key == Self.askAgainKey:
            page.allowed.tools.removeAll { $0.key == text }
        default:
            return
        }
        self.page = page
    }

    private static func set(_ group: PaneGroup, _ key: String, _ on: Bool) -> PaneGroup {
        var group = group
        group.rows = group.rows.map { row in
            if case .switch(let rowKey, let title, let line, _, let enabled) = row, rowKey == key {
                return .switch(key: rowKey, title: title, line: line, on: on, enabled: enabled)
            }
            return row
        }
        return group
    }
}
