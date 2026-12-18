import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The find bar's count, the translation card and the read receipt card.
@Suite(.serialized, .takesTurns) @MainActor
struct CardsTests {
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

    func shown(_ subject: String) async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { model.listState == .loaded && !model.rows.isEmpty }
        let row = try #require(model.rows.first { $0.subject == subject })
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        return (model, mail)
    }

    @Test func findSaysRustsCount() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let find = FindModel(mail: mail)
        var asked: [(String, Bool, Bool)] = []
        find.use(
            FindEngine(
                find: { query, forward, caseSensitive in
                    asked.append((query, forward, caseSensitive))
                    return true
                },
                count: { _, _ in 12 },
                clear: {}))
        find.open()
        find.query = "rent"
        await find.search()
        #expect(find.label == "1 of 12 matches")
        await find.step(forward: true)
        #expect(find.label == "2 of 12 matches")
        // Back past the first match wraps to the last.
        await find.step(forward: false)
        await find.step(forward: false)
        #expect(find.label == "12 of 12 matches")
        // A capital in the query asks for that capital, and the engine hears it.
        find.query = "Rent"
        await find.search()
        #expect(asked.last?.2 == true)
        find.query = "rent"
        await find.search()
        #expect(asked.last?.2 == false)
        find.close()
        #expect(find.label == "" && !find.isOpen)
    }

    @Test func aSearchThatFindsNothingSaysSo() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let find = FindModel(mail: mail)
        find.use(FindEngine(find: { _, _, _ in false }, count: { _, _ in 0 }, clear: {}))
        find.query = "zebra"
        await find.search()
        #expect(find.label == "No matches")
        // Stepping with no match goes nowhere.
        await find.step(forward: true)
        #expect(find.label == "No matches")
    }

    @Test func aNewConversationTakesTheTranslationCardAway() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let card = TranslationCardData(
            title: "This message is in English", line: "", problem: false, button: "Translate",
            enabled: true, never: NeverTranslateData(title: "Never Translate English", language: "en"))
        conversation.apply(.translation(card))
        #expect(conversation.translation == card)
        let other = try #require(model.rows.first { $0.subject != "Photos from the lake" })
        model.select(thread: other.key)
        try await until("the card to go") { conversation.translation == nil }
    }

    @Test func aClosedConversationDropsTheNeverTranslateNote() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        conversation.neverTranslator = { handle, language in
            let answer = try await handle.neverTranslate(language: language)
            await withCheckedContinuation { release = $0 }
            return answer
        }
        var said: [String] = []
        conversation.say = { said.append($0) }
        let asking = Task { await conversation.neverTranslate("fr") }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(conversation.neverNote == nil, "an Undo for a conversation that left")
        #expect(said.isEmpty)
    }

    @Test func aReceiptIsAnsweredOnce() async throws {
        let (model, mail) = try await shown("Seed order")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the receipt card") {
            conversation.page?.html.contains("mailrs:receipt/send/") == true
                || conversation.patch.map { $0.articles.contains { $0.html.contains("mailrs:receipt/send/") } } == true
        }
        let marker = "mailrs:receipt/send/"
        // The card comes in a patch to the article it sits in, or in the page.
        let html =
            conversation.patch?.articles.map(\.html).first { $0.contains(marker) }
            ?? conversation.page?.html ?? ""
        let start = try #require(html.range(of: marker))
        let id = String(html[start.upperBound...].prefix { $0 != "\"" })
        let message = id.removingPercentEncoding ?? id
        conversation.answerReceipt(message, send: true)
        conversation.answerReceipt(message, send: true)
        try await until("the card to go") {
            let latest = conversation.patch?.articles.last { $0.messageId == message }?.html ?? conversation.page?.html ?? ""
            return !latest.contains(marker)
        }
    }

    @Test func theSealFollowsTheConversationOnScreen() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let seal = SealData(
            title: "Signed by Ada Lovelace <ada@example.test>",
            detail: "This is one of your own keys.", tone: .good)
        conversation.apply(.seal(seal))
        #expect(conversation.seal == seal)
        let other = try #require(model.rows.first { $0.subject != "Photos from the lake" })
        model.select(thread: other.key)
        try await until("the seal to go") { conversation.seal == nil }
    }

    @Test func theInvitationCardFollowsRust() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        let card = try #require(conversation.invitation)
        #expect(card.title == "Offline editor design review")
        #expect(card.answerable)
        #expect(card.answers.map(\.kind) == [.yes, .maybe, .no])
        let other = try #require(model.rows.first { $0.subject != "Invitation: Offline editor design review" })
        model.select(thread: other.key)
        try await until("the card to go") { conversation.invitation == nil }
    }
}

