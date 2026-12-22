import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The smart mailbox editor, the VIP rows and the sender's popover.
@Suite(.serialized, .takesTurns) @MainActor
struct SmartEditorTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the sidebar and rows") { model.sidebar != nil && model.rows.count >= 3 }
        return (model, mail)
    }

    func smartRow(_ model: MainModel, _ title: String) -> SidebarRowData? {
        model.sidebar?.sections.flatMap(\.rows).first { $0.title == title && model.menusKey($0.key) }
    }

    @Test func aSmartMailboxWithoutANameSaysRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginSmartEditor()
        let editor = try #require(model.smartEditor)
        try await until("the form") { editor.form != nil }
        await editor.save()
        #expect(editor.failure == tr("Give the mailbox a name"))
        editor.form?.name = "Bills"
        await editor.save()
        #expect(editor.failure == tr("Add a condition with a value"))
    }

    @Test func aSavedSmartMailboxShowsInTheSidebar() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginSmartEditor()
        let editor = try #require(model.smartEditor)
        try await until("the form") { editor.form != nil }
        editor.form?.name = "From Dana"
        editor.form?.conditions[0].text = "dana"
        await editor.save()
        try await until("the row") { smartRow(model, "From Dana") != nil }
        #expect(model.smartEditor == nil, "the sheet closes after a save")
        if case .smart = model.mailbox {} else { Issue.record("the new smart mailbox is shown: \(String(describing: model.mailbox))") }
    }

    @Test func trashingFromASmartMailboxAsksAboutItsSentMessages() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.beginSmartEditor()
        let editor = try #require(model.smartEditor)
        try await until("the form") { editor.form != nil }
        let subject = try #require(editor.data?.choices.fields.firstIndex { $0.title == tr("Subject contains") })
        editor.form?.name = "Butts"
        editor.form?.conditions[0].field = UInt32(subject)
        editor.form?.conditions[0].text = "Water butts"
        await editor.save()
        try await until("the smart mailbox") {
            if case .smart = model.mailbox { return model.rows.contains { $0.subject == "Water butts" } }
            return false
        }
        let row = try #require(model.rows.first { $0.subject == "Water butts" })
        await model.perform(.trash, on: row.key)
        let asked = try #require(model.question, "the Sent message keeps it here, so Rust asks")
        #expect(asked.remember == tr("Don't Ask Again for This Smart Mailbox"))
        #expect(model.row(row.key) != nil, "nothing moved before the answer")
        model.rememberAnswer = true
        await model.answer(true)
        try await until("the row to go") { model.row(row.key) == nil }
        #expect(model.undoToken != nil, "the trash has its Undo")
        #expect(model.question == nil && !model.rememberAnswer)
    }

    @Test func addingAVipShowsTheirRow() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let card = try #require(await SenderCard.open(mail: mail, address: "zoe@example.org"))
        #expect(!card.data.isVip)
        card.say = { model.say($0) }
        await card.toggleVip()
        #expect(card.data.isVip, "the card follows the VIP list")
        #expect(model.toast == "Added zoe@example.org to VIPs", "\(model.toast ?? "")")
        // The core tells the window the accounts changed; this test has no ear.
        await model.refreshSidebar()
        try await until("the VIP row") {
            model.sidebar?.sections.flatMap(\.rows).contains { if case .vip = $0.key { true } else { false } } == true
                || model.sidebar?.sections.flatMap(\.rows).contains { $0.key == .vips } == true
        }
    }

    /// The From header is anyone's to write: an address that carries mailto
    /// parameters must not add a Bcc or a body to the new message.
    @Test func aHostileAddressAddsNoHeaderToTheNewMessage() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let hostile = "ann@example.org?bcc=evil@example.net&body=hi"
        let uri = mailtoURI(for: hostile)
        #expect(!uri.contains("?") && !uri.contains("&") && !uri.contains("="), "\(uri)")
        let draft = try await mail.mailto(account: nil, uri: uri)
        #expect(draft.bcc.isEmpty && draft.cc.isEmpty, "no header came from the address")
        #expect(draft.to.count == 1, "\(draft.to)")
        #expect(!draft.html.contains("hi"), "no body came from the address")
        let plain = try await mail.mailto(account: nil, uri: mailtoURI(for: "dana@example.org"))
        #expect(plain.to == ["dana@example.org"])
    }

    @Test func aClosedEditorDropsItsAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        await model.beginSmartEditor()
        let editor = try #require(model.smartEditor)
        try await until("the form") { editor.form != nil }
        editor.form?.name = "Late"
        editor.form?.conditions[0].text = "late"
        var saved: String?
        editor.saved = { saved = $0 }
        // Rust's answer is held until the editor has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        editor.send = { _ in
            for await _ in gate { break }
            return .saved(id: "late")
        }
        let saving = Task { await editor.save() }
        await Task.yield()
        editor.stop()
        release.yield()
        await saving.value
        #expect(saved == nil, "a closed editor tells nobody")
        model.stop()
    }
}

extension MainModel {
    /// Whether `key` names a smart mailbox.
    func menusKey(_ key: MailboxKey) -> Bool {
        if case .smart = key { true } else { false }
    }
}

@Suite(.serialized, .takesTurns) @MainActor
struct SmartSheetRenderTests {
    @Test func theSheetAndThePopoverRender() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.sidebar == nil {
            if ContinuousClock.now > limit { Issue.record("no sidebar"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        await model.beginSmartEditor()
        let editor = try #require(model.smartEditor)
        while editor.form == nil {
            if ContinuousClock.now > limit { Issue.record("no form"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        editor.form?.name = "Invoices"
        editor.form?.conditions[0].text = "invoice"
        editor.addCondition()
        let pictures = ThreadRowRenderTests()
        let card = try #require(await SenderCard.open(mail: mail, address: "dana@example.org"))
        for dark in [false, true] {
            let sheet = try pictures.render(
                SmartMailboxSheet(model: model, editor: editor), named: dark ? "smart-sheet-dark" : "smart-sheet-light",
                dark: dark, size: CGSize(width: 560, height: 560))
            #expect(sheet > 500, "the sheet draws: \(sheet) inked pixels")
            let pop = try pictures.render(
                SenderPopover(card: card, unsubscribe: {}, block: {}), named: dark ? "sender-popover-dark" : "sender-popover-light",
                dark: dark, size: CGSize(width: 320, height: 420))
            #expect(pop > 100, "the popover draws: \(pop) inked pixels")
        }
    }
}
