import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// A conversation in a window of its own, beside the main window's, on a
/// demo core. Several demo cores in one process share the demo's folders,
/// so these tests take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct MessageWindowTests {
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

    /// A main window on the unified Inbox with at least `rows` rows.
    func opened(rows: Int = 3) async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count >= rows }
        return (model, mail)
    }

    func key(_ n: Int) -> ThreadKey {
        ThreadKey(account: 1, threadId: "t\(n)", messageId: nil)
    }

    @Test func aConversationAlreadyInAWindowComesForwardInsteadOfASecond() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let windows = MessageWindows()
        var made = 0
        let make = { (key: ThreadKey) -> MessageModel in
            made += 1
            return main.messageModel(for: key)
        }
        let first = windows.open(key(1), make: make)
        #expect(first.isNew)
        let again = windows.open(key(1), make: make)
        #expect(!again.isNew)
        #expect(again.model === first.model)
        let other = windows.open(key(2), make: make)
        #expect(other.isNew)
        #expect(other.model !== first.model)
        #expect(made == 2)
        #expect(windows.count == 2)
        windows.closed(first.model)
        #expect(windows.count == 1)
        let reopened = windows.open(key(1), make: make)
        #expect(reopened.isNew)
        #expect(reopened.model !== first.model)
        // A model that already left forgets nothing it does not own.
        windows.closed(first.model)
        #expect(windows.count == 2)
    }

    @Test func openInWindowHandsTheHostTheConversationShown() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        var asked: [ThreadKey] = []
        main.openWindow = { asked.append($0) }
        main.openInWindow()
        #expect(asked.isEmpty)
        main.select(thread: main.rows[0].key)
        main.openInWindow()
        main.openInWindow(main.rows[1].key)
        #expect(asked == [main.rows[0].key, main.rows[1].key])
    }

    @Test func aMessageWindowShowsItsConversationBesideTheMainOne() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let shown = main.rows[0]
        let other = main.rows[1]
        main.select(thread: shown.key)
        try await until("the main page") { main.page != nil }
        let window = main.messageModel(for: other.key)
        #expect(window.title == other.subject)
        #expect(window.mailbox == .unified(standard: .inbox))
        window.start()
        defer { window.stop() }
        try await until("the window's page") { window.conversation.page != nil }
        #expect(window.conversation.page?.html.contains(other.subject) == true || other.subject.isEmpty)
        #expect(main.selection == shown.key)
        #expect(main.page?.html.contains(shown.subject) == true || shown.subject.isEmpty)
    }

    @Test func archivingFromAMessageWindowClosesItAndTheMainWindowOffersUndo() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let shown = main.rows[0].key
        let other = main.rows[1].key
        main.select(thread: shown)
        let window = main.messageModel(for: other)
        var closed = 0
        window.closeWindow = { closed += 1 }
        window.start()
        defer { window.stop() }
        try await until("the window's page") { window.conversation.page != nil }
        await window.perform(.archive)
        #expect(closed == 1)
        #expect(main.toast != nil)
        #expect(main.undoToken != nil)
        // The main window stays on what it showed.
        #expect(main.selection == shown)
        try await until("the archived row to leave") { !main.rows.contains { $0.key == other } }
        #expect(main.selection == shown)
    }

    @Test func flaggingFromAMessageWindowKeepsItOpen() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let row = main.rows[1]
        let window = main.messageModel(for: row.key)
        var closed = 0
        window.closeWindow = { closed += 1 }
        window.start()
        defer { window.stop() }
        #expect(window.flagged == row.flagged)
        await window.perform(.toggleFlag)
        #expect(closed == 0)
        #expect(window.toast != nil)
        #expect(window.undoToken != nil)
        window.conversation.say("Copied")
        #expect(window.undoToken == nil, "the next line has no Undo of the flag")
        try await until("the row's flag to turn") {
            main.rows.first { $0.key == row.key }?.flagged == !row.flagged
        }
        #expect(window.flagged == !row.flagged)
    }

    @Test func replyingFromAMessageWindowOpensTheComposerOnItsConversation() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        var drafts: [DraftData] = []
        main.compose = { drafts.append($0) }
        let row = main.rows[1]
        let window = main.messageModel(for: row.key)
        await window.respond(.reply)
        #expect(drafts.count == 1)
        #expect(drafts.first?.replyTo?.threadId == row.threadId)
    }

    @Test func aMessageWindowStillRepliesAfterTheMainWindowCloses() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var drafts: [DraftData] = []
        var main: MainModel? = MainModel(mail: mail)
        main?.compose = { drafts.append($0) }
        await main?.start()
        main?.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { (main?.rows.count ?? 0) > 1 }
        let row = try #require(main?.rows[1])
        let window = try #require(main?.messageModel(for: row.key))
        // The main window closes; its model goes with it.
        main?.stop()
        main = nil
        await window.respond(.reply)
        #expect(drafts.count == 1)
        #expect(drafts.first?.replyTo?.threadId == row.threadId)
    }

    @Test func aConversationWithNoSubjectIsTitledConversation() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let window = main.messageModel(for: key(999))
        #expect(window.title == tr("Conversation"))
    }

    @Test func theMessageWindowOffersSummarize() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        await main.assistant.start()
        let window = main.messageModel(for: key(1))
        defer { window.stop() }
        #expect(window.analysisTitle(.summarize) == main.assistant.title(of: .summarize))
        #expect(window.analysisTitle(.summarize)?.isEmpty == false)
        #expect(window.analysisTitle(.explain) != nil)
        #expect(window.canAnalyze, "the window can ask the assistant")
    }

    @Test func summarizeInAMessageWindowAsksAboutThatThread() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let shown = main.rows[0].key
        let other = main.rows[1].key
        // The main window has another conversation open.
        main.select(thread: other)
        try await until("the main window's page") { main.conversation.currentHandle != nil }
        let window = main.messageModel(for: shown)
        window.start()
        defer { window.stop() }
        try await until("the message window's page") { window.conversation.currentHandle != nil }
        var asked: [(AnalysisKind, ThreadHandle)] = []
        main.assistant.analyzer = { kind, handle in
            asked.append((kind, handle))
            return true
        }
        var raised = 0
        main.assistantWanted = { raised += 1 }
        window.analyze?(.summarize)
        try await until("the question") { !asked.isEmpty }
        #expect(asked.count == 1)
        #expect(asked[0].0 == .summarize)
        #expect(
            asked[0].1 === window.conversation.currentHandle,
            "the window's own conversation, not the one the main window shows")
        #expect(asked[0].1 !== main.conversation.currentHandle)
        #expect(raised == 1, "the chat is brought into view")
    }

    @Test func apiOffShowsInTheDetachedWindowWhenThatIsWhereTheChatIs() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        main.assistant.detach()
        main.assistant.sink.apiOff(service: "Gmail API", enableUrl: "https://console.example/enable")
        try await until("the notice") { main.assistant.toast != nil }
        #expect(main.toast == nil, "the main window is not where the person is looking")
        #expect(
            main.assistant.toast == mail.apiOffLine(service: "Gmail API"),
            "Rust's words: \(main.assistant.toast ?? "")")
        #expect(main.assistant.toastButton?.title == "Open Google Cloud")
        main.assistant.dismissToast()
        #expect(main.assistant.toast == nil && main.assistant.toastButton == nil)
    }

    @Test func apiOffShowsInTheMainWindowWhenTheChatIsDocked() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        main.assistant.toggle()
        main.assistant.sink.apiOff(service: "Gmail API", enableUrl: "https://console.example/enable")
        try await until("the toast") { main.toast != nil }
        #expect(main.toast == mail.apiOffLine(service: "Gmail API"))
        #expect(main.toastButton?.title == "Open Google Cloud")
        #expect(main.assistant.toast == nil)
    }
}
