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
        model.compose = { drafts.append($0) }
        await model.editQueued()
        #expect(drafts.count == 1 && !(drafts.first?.subject.isEmpty ?? true), "\(drafts)")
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
        #expect(model.conversation.queued != nil)
        model.select(many: [])
        try await until("the conversation to leave") { model.conversation.key == nil }
        #expect(await model.conversation.readQueuedCard() == nil, "nothing on screen has no card")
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
