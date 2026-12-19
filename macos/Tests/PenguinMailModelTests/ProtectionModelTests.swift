import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Signing and Encryption group's data. A demo core answers from the
/// computer's own gpg, so these hold the answer in `asker`.
@Suite(.serialized, .takesTurns) @MainActor
struct ProtectionModelTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func data(keys: String? = "gpg holds a key for dana@example.test.") -> ProtectionSettingsData {
        ProtectionSettingsData(
            groups: [
                PaneGroup(
                    title: nil, description: nil,
                    rows: [
                        .switch(key: "sign-by-default", title: "Sign My Messages by Default", line: nil, on: false, enabled: true),
                        .switch(key: "encrypt-when-possible", title: "Encrypt When I Can", line: nil, on: true, enabled: true),
                    ])
            ],
            description: "Penguin Mail signs and encrypts through gpg.", keys: keys, certificates: nil)
    }

    @Test func theGroupIsAbsentWithNoEngine() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ProtectionModel(mail: mail)
        model.asker = { nil }
        #expect(model.state == .unknown, "nothing is drawn before Rust answers")
        await model.refill()
        #expect(model.state == .absent)
        #expect(model.data == nil)
    }

    @Test func theRowsShowRustsLines() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ProtectionModel(mail: mail)
        model.asker = { self.data() }
        await model.refill()
        #expect(model.data?.keys == "gpg holds a key for dana@example.test.")
        #expect(model.data?.description == "Penguin Mail signs and encrypts through gpg.")
    }

    @Test func anOlderAnswerIsIgnored() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ProtectionModel(mail: mail)
        let slow = Gate()
        var calls = 0
        model.asker = {
            calls += 1
            if calls == 1 {
                await slow.wait()
                return self.data(keys: "old")
            }
            return self.data(keys: "new")
        }
        let first = Task { await model.refill() }
        while calls == 0 { await Task.yield() }
        await model.refill()
        #expect(model.data?.keys == "new")
        await slow.open()
        await first.value
        #expect(model.data?.keys == "new", "the first question's answer came last and is dropped")
    }

    @Test func aClosedModelTakesNoAnswer() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ProtectionModel(mail: mail)
        let gate = Gate()
        model.asker = {
            await gate.wait()
            return self.data()
        }
        let asking = Task { await model.refill() }
        await Task.yield()
        model.close()
        await gate.open()
        await asking.value
        #expect(model.state == .unknown)
    }

    @Test func anImportThatChangedRefillsTheRows() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        var asked = 0
        settings.protection.asker = {
            asked += 1
            return self.data()
        }
        await settings.load(.writing)
        #expect(asked == 1, "the Writing pane asks once when it opens")
        await settings.importKeys(.openPgp) { await settings.protection.refill() }
        let sheet = try #require(settings.keyImport)
        sheet.importer = { _, _ in
            ImportReportData(heading: "Key Imported", body: "", lines: [], more: nil, retry: false, changed: true)
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("k-\(UUID().uuidString).asc")
        try Data("key".utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        await sheet.pick(url)
        #expect(asked == 2, "a report that changed something asks again")
    }

    @Test func aSwitchSavesAndShowsAtOnceWithoutRunningTheEngines() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        var asked = 0
        settings.protection.asker = {
            asked += 1
            return self.data()
        }
        await settings.protection.refill()
        #expect(asked == 1)
        func on(_ groups: [PaneGroup]) -> Bool? {
            groups.flatMap(\.rows).compactMap { row -> Bool? in
                if case .switch(let key, _, _, let on, _) = row, key == "sign-by-default" { on } else { nil }
            }.first
        }
        #expect(on(try #require(settings.protection.data).groups) == false)
        await settings.setProtection("sign-by-default", on: true)
        #expect(asked == 1, "the lines do not depend on the switches, so no program runs")
        #expect(on(try #require(settings.protection.data).groups) == true, "the switch shows its new value")
        #expect(on(try await mail.protectionSwitches()) == true, "and it was saved")
    }
}

private actor Gate {
    private var opened = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func wait() async {
        if opened { return }
        await withCheckedContinuation { waiting.append($0) }
    }

    func open() {
        opened = true
        waiting.forEach { $0.resume() }
        waiting = []
    }
}
