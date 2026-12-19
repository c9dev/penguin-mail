import Foundation
import Observation
import PenguinMailFFI

/// What a connection's row holds before it is saved: the address, a key
/// typed and not yet applied, and the hosted API shown.
public struct ConnectionDraft: Equatable, Sendable {
    public var address = ""
    /// A key being typed. A saved key is never read back, so this holds
    /// only what the person typed and clears once it was applied.
    public var key = ""
    public var provider: UInt32?
    public init() {}
}

/// How the Connections, Found and Used For groups reach Rust. The
/// settings window points these at its handle; tests hold the answers.
struct AIBackend {
    var connections: @MainActor () async throws -> ConnectionsData
    var usedFor: @MainActor () async throws -> UsedForData
    var found: @MainActor () async throws -> FoundData
    var test: @MainActor (String, EnteredData) async throws -> String
    var saveKey: @MainActor (String, UInt32?, String) async throws -> String
    var models: @MainActor (String, EnteredData) async throws -> ModelPickerData
    var chooseUse: @MainActor (String, UInt32) async throws -> UsedForData
    var chooseModel: @MainActor (String, String) async throws -> UsedForData
    var useFound: @MainActor (UInt32) async throws -> Void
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

    @ObservationIgnored var backend: AIBackend?
    @ObservationIgnored private(set) var closed = false

    public init() {}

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
        async let connections = try? backend.connections()
        async let usedFor = try? backend.usedFor()
        let (now, uses) = await (connections, usedFor)
        guard !closed else { return }
        if let now { self.connections = now }
        if let uses { self.usedFor = uses }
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
        if let said { lines[connection] = said }
    }

    /// Saves the key typed in a row, or removes the saved one when the
    /// field is empty, and clears the field.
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
        let answer = try? await backend.chooseUse(feature, UInt32(index))
        guard !closed, let answer else { return }
        usedFor = answer
        pickers[feature] = nil
    }

    public func chooseModel(_ feature: String, _ model: String) async {
        guard let backend, !closed else { return }
        let answer = try? await backend.chooseModel(feature, model)
        guard !closed, let answer else { return }
        usedFor = answer
    }

    /// Reads the connection's own list of models for a feature's popover.
    public func loadModels(_ feature: String) async {
        guard let backend, !closed else { return }
        let entered = entered()
        let answer = try? await backend.models(feature, entered)
        guard !closed, let answer else { return }
        pickers[feature] = answer
    }

    public func close() {
        closed = true
        backend = nil
    }
}
