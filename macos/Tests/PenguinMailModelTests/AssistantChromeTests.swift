import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// How the assistant sits in the app: the box's keys, the buttons, where
/// the chat shows, what the main window tells it, and the menu's key.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantChromeTests {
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

    @Test func returnSendsAndShiftReturnStartsALine() {
        #expect(AssistantModel.returnKey(shift: false, composing: false) == .send)
        #expect(AssistantModel.returnKey(shift: true, composing: false) == .newline)
    }

    @Test func markedTextDoesNotSendOnReturn() {
        #expect(AssistantModel.returnKey(shift: false, composing: true) == .passThrough)
        #expect(AssistantModel.returnKey(shift: true, composing: true) == .passThrough)
    }

    @Test func aQuestionDuringARunStaysInTheBox() async {
        let model = AssistantModel(mail: nil)
        var sent: [String] = []
        model.submitter = { text in
            sent.append(text)
            return true
        }
        #expect(await model.send("first") == true, "the box empties when the question went")
        model.apply(.running(running: true))
        #expect(await model.send("second") == false, "a turn runs, so the box keeps its text")
        #expect(await model.send("   ") == false, "nothing typed is nothing to send")
        model.apply(.running(running: false))
        #expect(sent == ["first"])
    }

    @Test func stopReplacesSendWhileRunning() {
        let model = AssistantModel(mail: nil)
        #expect(model.primary == .send)
        model.apply(.running(running: true))
        #expect(model.primary == .stop)
        model.apply(.running(running: false))
        #expect(model.primary == .send)
    }

    @Test func detachMovesThePaneAndDockBringsItBack() {
        let model = AssistantModel(mail: nil)
        var opened = 0
        var closed = 0
        model.openDetached = { opened += 1 }
        model.closeDetached = { closed += 1 }
        model.toggle()
        #expect(model.place == .docked)
        model.detach()
        #expect(model.place == .detached)
        #expect(opened == 1)
        model.detach()
        #expect(opened == 1, "already detached")
        model.dock()
        #expect(model.place == .docked, "the same chat, shown in one place")
        #expect(closed == 1)
        model.detach()
        model.detachedWindowClosed()
        #expect(model.place == .docked, "closing the window docks the chat instead of ending it")
        #expect(closed == 1, "the window was already gone")
        model.detach()
        model.hide()
        #expect(model.place == .hidden)
        #expect(closed == 2)
    }

    @Test func commandJTogglesTheAssistant() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        // Rust's shortcut table names the item and gives it its key.
        let menu = MenuModel(
            source: { mail.menuCommands() }, calendar: { [] }, assistant: { mail.assistantMenu() })
        #expect(menu.assistant.title == "Assistant")
        #expect(menu.assistant.key == KeyEquivalentData(key: "j", command: true, shift: false, option: false))
        let model = AssistantModel(mail: nil)
        model.toggle()
        #expect(model.place == .docked)
        model.toggle()
        #expect(model.place == .hidden)
        model.detach()
        var closed = 0
        model.closeDetached = { closed += 1 }
        model.toggle()
        #expect(model.place == .hidden, "Command-J hides a detached assistant too")
        #expect(closed == 1)
    }

    @Test func theModelMenuMarksTheCurrentModelAndSearches() async {
        let model = AssistantModel(mail: nil)
        var asked: [String] = []
        model.menuLoader = { query in
            asked.append(query)
            let rows = [
                ModelRowData(id: "a-model", caption: "A Model", chosen: true),
                ModelRowData(id: "other-model", caption: "Other Model", chosen: false),
            ].filter { query.isEmpty || $0.caption.localizedCaseInsensitiveContains(query) }
            return ModelMenuData(heading: "Local server", rows: rows, note: nil)
        }
        await model.loadModels()
        #expect(model.modelMenu?.rows.map(\.id) == ["a-model", "other-model"])
        #expect(model.modelMenu?.rows.first { $0.chosen }?.id == "a-model")
        await model.loadModels(query: "other")
        #expect(model.modelMenu?.rows.map(\.id) == ["other-model"])
        #expect(asked == ["", "other"])
    }

    @Test func closingTheWindowDuringALoadDropsTheModelList() async throws {
        let model = AssistantModel(mail: nil)
        var release: CheckedContinuation<Void, Never>?
        model.menuLoader = { _ in
            await withCheckedContinuation { release = $0 }
            return ModelMenuData(heading: "late", rows: [], note: nil)
        }
        let loading = Task { await model.loadModels() }
        try await until("the load to start") { release != nil }
        model.close()
        release?.resume()
        await loading.value
        #expect(model.modelMenu == nil, "the list arrived after the assistant closed")
    }

    @Test func theMainWindowReportsWhatItShows() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the list") { !main.rows.isEmpty }
        var heard: [OnScreenData] = []
        main.assistant.reporter = { heard.append($0) }
        let first = main.onScreen
        #expect(!first.mailbox.isEmpty, "the header's title")
        #expect(first.open == nil && first.selected.isEmpty)
        main.assistant.report(first)
        main.assistant.report(first)
        #expect(heard == [first], "the same report says nothing twice")
        let row = try #require(main.rows.first)
        main.select(thread: row.key)
        let now = main.onScreen
        #expect(now.open?.key == row.key)
        #expect(now.open?.subject == row.subject)
        main.assistant.report(now)
        #expect(heard.count == 2)
    }

    @Test func theToolsSwitchesApplyToTheNextQuestion() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = AssistantModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.start()
        #expect(model.words?.tools.count == 2, "MCP Servers, then Skills")
        model.setTools(mcp: true, skills: false)
        // Rust holds the switches: reading its state back shows them.
        model.apply(.running(running: false))
        await model.reload()
        #expect(model.mcp && !model.skills)
        model.setTools(mcp: false, skills: true)
        await model.reload()
        #expect(!model.mcp && model.skills)
    }

    @Test func attachingTwiceTheSameFileAddsOneChip() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = AssistantModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.start()
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("notes-\(UUID().uuidString).txt")
        try "hello".write(to: file, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: file) }
        model.attach([file.path])
        try await until("the chip") { model.chips.count == 1 }
        model.attach([file.path])
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.chips.count == 1)
        #expect(model.chips.first?.name == file.lastPathComponent)
        model.unattach(0)
        try await until("the chip to go") { model.chips.isEmpty }
    }

    @Test func aLinkAsksBeforeItOpens() {
        let model = AssistantModel(mail: nil)
        var opened: [URL] = []
        model.openLink = { opened.append($0) }
        let url = URL(string: "https://example.test/a?b=c")!
        model.link(clicked: url)
        #expect(model.pendingLink == url)
        #expect(opened.isEmpty, "nothing opens before the person says yes")
        model.cancelLink()
        #expect(model.pendingLink == nil && opened.isEmpty)
        model.link(clicked: url)
        model.confirmLink()
        #expect(opened == [url])
        #expect(model.pendingLink == nil)
    }

    @Test func closingTheDetachedWindowDocksTheChat() {
        let model = AssistantModel(mail: nil)
        model.apply(.added(item: .you(text: "Archive the receipts")))
        model.apply(.running(running: true))
        model.detach()
        model.detachedWindowClosed()
        #expect(model.place == .docked)
        #expect(model.entries.count == 1 && model.running, "the chat goes on, in the main window")
    }

    @Test func theQuestionBeingTypedSurvivesDetachAndDock() {
        let model = AssistantModel(mail: nil)
        model.draft = "Which newsletters do I get?"
        model.detach()
        #expect(model.draft == "Which newsletters do I get?", "the detached window draws the same box")
        model.dock()
        #expect(model.draft == "Which newsletters do I get?")
    }
}
