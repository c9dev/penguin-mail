import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Web Search and MCP Servers, with the answers held in the backend so no
/// test reaches a keyring, a search engine or a server.
@Suite(.serialized, .takesTurns) @MainActor
struct AIToolsGroupsTests {
    func web(selected: UInt32, brave: Bool = false, searxng: Bool = false, keenable: Bool = false) -> WebData {
        WebData(
            title: "Web Search", description: "", engineTitle: "Engine", engines: ["Off", "Brave", "SearXNG", "Keenable"],
            selected: selected, brave: WebKeyData(key: "brave", title: "Brave Key", saved: false),
            searxng: AddressFieldData(title: "SearXNG Address", value: "http://localhost:8080"),
            keenable: WebKeyData(key: "keenable", title: "Keenable Key", saved: false), testTitle: "Test Search",
            testLine: "Not tested", testLabel: "Test", searching: "Searching…",
            shows: WebShowsData(brave: brave, searxng: searxng, keenable: keenable, test: selected != 0))
    }

    func server(_ name: String, status: String = "Not started") -> McpRowData {
        McpRowData(
            name: name, summary: "https://files.example/mcp", status: status, enabled: true, useName: "Use \(name)",
            editLabel: "Edit", editName: "Edit \(name)", removeLabel: "Remove", removeName: "Remove \(name)")
    }

    func page(_ rows: [McpRowData]) -> McpData {
        McpData(title: "MCP Servers", countLine: "\(rows.count) servers", aboutTitle: "About", aboutLine: "", addLabel: "Add Server", rows: rows)
    }

    func editor(name: String, tokenSaved: Bool) -> McpEditorData {
        McpEditorData(
            title: name.isEmpty ? "Add MCP Server" : "Edit MCP Server", saveLabel: "Save", cancelLabel: "Cancel",
            description: "", nameTitle: "Name", kindTitle: "Kind", kinds: ["Command", "URL"], commandTitle: "Command",
            urlTitle: "Address", tokenTitle: "Token", testTitle: "Test Server", testLabel: "Test", connecting: "Connecting…",
            values: McpValuesData(name: name, kind: .url, commandLine: "", url: "https://files.example/mcp", tokenSaved: tokenSaved))
    }

    final class Script {
        var engine: UInt32 = 0
        var statuses = ["Not started"]
        var reads = 0
        var saved: [(String?, McpInputData)] = []
        var refuse: String?
        var testHold: CheckedContinuation<Void, Never>?
        var holdTest = false
    }

    func model(_ script: Script, tokenSaved: Bool = true) -> AIToolsModel {
        let model = AIToolsModel()
        model.backend = AIToolsBackend(
            web: { self.web(selected: script.engine, brave: script.engine == 1, searxng: script.engine == 2, keenable: script.engine == 3) },
            chooseEngine: { index in
                script.engine = index
                return self.web(selected: index, brave: index == 1, searxng: index == 2, keenable: index == 3)
            },
            setSearxng: { _ in self.web(selected: script.engine, searxng: true) },
            saveWebKey: { _, text in text.isEmpty ? "Removed the key" : "Saved in the keyring" },
            testSearch: { address in "Found 3 results from \(address)" },
            mcp: {
                let at = min(script.reads, script.statuses.count - 1)
                script.reads += 1
                return self.page([self.server("files", status: script.statuses[at])])
            },
            editor: { name in self.editor(name: name ?? "", tokenSaved: tokenSaved && name != nil) },
            save: { was, input in
                script.saved.append((was, input))
                if let refuse = script.refuse { throw FfiError.Failed(reason: refuse) }
                return self.page([self.server(input.name)])
            },
            remove: { _ in
                if let refuse = script.refuse { throw FfiError.Failed(reason: refuse) }
                return self.page([])
            },
            enable: { _, _ in self.page([self.server("files")]) },
            test: { _, _ in
                if script.holdTest { await withCheckedContinuation { script.testHold = $0 } }
                return "Connected, 4 tools"
            })
        return model
    }

    @Test func aServerThatCannotBeRemovedStaysAndSaysWhy() async throws {
        let script = Script()
        let model = model(script)
        await model.load()
        script.refuse = "Could not remove files: the keychain refused"
        await model.remove("files")
        #expect(model.mcp?.rows.count == 1)
        #expect(model.removeProblem == "Could not remove files: the keychain refused")
        script.refuse = nil
        await model.remove("files")
        #expect(model.mcp?.rows.isEmpty == true)
        #expect(model.removeProblem == nil)
    }

    @Test func eachEngineShowsItsOwnFields() async throws {
        let script = Script()
        let model = model(script)
        await model.load()
        #expect(model.web?.shows.test == false, "Off has nothing to test")
        #expect(model.web?.shows.brave == false && model.web?.shows.searxng == false)
        await model.chooseEngine(1)
        #expect(model.web?.shows == WebShowsData(brave: true, searxng: false, keenable: false, test: true))
        await model.chooseEngine(2)
        #expect(model.web?.shows == WebShowsData(brave: false, searxng: true, keenable: false, test: true))
        await model.chooseEngine(3)
        #expect(model.web?.shows == WebShowsData(brave: false, searxng: false, keenable: true, test: true))
    }

    @Test func theRealEnginesShowOnlyTheirOwnFields() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        await settings.load(.ai)
        let tools = settings.ai.tools
        let engines = try #require(tools.web?.engines.count)
        #expect(engines >= 3)
        var sawAddress = false
        for index in 0..<engines {
            await tools.chooseEngine(index)
            let shows = try #require(tools.web?.shows)
            let fields = [shows.brave, shows.searxng, shows.keenable].filter { $0 }.count
            #expect(fields <= 1, "never more than the engine's own field: \(shows)")
            sawAddress = sawAddress || shows.searxng
        }
        #expect(sawAddress)
    }

    @Test func theSearchTestShowsItsLine() async throws {
        let script = Script()
        let model = model(script)
        await model.load()
        await model.chooseEngine(2)
        model.searxngAddress = "http://127.0.0.1:8888"
        await model.testSearch()
        #expect(model.searchLine == "Found 3 results from http://127.0.0.1:8888", "the address as typed")
        #expect(!model.searching)
        await model.chooseEngine(1)
        #expect(model.searchLine == nil, "a new engine forgets the old line")
    }

    @Test func aBadServerNameDisablesSaveAndSaysWhy() async throws {
        let script = Script()
        script.refuse = "A server name is letters, numbers and dashes."
        let model = model(script, tokenSaved: false)
        await model.openSheet(editing: nil)
        let sheet = try #require(model.sheet)
        #expect(sheet.saveBlocked, "no name yet")
        sheet.name = "my server!"
        #expect(!sheet.saveBlocked)
        await sheet.save()
        #expect(sheet.problem == "A server name is letters, numbers and dashes.")
        #expect(sheet.saveBlocked, "held back while it is the entry Rust refused")
        sheet.name = "my-server"
        #expect(!sheet.saveBlocked)
        script.refuse = nil
        await sheet.save()
        #expect(model.sheet == nil, "a save that works closes the sheet")
        #expect(model.mcp?.rows.map(\.name) == ["my-server"])
    }

    @Test func editingARenamedServerKeepsItsToken() async throws {
        let script = Script()
        let model = model(script)
        await model.openSheet(editing: "files")
        let sheet = try #require(model.sheet)
        #expect(sheet.tokenSaved)
        sheet.name = "documents"
        #expect(sheet.input().token == .keep, "untouched, the saved token stays and a rename carries it")
        await sheet.save()
        #expect(script.saved.count == 1)
        #expect(script.saved[0].0 == "files")
        #expect(script.saved[0].1.name == "documents")
        #expect(script.saved[0].1.token == .keep)
        await model.openSheet(editing: "files")
        let again = try #require(model.sheet)
        again.token = "new-token"
        #expect(again.input().token == .set(text: "new-token"))
        again.removeToken()
        #expect(again.input().token == .set(text: ""), "an empty typed token removes the saved one")
        #expect(!again.tokenSaved)
    }

    @Test func aStrayKeystrokeInTheTokenFieldDoesNotRemoveTheSavedToken() async throws {
        let script = Script()
        let model = model(script)
        await model.openSheet(editing: "files")
        let sheet = try #require(model.sheet)
        sheet.token = "x"
        sheet.token = ""
        #expect(sheet.input().token == .keep, "typed and deleted again is not a removal")
        sheet.removeToken()
        #expect(sheet.input().token == .set(text: ""), "only Remove takes the saved token out")
    }

    @Test func aSheetClosedBeforeTheTestAnswersSaysNothing() async throws {
        let script = Script()
        script.holdTest = true
        let model = model(script)
        await model.openSheet(editing: "files")
        let sheet = try #require(model.sheet)
        let testing = Task { await sheet.test() }
        while script.testHold == nil { try await Task.sleep(for: .milliseconds(2)) }
        #expect(sheet.testing)
        model.closeSheet()
        script.testHold?.resume()
        await testing.value
        #expect(sheet.testLine == nil)
    }

    @Test func theStatusLineRefreshes() async throws {
        let script = Script()
        script.statuses = ["Starting…", "Starting…", "Connected, 4 tools"]
        let model = model(script)
        await model.load()
        #expect(model.mcp?.rows[0].status == "Starting…")
        model.startRefreshing(every: .milliseconds(10))
        let limit = ContinuousClock.now + .seconds(20)
        while model.mcp?.rows[0].status != "Connected, 4 tools", ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(model.mcp?.rows[0].status == "Connected, 4 tools")
        model.stopRefreshing()
        let reads = script.reads
        try await Task.sleep(for: .milliseconds(80))
        #expect(script.reads == reads, "it stops when the page goes")
    }
}
