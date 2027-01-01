import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Connections, Found and Used For. The answers are held in the model's
/// backend, so no test reaches a keyring or a provider.
@Suite(.serialized, .takesTurns) @MainActor
struct AIConnectionsTests {
    func row(_ key: String, saved: Bool = false) -> ConnectionRowData {
        ConnectionRowData(
            key: key, label: key, subtitle: "", address: key == "local" ? AddressFieldData(title: "Address", value: "http://localhost:1234/v1") : nil,
            keyField: KeyFieldData(title: "Key", saved: saved), provider: nil, testTitle: "Test \(key)", testLabel: "Test")
    }

    func connections(saved: Bool = false) -> ConnectionsData {
        ConnectionsData(
            title: "Connections", description: "", foundTitle: "Found on This Computer",
            foundLooking: "Looking for local servers…", rows: [row("local", saved: saved), row("anthropic"), row("api")])
    }

    func used(selected: UInt32 = 0, model: String = "a-model") -> UsedForData {
        UsedForData(
            title: "Used For", description: "",
            rows: [
                UseRowData(
                    key: "assistant", title: "Assistant", description: "", connectionTitle: "Connection",
                    connections: ["Off", "Local Server", "Anthropic"], selected: selected, modelTitle: "Model", model: model,
                    showsModel: true, pickerTitle: "Choose a Model", searchTitle: "Search models")
            ])
    }

    /// A backend that answers from `state` and records what it was asked.
    final class Script {
        var tested: [(String, EnteredData)] = []
        var saved: [(String, UInt32?, String)] = []
        var used = [UInt32]()
        var asked: [String] = []
        var changes: [String] = []
        var saved_ = false
        var uses: UsedForData
        var hold: CheckedContinuation<Void, Never>?
        var holdTests = false
        var answers = true
        init(uses: UsedForData) { self.uses = uses }
    }

    func model(_ script: Script, connections: @escaping () -> ConnectionsData) -> AIConnectionsModel {
        let model = AIConnectionsModel()
        model.backend = AIBackend(
            connections: { script.asked.append("connections"); return connections() },
            usedFor: { script.asked.append("usedFor"); return script.uses },
            found: {
                FoundData(
                    title: "Found", looking: "Looking…", nothingTitle: "Nothing Found", nothingLine: "",
                    rows: [FoundRowData(label: "Local server", subtitle: "http://localhost:1234", usable: true, useLabel: "Use", useName: "Use Local server")])
            },
            test: { connection, entered in
                script.tested.append((connection, entered))
                if script.holdTests { await withCheckedContinuation { script.hold = $0 } }
                return TestedData(
                    words: script.answers ? "Connected, 2 models available" : "No answer", answered: script.answers)
            },
            saveKey: { connection, provider, text in
                script.saved.append((connection, provider, text))
                script.saved_ = !text.isEmpty
                return text.isEmpty ? "Removed the key" : "Saved in the keyring"
            },
            models: { feature, entered in
                script.asked.append("models:\(feature):\(entered.baseUrl)")
                return ModelPickerData(
                    answered: true, connection: "local",
                    rows: [PickRowData(id: "a-model", name: "A Model", alias: false, chosen: true, subtitle: nil)],
                    note: nil, searchable: true)
            },
            chooseUse: { feature, index in
                script.asked.append("use:\(feature):\(index)")
                script.uses = self.used(selected: index)
                return script.uses
            },
            chooseModel: { feature, name in
                script.asked.append("model:\(feature):\(name)")
                script.uses = self.used(model: name)
                return script.uses
            },
            useFound: { index in
                script.used.append(index)
                script.uses = self.used(selected: 1)
            },
            change: { key, value in
                switch value {
                case .text(let text): script.changes.append("\(key)=\(text)")
                case .index(let index): script.changes.append("\(key)=\(index)")
                case .on(let on): script.changes.append("\(key)=\(on)")
                case .count(let count): script.changes.append("\(key)=\(count)")
                }
            })
        return model
    }

    @Test func testingUsesTheTypedAddress() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        model.drafts["local"] = {
            var draft = ConnectionDraft()
            draft.address = "http://127.0.0.1:9999/v1"
            return draft
        }()
        await model.test("local")
        #expect(script.tested.count == 1)
        #expect(script.tested[0].0 == "local")
        #expect(script.tested[0].1.baseUrl == "http://127.0.0.1:9999/v1", "what the row shows, not what was saved")
        #expect(model.lines["local"] == "Connected, 2 models available")
        #expect(model.testing.isEmpty)
    }

    @Test func oneTestAtATimePerRow() async throws {
        let script = Script(uses: used())
        script.holdTests = true
        let model = model(script) { self.connections() }
        let first = Task { await model.test("local") }
        while script.hold == nil { try await Task.sleep(for: .milliseconds(2)) }
        await model.test("local")
        #expect(script.tested.count == 1, "pressing Test again while it runs does nothing")
        script.holdTests = false
        await model.test("anthropic")
        script.hold?.resume()
        await first.value
        #expect(script.tested.map(\.0).sorted() == ["anthropic", "local"], "another row tests at the same time")
    }

    @Test func aSavedKeyIsNeverShown() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections(saved: script.saved_) }
        await model.load()
        #expect(model.connections?.rows[0].keyField?.saved == false)
        #expect(model.draft("local").key.isEmpty)
        model.drafts["local"] = {
            var draft = ConnectionDraft()
            draft.key = "sk-typed"
            return draft
        }()
        await model.apply(key: "local")
        #expect(script.saved.map(\.2) == ["sk-typed"])
        #expect(model.draft("local").key.isEmpty, "the field clears once applied")
        #expect(model.connections?.rows[0].keyField?.saved == true, "Rust says a key is saved; the key itself never comes back")
        #expect(model.lines["local"] == "Saved in the keyring")
        await model.apply(key: "local")
        #expect(script.saved.map(\.2) == ["sk-typed", ""], "an empty field removes the saved key")
    }

    @Test func aTestAnsweredAfterCloseSaysNothing() async throws {
        let script = Script(uses: used())
        script.holdTests = true
        let model = model(script) { self.connections() }
        let testing = Task { await model.test("local") }
        while script.hold == nil { try await Task.sleep(for: .milliseconds(2)) }
        model.close()
        script.hold?.resume()
        await testing.value
        #expect(model.lines.isEmpty)
    }

    @Test func useOnAFoundServerMovesTheAssistantThere() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        await model.look()
        #expect(model.found?.rows.count == 1)
        #expect(model.usedFor?.rows[0].selected == 0)
        await model.use(found: 0)
        #expect(script.used == [0])
        #expect(model.usedFor?.rows[0].selected == 1, "the groups are read again after")
    }

    @Test func aFeatureFollowsAProviderChange() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        await model.loadModels("assistant")
        #expect(model.pickers["assistant"] != nil)
        await model.chooseUse("assistant", 2)
        #expect(script.asked.contains("use:assistant:2"))
        #expect(model.usedFor?.rows[0].selected == 2)
        #expect(model.pickers["assistant"] == nil, "the old connection's list is gone")
        await model.chooseModel("assistant", "other-model")
        #expect(model.usedFor?.rows[0].model == "other-model")
    }

    @Test func theModelFieldListsTheConnectionsModels() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        model.drafts["local"] = {
            var draft = ConnectionDraft()
            draft.address = "http://127.0.0.1:7/v1"
            return draft
        }()
        await model.loadModels("assistant")
        #expect(script.asked == ["models:assistant:http://127.0.0.1:7/v1"])
        let picker = try #require(model.pickers["assistant"])
        #expect(picker.rows.map(\.id) == ["a-model"])
        #expect(picker.rows[0].chosen)
        #expect(picker.searchable)
    }

    @Test func theRealGroupsReadFromTheCore() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        await settings.load(.ai)
        let connections = try #require(settings.ai.connections.connections)
        #expect(connections.rows.map(\.key).contains("local"))
        #expect(connections.rows.contains { $0.keyField != nil })
        let used = try #require(settings.ai.connections.usedFor)
        #expect(used.rows.map(\.key).contains("assistant"))
    }

    @Test func theTypedAddressIsSavedWhenCommitted() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        model.typeAddress("http://192.168.1.5:11434/v1/ ", for: "local")
        #expect(script.changes.isEmpty, "typing alone saves nothing")
        await model.commitAddress("local")
        #expect(script.changes == ["server-address=http://192.168.1.5:11434/v1/ "], "Rust trims it")
        #expect(!model.draft("local").addressEdited, "the row shows what was saved again")
    }

    @Test func aClearedAddressIsSavedAsEmptyNotSnappedBack() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        model.typeAddress("", for: "local")
        #expect(model.draft("local").addressEdited)
        await model.commitAddress("local")
        #expect(script.changes == ["server-address="])
    }

    @Test func anAddressAndKeyThatAnsweredAreSaved() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections(saved: script.saved_) }
        await model.load()
        model.typeAddress("http://127.0.0.1:9999/v1", for: "local")
        model.drafts["local"]?.key = "sk-typed"
        script.answers = false
        await model.test("local")
        #expect(script.changes.isEmpty, "a server that does not answer replaces nothing")
        #expect(script.saved.isEmpty)
        script.answers = true
        await model.test("local")
        #expect(script.changes == ["server-address=http://127.0.0.1:9999/v1"])
        #expect(script.saved.map(\.2) == ["sk-typed"])
        #expect(model.lines["local"] == "Connected, 2 models available\nSaved in the keyring")
        #expect(model.draft("local") == ConnectionDraft(), "the row shows what was saved")
        await model.test("local")
        #expect(script.changes.count == 1, "nothing typed, nothing saved")
        #expect(script.saved.count == 1)
    }

    @Test func aListedServerIsSaved() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        model.typeAddress("http://127.0.0.1:9999/v1", for: "local")
        await model.loadModels("assistant")
        #expect(script.changes == ["server-address=http://127.0.0.1:9999/v1"])
    }

    @Test func fieldsChangedDuringATestAreNotSaved() async throws {
        let script = Script(uses: used())
        script.holdTests = true
        let model = model(script) { self.connections() }
        await model.load()
        model.typeAddress("http://127.0.0.1:9999/v1", for: "local")
        let testing = Task { await model.test("local") }
        while script.hold == nil { try await Task.sleep(for: .milliseconds(2)) }
        model.typeAddress("http://127.0.0.1:8888/v1", for: "local")
        script.hold?.resume()
        await testing.value
        #expect(script.changes.isEmpty)
        #expect(model.draft("local").address == "http://127.0.0.1:8888/v1")
    }

    @Test func aBlankKeyRemovesNothing() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections(saved: true) }
        await model.load()
        model.typeAddress(" ", for: "local")
        model.drafts["local"]?.key = " "
        await model.test("local")
        #expect(script.changes.isEmpty)
        #expect(script.saved.isEmpty)
    }

    @Test func aFoundServerReplacesATypedAddress() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        model.typeAddress("http://127.0.0.1:9999/v1", for: "local")
        await model.use(found: 0)
        await model.loadModels("assistant")
        #expect(script.asked.last == "models:assistant:", "the typed address is not asked again")
        #expect(script.changes.isEmpty)
    }

    @Test func anUntouchedAddressIsNotSent() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        await model.commitAddress("local")
        #expect(script.changes.isEmpty)
    }

    @Test func choosingTheApiProviderSavesItAndReadsTheRowsAgain() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        script.asked = []
        await model.chooseProvider("api", 1)
        #expect(script.changes == ["api-provider=1"])
        #expect(model.draft("api").provider == 1)
        #expect(script.asked.contains("connections"), "the key line belongs to the new provider")
    }

    @Test func theFoundGroupHasItsTitleWhileLoading() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        #expect(model.foundTitle.isEmpty, "nothing is known before the first read")
        await model.load()
        #expect(model.found == nil, "the look has not run")
        #expect(model.foundTitle == "Found on This Computer")
        #expect(model.foundLooking == "Looking for local servers…")
        await model.look()
        #expect(model.foundTitle == "Found", "Rust's answer to the look wins once it is here")
    }

    @Test func anOlderUsedForAnswerIsIgnored() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        let (gate, release) = AsyncStream<Void>.makeStream()
        var first = true
        model.backend?.chooseModel = { _, name in
            if first {
                first = false
                for await _ in gate { break }
            }
            return self.used(model: name)
        }
        let older = Task { await model.chooseModel("assistant", "old-model") }
        try await Task.sleep(for: .milliseconds(50))
        await model.chooseModel("assistant", "new-model")
        release.yield()
        await older.value
        #expect(model.usedFor?.rows.first?.model == "new-model", "the later choice stays on screen")
    }

    @Test func anOlderModelSearchAnswerIsIgnored() async throws {
        let script = Script(uses: used())
        let model = model(script) { self.connections() }
        await model.load()
        let (gate, release) = AsyncStream<Void>.makeStream()
        var first = true
        model.backend?.models = { _, _ in
            let mine = first
            first = false
            if mine { for await _ in gate { break } }
            return ModelPickerData(
                    answered: true, connection: "local",
                rows: [PickRowData(id: mine ? "old" : "new", name: "", alias: false, chosen: false, subtitle: nil)],
                note: nil, searchable: true)
        }
        let older = Task { await model.loadModels("assistant") }
        try await Task.sleep(for: .milliseconds(50))
        await model.loadModels("assistant")
        release.yield()
        await older.value
        #expect(model.pickers["assistant"]?.rows.first?.id == "new")
    }
}
