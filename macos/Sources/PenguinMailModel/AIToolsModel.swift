import Foundation
import Observation
import PenguinMailFFI

/// How Web Search and MCP Servers reach Rust. The settings window points
/// these at its handle; tests hold the answers.
struct AIToolsBackend {
    var web: @MainActor () async throws -> WebData
    var chooseEngine: @MainActor (UInt32) async throws -> WebData
    var setSearxng: @MainActor (String) async throws -> WebData
    var saveWebKey: @MainActor (String, String) async throws -> String
    var testSearch: @MainActor (String) async throws -> String
    var mcp: @MainActor () async throws -> McpData
    var editor: @MainActor (String?) async throws -> McpEditorData
    var save: @MainActor (String?, McpInputData) async throws -> McpData
    var remove: @MainActor (String) async throws -> McpData
    var enable: @MainActor (String, Bool) async throws -> McpData
    var test: @MainActor (String?, McpInputData) async throws -> String
}

/// Settings > AI > Web Search and MCP Servers. The words and the rules are
/// Rust's; this keeps what is typed, the line a Test ended in, and the
/// status lines up to date while the page is open.
@MainActor @Observable
public final class AIToolsModel {
    public private(set) var web: WebData?
    public private(set) var mcp: McpData?
    /// What the search Test said, until the next change.
    public private(set) var searchLine: String?
    public private(set) var searching = false
    /// What a key line said after Save, by key field.
    public private(set) var keyLines: [String: String] = [:]
    /// Keys being typed, by key field. A saved key is never read back.
    public var typedKeys: [String: String] = [:]
    public var searxngAddress = ""
    /// The Add or Edit sheet, while one is open.
    public private(set) var sheet: McpSheetModel?
    /// Why the last server asked for could not be removed.
    public private(set) var removeProblem: String?
    /// The server waiting on Delete's question.
    public var removing: McpRowData?

    @ObservationIgnored var backend: AIToolsBackend?
    @ObservationIgnored private(set) var closed = false
    @ObservationIgnored private var refresher: Task<Void, Never>?

    public init() {}

    public func load() async {
        guard let backend, !closed else { return }
        async let web = try? backend.web()
        async let mcp = try? backend.mcp()
        let (w, m) = await (web, mcp)
        guard !closed else { return }
        if let w { show(web: w) }
        if let m { self.mcp = m }
    }

    private func show(web data: WebData) {
        web = data
        searxngAddress = data.searxng.value
    }

    // MARK: Web Search

    public func chooseEngine(_ index: Int) async {
        guard let backend, !closed else { return }
        searchLine = nil
        guard let answer = try? await backend.chooseEngine(UInt32(index)), !closed else { return }
        show(web: answer)
    }

    public func setSearxng() async {
        guard let backend, !closed else { return }
        searchLine = nil
        guard let answer = try? await backend.setSearxng(searxngAddress), !closed else { return }
        web = answer
    }

    /// Saves a typed key, or removes the saved one when the field is
    /// empty, and clears the field.
    public func saveKey(_ key: String) async {
        guard let backend, !closed else { return }
        let text = typedKeys[key] ?? ""
        guard let said = try? await backend.saveWebKey(key, text), !closed else { return }
        typedKeys[key] = ""
        keyLines[key] = said
        if let answer = try? await backend.web(), !closed { show(web: answer) }
    }

    /// Asks the engine as it is shown, whatever was typed in the address.
    public func testSearch() async {
        guard let backend, !closed, !searching else { return }
        searching = true
        let said = try? await backend.testSearch(searxngAddress)
        guard !closed else { return }
        searching = false
        if let said { searchLine = said }
    }

    // MARK: MCP Servers

    public func enable(_ name: String, _ on: Bool) async {
        guard let backend, !closed else { return }
        guard let answer = try? await backend.enable(name, on), !closed else { return }
        mcp = answer
    }

    public func remove(_ name: String) async {
        guard let backend, !closed else { return }
        removing = nil
        removeProblem = nil
        do {
            let answer = try await backend.remove(name)
            guard !closed else { return }
            mcp = answer
        } catch {
            guard !closed else { return }
            removeProblem = (error as? FfiError)?.reason ?? error.localizedDescription
        }
    }

    /// Opens the sheet to add a server, or to edit `name`.
    public func openSheet(editing name: String?) async {
        guard let backend, !closed, sheet == nil else { return }
        guard let editor = try? await backend.editor(name), !closed, sheet == nil else { return }
        let opened = McpSheetModel(editor: editor, was: name)
        opened.backend = backend
        opened.saved = { [weak self] page in
            self?.mcp = page
            self?.closeSheet()
        }
        sheet = opened
    }

    public func closeSheet() {
        sheet?.close()
        sheet = nil
    }

    /// Reads the servers' status lines again every `interval` while the
    /// page is open: a server starts or fails after the page was drawn.
    public func startRefreshing(every interval: Duration = .seconds(2)) {
        refresher?.cancel()
        refresher = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: interval)
                guard let self, !Task.isCancelled, !closed, let backend else { return }
                if let answer = try? await backend.mcp(), !closed, !Task.isCancelled { mcp = answer }
            }
        }
    }

    public func stopRefreshing() {
        refresher?.cancel()
        refresher = nil
    }

    public func close() {
        closed = true
        stopRefreshing()
        closeSheet()
        backend = nil
    }
}

/// The Add and Edit sheet of an MCP server. Save is held back, with
/// Rust's reason shown, for as long as the entry is the one Rust refused.
@MainActor @Observable
public final class McpSheetModel {
    public let editor: McpEditorData
    /// The name the server had when the sheet opened, or nil for a new one.
    public let was: String?
    public var name: String
    public var kind: McpKindData
    public var commandLine: String
    public var url: String
    /// A token being typed. Left untouched, the saved one stays, and a
    /// rename carries it along.
    public var token = ""
    /// Whether the saved token goes when this is saved.
    public private(set) var removesToken = false
    public private(set) var testLine: String?
    public private(set) var testing = false
    /// What Rust said about the entry it refused.
    public private(set) var problem: String?
    @ObservationIgnored private var refused: McpInputData?
    @ObservationIgnored var backend: AIToolsBackend?
    @ObservationIgnored var saved: (@MainActor (McpData) -> Void)?
    @ObservationIgnored private var closed = false

    init(editor: McpEditorData, was: String?) {
        self.editor = editor
        self.was = was
        name = editor.values.name
        kind = editor.values.kind
        commandLine = editor.values.commandLine
        url = editor.values.url
    }

    public var tokenSaved: Bool { editor.values.tokenSaved && !removesToken }

    /// Takes the saved token out when this is saved.
    public func removeToken() {
        removesToken = true
        token = ""
    }

    func input() -> McpInputData {
        let kept: McpTokenData = removesToken || !token.isEmpty ? .set(text: token) : .keep
        return McpInputData(name: name, kind: kind, commandLine: commandLine, url: url, token: kept)
    }

    /// Whether Save is held back: the entry is empty of a name, or it is
    /// the one Rust just refused.
    public var saveBlocked: Bool {
        name.trimmingCharacters(in: .whitespaces).isEmpty || refused == input()
    }

    public func save() async {
        guard let backend, !closed, !saveBlocked else { return }
        let sent = input()
        do {
            let page = try await backend.save(was, sent)
            guard !closed else { return }
            saved?(page)
        } catch {
            guard !closed else { return }
            refused = sent
            problem = (error as? FfiError)?.reason ?? error.localizedDescription
        }
    }

    public func test() async {
        guard let backend, !closed, !testing else { return }
        testing = true
        let said = try? await backend.test(was, input())
        guard !closed else { return }
        testing = false
        if let said { testLine = said }
    }

    func close() {
        closed = true
        backend = nil
        saved = nil
    }
}
