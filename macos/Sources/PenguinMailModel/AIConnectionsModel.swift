import Foundation
import Observation
import PenguinMailFFI

/// What a connection's row holds before it is saved: the address, a key
/// typed and not yet applied, and the hosted API shown.
/// The keys of the two settings a connection row saves.
enum AIKeys {
    static let serverAddress = "server-address"
    static let apiProvider = "api-provider"
}

public struct ConnectionDraft: Equatable, Sendable {
    public var address = ""
    /// A key being typed. A saved key is never read back, so this holds
    /// only what the person typed and clears once it was applied.
    public var key = ""
    public var provider: UInt32?
    /// Whether the person has typed in the address, so that clearing it
    /// is a change and an untouched field is not.
    public var addressEdited = false
    public init() {}
}

/// How the Connections, Found and Used For groups reach Rust. The
/// settings window points these at its handle; tests hold the answers.
struct AIBackend {
    var connections: @MainActor () async throws -> ConnectionsData
    var usedFor: @MainActor () async throws -> UsedForData
    var found: @MainActor () async throws -> FoundData
    var test: @MainActor (String, EnteredData) async throws -> TestedData
    var saveKey: @MainActor (String, UInt32?, String) async throws -> String
    var models: @MainActor (String, EnteredData) async throws -> ModelPickerData
    var chooseUse: @MainActor (String, UInt32) async throws -> UsedForData
    var chooseModel: @MainActor (String, String) async throws -> UsedForData
    var useFound: @MainActor (UInt32) async throws -> Void
    /// Saves one setting by its key, as the AI page's own switches do.
    var change: @MainActor (String, AiValue) async throws -> Void
}

/// Settings > AI > Connections, Found and Used For. Every word and
/// decision is Rust's: this keeps what is typed, one Test at a time per
/// row, and drops an answer that arrives after the window closed.
@MainActor @Observable
public final class AIConnectionsModel {
    public private(set) var connections: ConnectionsData?
    public private(set) var usedFor: UsedForData?
    public private(set) var found: FoundData?
    public private(set) var looking = false
    /// What each row has typed in it, by connection key.
    public var drafts: [String: ConnectionDraft] = [:]
    /// What a row's last Test or Apply said, by connection key.
    public private(set) var lines: [String: String] = [:]
    /// The connections with a Test running.
    public private(set) var testing: Set<String> = []
    /// The model list each Used For row's popover shows, by feature.
    public private(set) var pickers: [String: ModelPickerData] = [:]

    /// Counts the reads and changes of the Used For group and of each
    /// feature's model list, so an answer that comes back after a newer
    /// one was asked for is dropped.
    @ObservationIgnored private var usedForTicket = 0
    @ObservationIgnored private var pickerTickets: [String: Int] = [:]
    @ObservationIgnored var backend: AIBackend?
    @ObservationIgnored private(set) var closed = false

    public init() {}

    /// The Found group's title and its looking line: Rust's answer to the
    /// look when it is here, and until then the words that came with the
    /// connections, so the group is never untitled.
    public var foundTitle: String { found?.title ?? connections?.foundTitle ?? "" }
    public var foundLooking: String { found?.looking ?? connections?.foundLooking ?? "" }

    public func draft(_ connection: String) -> ConnectionDraft {
        drafts[connection] ?? ConnectionDraft()
    }

    /// What the sheet shows, which Test and the model list use over what
    /// was saved.
    func entered() -> EnteredData {
        EnteredData(
            baseUrl: draft("local").address, localKey: draft("local").key,
            anthropicKey: draft("anthropic").key, apiProvider: draft("api").provider,
            apiKey: draft("api").key)
    }

    public func load() async {
        guard let backend, !closed else { return }
        usedForTicket += 1
        let mine = usedForTicket
        async let connections = try? backend.connections()
        async let usedFor = try? backend.usedFor()
        let (now, uses) = await (connections, usedFor)
        guard !closed else { return }
        if let now { self.connections = now }
        if let uses, mine == usedForTicket { self.usedFor = uses }
    }

    /// Looks for local servers, coding tools and keys on this computer.
    public func look() async {
        guard let backend, !closed, !looking else { return }
        looking = true
        let answer = try? await backend.found()
        guard !closed else { return }
        looking = false
        if let answer { found = answer }
    }

    /// Sets up what was found and puts the assistant on it.
    public func use(found index: Int) async {
        guard let backend, !closed else { return }
        guard (try? await backend.useFound(UInt32(index))) != nil, !closed else { return }
        // The row shows the address that was just set up, not one typed before.
        clearAddress("local")
        await load()
    }

    /// Tests a connection with what its row shows. One Test at a time per
    /// row: pressing it again while it runs does nothing.
    public func test(_ connection: String) async {
        guard let backend, !closed, testing.insert(connection).inserted else { return }
        let entered = entered()
        let said = try? await backend.test(connection, entered)
        guard !closed else { return }
        testing.remove(connection)
        guard let said else { return }
        lines[connection] = said.words
        guard said.answered, connection == "local" else { return }
        if let kept = await keepLocal(entered) { lines[connection] = "\(said.words)\n\(kept)" }
    }

    /// Saves the local server's address and key, now that it answered
    /// `asked`, and answers what saving the key said. Fields changed since
    /// then have not been tried. A blank field is left alone: saving one
    /// would remove what is saved.
    private func keepLocal(_ asked: EnteredData) async -> String? {
        let now = entered()
        guard now.baseUrl == asked.baseUrl, now.localKey == asked.localKey else { return nil }
        if !blank(now.baseUrl) { await commitAddress("local") }
        guard !blank(now.localKey), draft("local").key == asked.localKey else { return nil }
        await apply(key: "local")
        return lines["local"]
    }

    private func blank(_ text: String) -> Bool {
        text.allSatisfy(\.isWhitespace)
    }

    private func clearAddress(_ connection: String) {
        drafts[connection]?.addressEdited = false
        drafts[connection]?.address = ""
    }

    /// Saves the key typed in a row, or removes the saved one when the
    /// field is empty, and clears the field.
    /// Keeps what is typed in a row's address; nothing is saved until the
    /// person commits it.
    public func typeAddress(_ text: String, for connection: String) {
        var draft = draft(connection)
        draft.address = text
        draft.addressEdited = true
        drafts[connection] = draft
    }

    /// Saves the typed address (Rust trims it) and shows the row from what
    /// was saved again. An address nobody typed in is not sent.
    public func commitAddress(_ connection: String) async {
        guard let backend, !closed, draft(connection).addressEdited else { return }
        let text = draft(connection).address
        guard (try? await backend.change(AIKeys.serverAddress, .text(text: text))) != nil, !closed else { return }
        clearAddress(connection)
        await load()
    }

    /// Saves the hosted provider the person picked, so that a key saved
    /// next belongs to the provider the assistant will use.
    public func chooseProvider(_ connection: String, _ index: Int) async {
        guard let backend, !closed else { return }
        var draft = draft(connection)
        draft.provider = UInt32(index)
        drafts[connection] = draft
        guard (try? await backend.change(AIKeys.apiProvider, .index(index: UInt32(index)))) != nil, !closed else { return }
        if let now = try? await backend.connections(), !closed { connections = now }
    }

    public func apply(key connection: String) async {
        guard let backend, !closed else { return }
        let typed = draft(connection)
        let said = try? await backend.saveKey(connection, typed.provider, typed.key)
        guard !closed, let said else { return }
        drafts[connection]?.key = ""
        lines[connection] = said
        if let now = try? await backend.connections(), !closed { connections = now }
    }

    public func chooseUse(_ feature: String, _ index: Int) async {
        guard let backend, !closed else { return }
        usedForTicket += 1
        let mine = usedForTicket
        let answer = try? await backend.chooseUse(feature, UInt32(index))
        guard !closed, mine == usedForTicket, let answer else { return }
        usedFor = answer
        pickers[feature] = nil
    }

    public func chooseModel(_ feature: String, _ model: String) async {
        guard let backend, !closed else { return }
        usedForTicket += 1
        let mine = usedForTicket
        let answer = try? await backend.chooseModel(feature, model)
        guard !closed, mine == usedForTicket, let answer else { return }
        usedFor = answer
    }

    /// Reads the connection's own list of models for a feature's popover.
    public func loadModels(_ feature: String) async {
        guard let backend, !closed else { return }
        let entered = entered()
        pickerTickets[feature, default: 0] += 1
        let mine = pickerTickets[feature]
        let answer = try? await backend.models(feature, entered)
        guard !closed, mine == pickerTickets[feature], let answer else { return }
        pickers[feature] = answer
        if answer.answered, answer.connection == "local" { _ = await keepLocal(entered) }
    }

    public func close() {
        closed = true
        backend = nil
    }
}
