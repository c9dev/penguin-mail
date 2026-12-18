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
        try await until("the rows") { model.listState == .loaded && !model.rows.isEmpty }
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
        #expect(drafts.count == 1 && !(drafts.first?.subject.isEmpty ?? true), "\(drafts)")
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
