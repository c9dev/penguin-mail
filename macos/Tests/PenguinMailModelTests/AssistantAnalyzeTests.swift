import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Summarize and Explain: they open the pane and ask about the
/// conversation the main window shows, and what Rust says about it (still
/// loading, text left out, tools off) shows as notes.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantAnalyzeTests {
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

    /// A main window on the demo core with a conversation open.
    func opened() async throws -> (PenguinMail, MainModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        await main.start()
        try await until("the list") { !main.rows.isEmpty }
        main.select(thread: try #require(main.rows.first).key)
        try await until("the conversation") { main.conversation.currentHandle != nil }
        return (mail, main)
    }

    @Test func summarizeOpensThePaneAndAsksAboutTheOpenConversation() async throws {
        let (mail, main) = try await opened()
        defer { main.stop(); mail.close() }
        var asked: [(AnalysisKind, ThreadHandle)] = []
        main.assistant.analyzer = { kind, handle in
            asked.append((kind, handle))
            return true
        }
        #expect(main.assistant.place == .hidden)
        await main.assistant.analyze(.summarize)
        #expect(main.assistant.place == .docked, "the pane opens, so the answer is seen")
        await main.assistant.analyze(.explain)
        #expect(asked.map(\.0) == [.summarize, .explain])
        #expect(asked[0].1 === main.conversation.currentHandle, "the open conversation's own handle")
        #expect(main.assistant.title(of: .summarize) == "Summarize this conversation")
        #expect(main.assistant.title(of: .explain) == "Explain this conversation")
    }

    @Test func summarizeNeedsAnOpenConversation() async throws {
        let model = AssistantModel(mail: nil)
        var asked = 0
        model.analyzer = { _, _ in
            asked += 1
            return true
        }
        #expect(!model.canAnalyze)
        await model.analyze(.summarize)
        #expect(asked == 0)
        #expect(model.place == .hidden, "with nothing open there is nothing to show")
        let (mail, main) = try await opened()
        defer { main.stop(); mail.close() }
        #expect(main.assistant.canAnalyze)
        main.select(thread: nil)
        try await until("the conversation to close") { main.conversation.currentHandle == nil }
        #expect(!main.assistant.canAnalyze)
    }

    @Test func aConversationStillLoadingSaysSo() async throws {
        let (mail, main) = try await opened()
        defer { main.stop(); mail.close() }
        // Rust refuses while the bodies are on their way, and says why in
        // a note that reaches the pane through the sink.
        let wait = "Wait for the conversation to finish loading, then try again."
        main.assistant.analyzer = { _, _ in
            main.assistant.sink.changed(change: .added(item: .note(text: wait, problem: true)))
            return false
        }
        var said: [String] = []
        main.assistant.announce = { said.append($0) }
        await main.assistant.analyze(.summarize)
        try await until("the note") { !main.assistant.entries.isEmpty }
        guard case .note(let text, let problem) = main.assistant.entries[0].kind else {
            Issue.record("no note")
            return
        }
        #expect(text == wait && problem)
        #expect(said == [wait], "a problem is said aloud")
        #expect(main.assistant.place == .docked, "the pane is open to show it")
        #expect(!main.assistant.running)
    }

    /// With no model set up Rust says what to do first, and nothing runs.
    @Test func withoutAModelTheRealCoreAnswersWithoutRunning() async throws {
        let (mail, main) = try await opened()
        defer { main.assistant.close(); main.stop(); mail.close() }
        try await until("the bodies") { main.conversation.page != nil }
        await main.assistant.analyze(.explain)
        try await Task.sleep(for: .milliseconds(300))
        #expect(!main.assistant.running)
        #expect(main.assistant.place == .docked)
    }

    @Test func theNotesAppearWhenTextWasLeftOut() {
        let model = AssistantModel(mail: nil)
        var said: [String] = []
        model.announce = { said.append($0) }
        model.apply(.added(item: .you(text: "Summarize this conversation")))
        model.apply(
            .added(
                item: .note(
                    text: "Some conversation text was left out because it is too long. This answer covers only the included text.",
                    problem: false)))
        model.apply(
            .added(
                item: .note(
                    text: "Tools are off for this conversation and its follow-up questions. Choose New Chat to use tools again.",
                    problem: false)))
        let notes = model.entries.compactMap { entry -> String? in
            if case .note(let text, false) = entry.kind { text } else { nil }
        }
        #expect(notes.count == 2)
        #expect(notes[0].hasPrefix("Some conversation text was left out"))
        #expect(notes[1].hasPrefix("Tools are off"))
        #expect(said.isEmpty, "a plain note is not an error, so nothing is announced")
    }
}
