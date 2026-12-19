import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Importing a key or a certificate, on a demo core. The demo refuses to
/// touch a real keyring, so what Rust says about a file that did import is
/// stood in by the model's `importer`.
@Suite(.serialized, .takesTurns) @MainActor
struct KeyImportModelTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func file(_ bytes: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("key-\(UUID().uuidString).asc")
        try Data(bytes.utf8).write(to: url)
        return url
    }

    func report(retry: Bool = false, changed: Bool = false, heading: String = "Key Imported") -> ImportReportData {
        ImportReportData(heading: heading, body: "body", lines: [], more: nil, retry: retry, changed: changed)
    }

    func opened(_ mail: PenguinMail, _ kind: KeyKind = .openPgp) async throws -> KeyImportModel {
        try #require(await KeyImportModel.open(mail: mail, kind: kind))
    }

    @Test func aPickedFileGoesToRustAndTheReportShows() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        #expect(model.picker.title == "Import OpenPGP Keys")
        #expect(model.picker.suffixes == ["asc", "gpg", "pgp", "key"])
        let url = try file("-----BEGIN PGP PUBLIC KEY BLOCK-----")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        guard case .reported(let said) = model.phase else {
            Issue.record("no report: \(model.phase)")
            return
        }
        #expect(said.heading == "Key Not Imported", "the demo refuses, in Rust's words")
        #expect(said.body == "Importing keys is turned off in the demo.")
    }

    @Test func aFileThatCannotBeReadShowsRustsWords() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, .smime)
        await model.pick(URL(fileURLWithPath: "/nonexistent/ada.p12"))
        guard case .reported(let said) = model.phase else {
            Issue.record("no report: \(model.phase)")
            return
        }
        #expect(said.heading == "Certificate Not Imported")
        #expect(said.body.hasPrefix("Could not read ada.p12: "), Comment(rawValue: said.body))
        #expect(!said.retry)
    }

    @Test func tryAgainResendsTheSameBytes() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        var sent: [Data] = []
        model.importer = { _, bytes in
            sent.append(bytes)
            return sent.count == 1 ? self.report(retry: true, heading: "Certificate Not Imported") : self.report()
        }
        let url = try file("secret")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(model.holdsFile, "a report that offers Try Again keeps the file")
        try FileManager.default.removeItem(at: url)
        await model.retry()
        #expect(sent.count == 2 && sent[0] == sent[1], "the file is not read again")
        #expect(!model.holdsFile, "a report with no second try lets the bytes go")
    }

    @Test func closingWithoutRetryDropsTheBytes() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        model.importer = { _, _ in self.report(retry: true) }
        let url = try file("secret")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(model.holdsFile)
        model.dismissReport()
        #expect(!model.holdsFile)
        guard case .idle = model.phase else {
            Issue.record("still showing \(model.phase)")
            return
        }
        await model.retry()
        #expect(!model.holdsFile, "nothing is left to send")
    }

    @Test func aReportThatChangedSomethingRunsOnImported() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        var told = 0
        model.onImported = { told += 1 }
        model.importer = { _, _ in self.report(changed: true) }
        let url = try file("key")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(told == 1)
    }

    @Test func aReportThatChangedNothingDoesNot() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        var told = 0
        model.onImported = { told += 1 }
        model.importer = { _, _ in self.report(changed: false, heading: "Already Imported") }
        let url = try file("key")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(told == 0)
    }

    @Test func aSheetClosedBeforeTheAnswerSaysNothing() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        var told = 0
        model.onImported = { told += 1 }
        let gate = Gate()
        model.importer = { _, _ in
            await gate.wait()
            return self.report(retry: true, changed: true)
        }
        let url = try file("key")
        defer { try? FileManager.default.removeItem(at: url) }
        let picking = Task { await model.pick(url) }
        while model.phase.isIdle { await Task.yield() }
        model.close()
        await gate.open()
        await picking.value
        guard case .idle = model.phase else {
            Issue.record("a closed sheet drew \(model.phase)")
            return
        }
        #expect(!model.holdsFile, "no bytes outlive the sheet")
        #expect(told == 1, "what came in is in the keyring, so the rows still read again")
    }

    @Test func theSecondPickWaitsForTheFirst() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        var runs = 0
        let gate = Gate()
        model.importer = { _, _ in
            runs += 1
            await gate.wait()
            return self.report()
        }
        let url = try file("key")
        defer { try? FileManager.default.removeItem(at: url) }
        let first = Task { await model.pick(url) }
        while !model.phase.isRunning { await Task.yield() }
        await model.pick(url)
        #expect(runs == 1, "a pick while one runs does nothing")
        await gate.open()
        await first.value
        #expect(runs == 1)
    }

    @Test func aRetryKeepsTheReportUpWhileItRuns() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail)
        let gate = Gate()
        var runs = 0
        model.importer = { _, _ in
            runs += 1
            if runs == 1 { return self.report(retry: true, heading: "Certificate Not Imported") }
            await gate.wait()
            return self.report()
        }
        let url = try file("key")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(model.shown?.heading == "Certificate Not Imported")
        let again = Task { await model.retry() }
        while !model.phase.isRunning { await Task.yield() }
        #expect(model.shown?.heading == "Certificate Not Imported", "the sheet stays up while Try Again runs")
        await gate.open()
        await again.value
        #expect(model.shown?.heading == "Key Imported")
        model.dismissReport()
        #expect(model.shown == nil)
    }

    @Test func aCanceledChooserClosesTheImport() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { mail.close() }
        await settings.importKeys(.openPgp) {}
        let model = try #require(settings.keyImport)
        model.cancel()
        #expect(model.closed && !model.picking)
        #expect(settings.keyImport == nil, "a canceled chooser leaves nothing behind")
        settings.close()
    }

    @Test func settingsOpensAnImportAndClosesItWithTheWindow() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { mail.close() }
        var told = 0
        await settings.importKeys(.smime) { told += 1 }
        let model = try #require(settings.keyImport)
        #expect(model.kind == .smime && model.picking)
        model.importer = { _, _ in self.report(changed: true) }
        let url = try file("cert")
        defer { try? FileManager.default.removeItem(at: url) }
        await model.pick(url)
        #expect(told == 1, "the imported closure Settings was given runs")
        model.dismissReport()
        #expect(settings.keyImport == nil, "closing the report takes the sheet away")
        await settings.importKeys(.openPgp) {}
        let again = try #require(settings.keyImport)
        settings.close()
        #expect(again.closed, "closing Settings closes the import")
        #expect(settings.keyImport == nil)
    }
}

extension KeyImportModel.Phase {
    var isIdle: Bool { if case .idle = self { true } else { false } }
}

/// A one-shot gate a test holds an answer behind.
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
