import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The Calendar and Contacts Servers sheet, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct TypedServersTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func fastmail(_ mail: PenguinMail) async throws -> Int64 {
        try #require(try await mail.accounts().first { $0.email == "dana@fastmail.example" }).id
    }

    func opened(_ mail: PenguinMail, _ id: Int64) async throws -> TypedServersModel {
        try #require(await TypedServersModel.open(mail: mail, account: id))
    }

    @Test func theSheetDrawsRustsGroups() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, try await fastmail(mail))
        #expect(model.sheet.title == "Calendar and Contacts Servers")
        #expect(model.sheet.description.contains("dana@fastmail.example"))
        #expect(model.sheet.calendar?.urlTitle == "Calendar (CalDAV) URL")
        #expect(model.sheet.contacts.passwordTitle == "Contacts Password")
        #expect(model.calendarURL == "https://caldav.fastmail.example/", "what was found shows")
        #expect(model.calendarUser == "", "a found server signs in as the account")
        #expect(model.calendarPassword == "" && model.contactsPassword == "", "no password is ever shown")
    }

    @Test func saveSendsOnlyWhatWasTyped() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, try await fastmail(mail))
        var sent: [(TypedServerInput, TypedServerInput)] = []
        model.sender = { _, calendar, contacts in
            sent.append((calendar, contacts))
            return .done
        }
        model.contactsURL = "https://book.work.example/dav/"
        model.contactsUser = "dana.work"
        model.contactsPassword = "app-password"
        await model.save()
        let (calendar, contacts) = try #require(sent.first)
        #expect(calendar == TypedServerInput(url: "https://caldav.fastmail.example/", user: "", password: ""),
            "the calendar goes as it was, with no password")
        #expect(contacts == TypedServerInput(url: "https://book.work.example/dav/", user: "dana.work", password: "app-password"))
        #expect(model.contactsPassword == "" && model.calendarPassword == "", "the password is gone once sent")
        #expect(model.closed)
    }

    @Test func aRefusalShowsRustsLine() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, try await fastmail(mail))
        model.contactsURL = "http://book.example/"
        await model.save()
        let problem = try #require(model.problem)
        #expect(problem.hasPrefix("Could not use that server: "), "\(problem)")
        #expect(!model.closed && !model.saving, "the sheet stays for another try")
    }

    @Test func aCertificateIsAskedAboutAndTheServersSavedAgain() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, try await fastmail(mail))
        let review = CertificateReview(
            pin: "ab12", heading: "Review This Certificate", body: "book.example", rows: [])
        var sent = 0
        model.sender = { _, _, _ in
            sent += 1
            return sent < 3 ? .certificate(review: review) : .done
        }
        await model.save()
        try #require(model.certificate).cancel()
        #expect(model.certificate == nil && !model.closed, "the sheet stays for another try")
        #expect(sent == 1)
        await model.save()
        try #require(model.certificate).accept()
        for _ in 0..<200 where !model.closed { try await Task.sleep(for: .milliseconds(20)) }
        #expect(sent == 3 && model.closed, "accepting it saves the servers again")
    }

    @Test func theAccountsPaneRedrawsAfterSave() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        let id = try await fastmail(mail)
        await settings.load(.accounts)
        await settings.loadAccount(id)
        let before = try #require(settings.accountPages[id]?.servers).lines.map(\.subtitle)
        #expect(!before.contains { $0.contains("book.work.example") })
        await settings.editServers(id)
        let typed = try #require(settings.typedServers)
        typed.contactsURL = "https://book.work.example/dav/"
        await typed.save()
        #expect(typed.closed)
        #expect(settings.typedServers == nil, "the sheet goes once the servers were kept")
        let after = try #require(settings.accountPages[id]?.servers).lines.map(\.subtitle)
        #expect(after.contains { $0.contains("book.work.example") }, "\(after)")
    }

    @Test func useItSaysWhyUntilTheServersAreLookedForAgain() async throws {
        let mail = try demo()
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        let id = try await fastmail(mail)
        await settings.useServer(id, .calDav)
        let note = try #require(settings.serverNotes[id])
        #expect(note.hasPrefix("Could not use that server: "), "\(note)")
        #expect(settings.accountNotes[id] == nil, "the folders' own line is left alone")
        await settings.findServersAgain(id)
        #expect(settings.serverNotes[id] == nil)
    }

    @Test func aSheetClosedBeforeTheAnswerChangesNothing() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = try await opened(mail, try await fastmail(mail))
        var told = 0
        model.kept = { told += 1 }
        var dismissed = 0
        model.dismiss = { dismissed += 1 }
        let gate = Gate()
        model.sender = { _, _, _ in
            await gate.wait()
            return .said(words: "Could not use that server: late")
        }
        model.contactsPassword = "app-password"
        let saving = Task { await model.save() }
        await Task.yield()
        model.close()
        await gate.open()
        await saving.value
        #expect(model.problem == nil, "a late refusal shows nowhere")
        #expect(told == 0 && dismissed == 0)
        #expect(model.contactsPassword == "", "no password outlives the sheet")
        // And a late success changes nothing either.
        let again = try await opened(mail, try await fastmail(mail))
        again.kept = { told += 1 }
        let second = Gate()
        again.sender = { _, _, _ in
            await second.wait()
            return .done
        }
        let late = Task { await again.save() }
        await Task.yield()
        again.close()
        await second.open()
        await late.value
        #expect(told == 0, "the pane is not told of a sheet that was closed")
    }

    @Test func theSheetRenders() async throws {
        let mail = try demo()
        defer { mail.close() }
        let pictures = ThreadRowRenderTests()
        let model = try await opened(mail, try await fastmail(mail))
        model.contactsPassword = "hidden"
        let sheet = try #require(await TypedServersModel.open(mail: mail, account: try await fastmail(mail)))
        for dark in [false, true] {
            let drawn = try pictures.render(
                TypedServersSheet(model: sheet).background(Color(nsColor: .windowBackgroundColor)),
                named: "typed-servers-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 480, height: 440))
            #expect(drawn > 500, "the sheet draws: \(drawn) inked pixels")
        }
    }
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
