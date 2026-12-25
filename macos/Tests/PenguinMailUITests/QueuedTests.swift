import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The Outbox and Send Later: the card above a queued message and its buttons.
@Suite(.serialized, .takesTurns) @MainActor
struct QueuedTests {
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

    func opened(_ mailbox: MailboxKey) async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the sidebar") { model.sidebar != nil }
        model.select(mailbox: mailbox)
        // A batch of the Inbox that was on its way can still fill the list
        // after the switch, so this waits for a message of the outbox.
        try await until("the rows") {
            model.listState == .loaded && model.rows.first?.key.threadId.hasPrefix("outbox:") == true
        }
        return (model, mail)
    }

    func showFirst(_ model: MainModel) async throws {
        let row = try #require(model.rows.first)
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        await model.conversation.refreshQueued()
    }

    @Test func theOutboxCardOffersEditSendNowAndDelete() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        let card = try #require(model.conversation.queued)
        #expect(card.buttons.map(\.kind) == [.edit, .sendNow, .delete])
        #expect(card.buttons.map(\.title) == [tr("Edit…"), tr("Send Now"), tr("Delete")])
    }

    @Test func editOpensAComposerWithTheDraft() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        var drafts: [DraftData] = []
        model.reopen = { drafts.append($0) }
        await model.editQueued()
        #expect(
            drafts.count == 1 && !(drafts.first?.subject.isEmpty ?? true),
            "the app said: \(model.toast ?? "nothing"); drafts: \(drafts)")
    }

    /// Rust takes the message out of the outbox before it answers, so its
    /// draft is the only copy: a window that closed meanwhile still opens it.
    @Test func aWindowClosedDuringEditStillOpensTheDraft() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { mail.close() }
        try await showFirst(model)
        let real = try await mail.editQueued(key: try #require(model.rows.first).key)
        var drafts: [DraftData] = []
        var plain: [DraftData] = []
        model.compose = { plain.append($0) }
        model.reopen = { drafts.append($0) }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.queuedEdit = { _ in
            for await _ in gate { break }
            return real
        }
        let editing = Task { await model.editQueued() }
        await Task.yield()
        model.stop()
        release.yield()
        await editing.value
        #expect(drafts.count == 1, "the only copy of the message is not dropped")
        #expect(plain.isEmpty, "and its composer starts unsaved, so closing it does not discard it")
    }

    @Test func deleteSaysRustsLine() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        await model.dropQueued()
        #expect(model.toast == tr("Deleted. It will not be sent."), "\(model.toast ?? "")")
    }

    @Test func cancelingSendLaterSaysWhereItWent() async throws {
        let (model, mail) = try await opened(.scheduled)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        #expect(model.conversation.queued?.buttons.map(\.kind) == [.cancelSend])
        await model.cancelScheduled()
        #expect(model.toast?.isEmpty == false, "Rust's line is said")
    }

    /// The Delete key and the trash button, as a person presses them.
    static let backspace = KeyPressData(
        keyCode: 51, characters: "\u{7f}", command: false, shift: false, option: false, control: false)

    @Test func backspaceInTheOutboxDeletesTheMessage() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        let gone = try #require(model.rows.first?.key)
        try await until("the words") { model.menuTitle(.trash, or: "") == tr("Delete from Outbox") }
        #expect(model.letter(Self.backspace, typing: false))
        try await until("Rust's line") { model.toast == tr("Deleted. It will not be sent.") }
        #expect(model.question == nil, "the GTK app does not ask here")
        try await until("the row to go") { !model.rows.contains { $0.key == gone } }
        try await until("the card to go") { model.conversation.queued == nil }
    }

    @Test func backspaceInSendLaterCancelsTheSend() async throws {
        let (model, mail) = try await opened(.scheduled)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        let gone = try #require(model.rows.first?.key)
        try await until("the words") { model.menuTitle(.trash, or: "") == tr("Cancel Send") }
        #expect(model.letter(Self.backspace, typing: false))
        try await until("Rust's line") { model.toast?.isEmpty == false }
        try await until("the row to go") { !model.rows.contains { $0.key == gone } }
    }

    /// The row menu acts on the row clicked, not on the one shown.
    @Test func deleteFromARowsMenuTakesThatRow() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        let clicked = try #require(model.rows.first?.key)
        #expect(model.selection == nil)
        await MainAction.trash.run(model, on: clicked)
        #expect(model.toast == tr("Deleted. It will not be sent."), "\(model.toast ?? "")")
        try await until("the row to go") { !model.rows.contains { $0.key == clicked } }
    }

    @Test func deleteInAMessageWindowCallsTheMessageOffAndCloses() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        let key = try #require(model.rows.first?.key)
        let window = model.messageModel(for: key)
        var closed = false
        window.closeWindow = { closed = true }
        await window.perform(.trash)
        #expect(closed)
        #expect(model.toast == tr("Deleted. It will not be sent."), "\(model.toast ?? "")")
        try await until("the row to go") { !model.rows.contains { $0.key == key } }
    }

    @Test func aMessageThatLeftTakesOnlyItsOwnCard() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        let shown = try #require(model.conversation.key)
        #expect(model.conversation.queued != nil)
        var other = shown
        other.threadId = "another"
        other.messageId = "another"
        model.conversation.queuedLeft(other)
        #expect(model.conversation.queued != nil, "the card of the conversation opened meanwhile stays")
        model.conversation.queuedLeft(shown)
        #expect(model.conversation.queued == nil)
    }

    @Test func aCardForAThreadThatLeftIsNeverKept() async throws {
        let (model, mail) = try await opened(.outbox)
        defer { model.stop(); mail.close() }
        try await showFirst(model)
        let card = try #require(model.conversation.queued)
        // Rust's answer is held until the conversation has left.
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.conversation.cardReader = {
            for await _ in gate { break }
            return card
        }
        let reading = Task { await model.conversation.readQueuedCard() }
        await Task.yield()
        model.select(many: [])
        try await until("the conversation to leave") { model.conversation.key == nil }
        release.yield()
        #expect(await reading.value == nil, "a card for a thread that left is dropped")
    }

    @Test func undoSendReopensTheMessageUnsavedWithItsAttachmentsAndBcc() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        var reopened: [DraftData] = []
        sending.reopen = { reopened.append($0) }
        var draft = try await mail.blank(account: nil)
        draft.to = ["ann@example.org"]
        draft.bcc = ["grace@example.org"]
        draft.subject = "With a file"
        draft.html = "<p>See attached.</p>"
        draft.attachments = [
            AttachmentFile(
                filename: "notes.txt", mimeType: "text/plain", data: Data("notes".utf8), contentId: nil)
        ]
        #expect(try await mail.send(draft: draft, when: .now, answer: nil) == .handed)
        try await until("the queued message") { sending.waiting != nil }
        await sending.undo()
        try await until("the reopened draft") { !reopened.isEmpty }
        let back = reopened[0]
        #expect(back.bcc.contains { $0.contains("grace@example.org") })
        #expect(back.attachments.map(\.filename) == ["notes.txt"])
        #expect(back.attachments.first?.data == Data("notes".utf8))
        // It is the only copy, so its composer starts with changes unsaved.
        let model = ComposeModel(mail: mail, draft: back, unsaved: true)
        defer { model.stop() }
        #expect(model.hasUnsavedEdits)
        // Nothing the outbox holds is replaced when it is saved again: it
        // makes one draft of its own and saves over that one after.
        model.autosaveDelay = .seconds(600)
        #expect(back.draftId == nil)
        await model.save()
        let first = try #require(model.savedDraftId)
        model.subject = "With a file, again"
        await model.save()
        #expect(model.savedDraftId == first, "the second save writes over the first")
    }

    @Test func aFailedSendReopensWithRustsProblem() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        var reopened: [(DraftData, String)] = []
        sending.reopenFailed = { reopened.append(($0, $1)) }
        let draft = try await mail.blank(account: nil)
        sending.apply(.failed("Gmail refused the message: too large.", draft))
        #expect(reopened.count == 1)
        #expect(sending.notice == "Gmail refused the message: too large.")
        // The composer says the problem in its notices line until the writer types.
        let model = ComposeModel(mail: mail, draft: reopened[0].0, unsaved: true)
        defer { model.stop() }
        model.show(problem: reopened[0].1)
        #expect(model.notice == "Gmail refused the message: too large.")
        model.body.insertText("x")
        #expect(model.notice == nil)
    }
}

@Suite(.serialized, .takesTurns) @MainActor
struct QueuedRenderTests {
    @Test func theCardRenders() throws {
        let card = QueuedCardData(
            title: "This message has not been sent",
            detail: "Could not reach Gmail. Next try in 4 minutes.",
            buttons: [
                QueuedButtonData(kind: .edit, title: "Edit…"), QueuedButtonData(kind: .sendNow, title: "Send Now"),
                QueuedButtonData(kind: .delete, title: "Delete"),
            ])
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                QueuedCard(card: card, press: { _ in }), named: dark ? "queued-dark" : "queued-light",
                dark: dark, size: CGSize(width: 480, height: 120))
            #expect(drawn > 300, "the card draws: \(drawn) inked pixels")
        }
    }
}
