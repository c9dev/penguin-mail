import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// What the assistant's model keeps of what Rust tells it. The changes are
/// the ones the pane makes in `mailrs_client::assistant::pane`; a demo
/// core with a server answering is in the ffi tests.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantModelTests {
    func turn(id: UInt64 = 1, rows: [RowData] = [], expanded: Bool = false) -> TurnData {
        TurnData(
            id: id, rows: rows, status: "Thinking", summary: "", mark: .working, expanded: expanded)
    }

    func tool(_ name: String, _ state: ToolStateData = .running) -> RowData {
        .tool(
            id: "call_\(name)", name: name, title: name, summary: "", state: state,
            stateWord: state == .running ? "Running" : "Done", input: "{}", output: "", identity: "")
    }

    func card(_ id: UInt64, answer: String? = nil) -> CardData {
        CardData(id: id, question: "Archive 3 conversations?", always: true, answer: answer, lines: [])
    }

    /// Lets what the sink handed the main queue arrive.
    func settle() async throws {
        try await Task.sleep(for: .milliseconds(60))
    }

    @Test func aStreamedTurnShowsItsStepsInOrder() async throws {
        let model = AssistantModel(mail: nil)
        let sink = model.sink
        sink.changed(change: .added(item: .you(text: "Archive the receipts")))
        sink.changed(change: .added(item: .turn(turn: turn())))
        sink.changed(change: .running(running: true))
        sink.changed(change: .row(turn: 1, index: 0, row: tool("search_mail"), added: true))
        sink.changed(change: .row(turn: 1, index: 1, row: tool("organize"), added: true))
        sink.changed(change: .row(turn: 1, index: 0, row: tool("search_mail", .done), added: false))
        sink.changed(
            change: .row(
                turn: 1, index: 2, row: .reply(text: "Done", blocks: [.paragraph(spans: [])]), added: true))
        sink.changed(change: .turn(turn: 1, status: nil, summary: "Searched, then moved mail", mark: .done))
        sink.changed(change: .running(running: false))
        try await settle()
        #expect(model.entries.count == 2)
        guard case .you(let asked) = model.entries[0].kind else { Issue.record("no question"); return }
        #expect(asked == "Archive the receipts")
        guard case .turn(let done) = model.entries[1].kind else { Issue.record("no turn"); return }
        #expect(done.rows.count == 3)
        guard case .tool(_, let first, _, _, let state, _, _, _, _) = done.rows[0],
            case .tool(_, let second, _, _, _, _, _, _, _) = done.rows[1],
            case .reply = done.rows[2]
        else { Issue.record("rows out of order: \(done.rows)"); return }
        #expect([first, second] == ["search_mail", "organize"])
        #expect(state == .done, "a changed row replaced the one at its place")
        #expect(done.status == nil)
        #expect(done.summary == "Searched, then moved mail")
        #expect(done.mark == .done)
        #expect(!model.running)
        #expect(model.questions == 1)
    }

    @Test func aCardAnswersOnceAndSaysItsWord() async throws {
        let model = AssistantModel(mail: nil)
        var heard: [VerdictData] = []
        model.answerer = { _, verdict in heard.append(verdict) }
        model.apply(.added(item: .turn(turn: turn(rows: [.card(card: card(7))]))))
        model.apply(.added(item: .card(card: card(8))))
        model.decide(card: 7, .allow)
        model.decide(card: 7, .dontAllow)
        #expect(heard == [.allow], "a second click on the same card says nothing")
        model.apply(.loose(card: card(7, answer: "Allowed")))
        model.apply(.loose(card: card(8, answer: "Not allowed")))
        guard case .turn(let t) = model.entries[0].kind, case .card(let inTurn) = t.rows[0],
            case .card(let loose) = model.entries[1].kind
        else { Issue.record("cards lost"); return }
        #expect(inTurn.answer == "Allowed", "a card among a turn's rows carries its word")
        #expect(loose.answer == "Not allowed", "so does one among the entries")
    }

    @Test func aSinkCallAfterCloseDrawsNothing() async throws {
        let model = AssistantModel(mail: nil)
        model.sink.changed(change: .added(item: .you(text: "before")))
        try await settle()
        #expect(model.entries.count == 1)
        model.close()
        model.sink.changed(change: .added(item: .you(text: "after")))
        model.sink.changed(change: .running(running: true))
        model.apply(.added(item: .note(text: "late", problem: true)))
        try await settle()
        #expect(model.entries.count == 1)
        #expect(!model.running)
        #expect(model.closed)
    }

    @Test func theWhatItDidRowOpensWhenDetailsAreExpanded() async throws {
        let model = AssistantModel(mail: nil)
        let folded = turn(id: 1, expanded: false)
        let open = turn(id: 2, expanded: true)
        #expect(!model.isOpen(folded))
        #expect(model.isOpen(open))
        model.setOpen(folded, true)
        model.setOpen(open, false)
        #expect(model.isOpen(folded), "what the reader did stands over how it started")
        #expect(!model.isOpen(open))
    }

    @Test func aProblemNoteIsSaidAloud() async throws {
        let model = AssistantModel(mail: nil)
        var said: [String] = []
        model.announce = { said.append($0) }
        model.apply(.added(item: .note(text: "The model did not answer.", problem: true)))
        model.apply(.added(item: .note(text: "Chat cleared.", problem: false)))
        #expect(said == ["The model did not answer."])
    }

    @Test func clearingEmptiesTheTranscript() async throws {
        let model = AssistantModel(mail: nil)
        model.apply(.added(item: .you(text: "x")))
        model.apply(.cleared)
        #expect(model.entries.isEmpty)
    }

    @Test func aDemoCoreOpensAnAssistantAndAsksIt() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = AssistantModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.start()
        #expect(model.words?.intro.isEmpty == false)
        // The demo has no model connection, so the pane says what to do
        // first instead of sending the question anywhere.
        #expect(model.setup)
    }

    func state(_ items: [ItemData], model: String = "m") -> AssistantState {
        AssistantState(
            items: items, running: false, setup: false, model: model, starters: false, chips: [],
            mcp: false, skills: false)
    }

    @Test func reloadDoesNotReplayTheTranscriptAsNew() async throws {
        let model = AssistantModel(mail: nil)
        var said: [String] = []
        model.announce = { said.append($0) }
        let items: [ItemData] = [
            .you(text: "Hi"), .turn(turn: turn()), .note(text: "The model did not answer.", problem: true),
        ]
        model.show(state(items))
        let ids = model.entries.map(\.id)
        let asked = model.questions
        said.removeAll()
        model.show(state(items))
        #expect(model.entries.map(\.id) == ids, "a view keeps its place when nothing changed")
        #expect(model.questions == asked, "no jump to the end")
        #expect(said.isEmpty, "a problem said once is not said again")
        model.show(state(items + [.you(text: "More")]))
        #expect(Array(model.entries.map(\.id).prefix(3)) == ids)
        #expect(model.entries.count == 4)
        #expect(model.questions == asked + 1, "only the new question counts")
    }

    @Test func aReloadThatChangedATurnKeepsItsPlace() async throws {
        let model = AssistantModel(mail: nil)
        model.show(state([.you(text: "Hi"), .turn(turn: turn(id: 1))]))
        let ids = model.entries.map(\.id)
        model.show(state([.you(text: "Hi"), .turn(turn: turn(id: 1, rows: [tool("search_mail")]))]))
        #expect(model.entries.map(\.id) == ids)
        guard case .turn(let data) = model.entries[1].kind else { Issue.record("no turn"); return }
        #expect(data.rows.count == 1, "the turn shows what Rust says now")
    }

    @Test func aClearedChatReloadsEmpty() async throws {
        let model = AssistantModel(mail: nil)
        model.show(state([.you(text: "Hi")]))
        model.show(state([]))
        #expect(model.entries.isEmpty)
    }

    @Test func anOlderModelSearchAnswerIsIgnored() async throws {
        let model = AssistantModel(mail: nil)
        let (gate, release) = AsyncStream<Void>.makeStream()
        var first = true
        model.menuLoader = { query in
            let mine = first
            first = false
            if mine { for await _ in gate { break } }
            return ModelMenuData(heading: mine ? "old" : "new", rows: [], note: nil)
        }
        let older = Task { await model.loadModels(query: "a") }
        try await Task.sleep(for: .milliseconds(50))
        await model.loadModels(query: "ab")
        release.yield()
        await older.value
        #expect(model.modelMenu?.heading == "new")
    }
}
