import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Hands the core's events to the main model, as the app's relay does.
private final class Relay: EngineListener, @unchecked Sendable {
    @MainActor weak var model: MainModel?

    func changed(event: EngineEvent) {
        Task { @MainActor in self.model?.engineChanged(event) }
    }
}

/// Tasks beside the mail and in the calendar, and the keys of their page.
/// With `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct MailTasksTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(30)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func opened() async throws -> (MainModel, PenguinMail) {
        let relay = Relay()
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: relay)
        let model = MainModel(mail: mail)
        relay.model = model
        await model.start()
        return (model, mail)
    }

    /// Opens a conversation the demo made a task from.
    func openMarked(_ model: MainModel) async throws -> ThreadRow {
        model.select(mailbox: .unified(standard: .inbox))
        try await until("a marked row") { model.rows.contains { model.hasTask($0.key) } }
        let row = try #require(model.rows.first { model.hasTask($0.key) })
        model.select(thread: row.key)
        try await until("its strips") { !model.conversation.taskStrips.isEmpty }
        return row
    }

    func showTasks(_ model: MainModel) async throws {
        await model.spaces.show(.tasks)
        try await until("the space") { model.spaces.shown == .tasks }
        await model.tasks.open()
        try await until("the tasks") { model.tasks.page?.rows.isEmpty == false }
    }

    func press(_ characters: String, code: UInt16 = 0, command: Bool = false) -> KeyPressData {
        KeyPressData(
            keyCode: code, characters: characters, command: command, shift: false, option: false, control: false)
    }

    @Test func aTaskMadeFromAMessageIsSaidMarkedAndTakenBack() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = try await openMarked(model)
        let conversation = model.conversation
        let before = conversation.taskStrips.count
        #expect(model.hasTask(row.key), "its row carries the mark")
        #expect(conversation.addTaskTitle == "Task Added")
        await conversation.beginTask()
        let form = try #require(conversation.newTask)
        #expect(form.canAdd)
        form.title = "   "
        #expect(!form.canAdd, "a task needs a name")
        form.title = "Ask about trains"
        await conversation.addTask()
        #expect(conversation.newTask == nil)
        try await until("the strip") { conversation.taskStrips.count == before + 1 }
        try await until("the toast") { model.toast == "Added “Ask about trains”" && model.toastCanUndo }
        await model.undo()
        try await until("the strip gone") { conversation.taskStrips.count == before }
    }

    @Test func turningTasksOffLeavesTheSpaceAndKeepsItsTasks() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = try await openMarked(model)
        let strips = model.conversation.taskStrips
        try await showTasks(model)
        let settings = try await mail.openSettings()
        #expect(try await settings.setSwitch(key: "tasks-enabled", on: false))
        try await until("Mail without Tasks") {
            model.spaces.shown == .mail && !model.spaces.toggles.contains { $0.kind == .tasks }
                && model.menu.command(.addTask) == nil
        }
        await model.spaces.show(.tasks)
        #expect(model.spaces.shown == .mail)
        #expect(try await mail.taskStrips(key: row.key).isEmpty)
        #expect(try await settings.setSwitch(key: "tasks-enabled", on: true))
        try await until("the Tasks toggle") { model.spaces.toggles.contains { $0.kind == .tasks } }
        #expect(try await mail.taskStrips(key: row.key) == strips)
    }

    @Test func mailCommandsRestWhileTasksShow() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = try await openMarked(model)
        try await until("Archive") { model.menuIsOn(.archive) && model.menuIsOn(.addTask) }
        try await showTasks(model)
        #expect(!model.menuIsOn(.archive) && !model.menuIsOn(.addTask))
        await model.runMenu(.archive)
        #expect(model.rows.contains { $0.key == row.key }, "a hidden conversation is not archived")
        try await leaveOnMail(model.spaces)
    }

    @Test func undoOverTasksLeavesHiddenMailAlone() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        _ = try await openMarked(model)
        await model.perform(.archive)
        try await until("the toast") { model.toast != nil && model.toastCanUndo }
        try await showTasks(model)
        #expect(model.actionCanUndo, "its toast is still up")
        model.dismissToast()
        #expect(!model.actionCanUndo, "nothing on screen says what would come back")
        try await leaveOnMail(model.spaces)
        #expect(model.actionCanUndo)
    }

    @Test func theLetterKeysReachThePage() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await showTasks(model)
        #expect(model.letter(press("n"), typing: false))
        #expect(model.tasks.entryWanted)
        #expect(!model.letter(press("n"), typing: true), "typed in a field it is a letter")
        let asked = model.tasks.searchRequested
        #expect(model.letter(press("f", command: true), typing: false))
        #expect(model.tasks.searchRequested == asked + 1)
        await model.runLetter(.search)
        #expect(model.tasks.searchRequested == asked + 2, "the slash searches the space on screen")
        #expect(!model.searching)
        try await leaveOnMail(model.spaces)
    }

    @Test func aRingInTheCalendarTicksAndANameOpensTheTask() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.spaces.show(.calendar)
        await model.calendar.open()
        model.calendar.setView(.day)
        // On a Tuesday the week still on screen starts with yesterday's task.
        try await until("today's Tasks row") {
            model.calendar.page?.days.count == 1 && model.calendar.page?.tasks.first?.shown.isEmpty == false
        }
        let task = try #require(model.calendar.page?.tasks.first?.shown.first)
        model.calendar.tick(task: task.id)
        try await until("it goes") {
            model.calendar.page?.tasks.first?.shown.contains { $0.id == task.id } != true
        }
        try await until("the toast") { model.toastCanUndo }
        await model.undo()
        try await until("it comes back") {
            model.calendar.page?.tasks.first?.shown.contains { $0.id == task.id } == true
        }
        await model.calendar.side.tasks(on: false)
        try await until("no Tasks row") { model.calendar.page?.tasks.isEmpty == true }
        #expect(model.calendar.sidebar?.tasks == false)
        await model.calendar.side.tasks(on: true)
        try await until("the row again") { model.calendar.page?.tasks.isEmpty == false }
        model.calendar.show(task: task.id)
        try await until("its pane") { model.spaces.shown == .tasks && model.tasks.page?.open?.id == task.id }
        try await leaveOnMail(model.spaces)
    }

    // MARK: Keys in a window

    func key(_ characters: String, _ code: UInt16, in window: NSWindow) throws {
        for kind in [NSEvent.EventType.keyDown, .keyUp] {
            let event = try #require(
                NSEvent.keyEvent(
                    with: kind, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: window.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
            window.sendEvent(event)
        }
    }

    func find<V: NSView>(_ kind: V.Type, in view: NSView, _ wanted: (V) -> Bool = { _ in true }) -> V? {
        if let found = view as? V, wanted(found) { return found }
        for child in view.subviews {
            if let found = find(kind, in: child, wanted) { return found }
        }
        return nil
    }

    @Test func spaceDeleteAndEscapeActOnTheRowAndNotOnTypedText() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = TasksModel(mail: mail)
        model.linger = .milliseconds(50)
        await model.open()
        try await until("the tasks") { model.page?.rows.count == 5 }
        let host = NSHostingView(rootView: TasksContent(tasks: model).frame(width: 1100, height: 700))
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil; model.close(); mail.close() }
        try await until("the list") { find(NSTableView.self, in: host) != nil }

        // Typed in the entry, Space and Delete are text.
        let id = try #require(model.page?.rows.first { $0.title.hasPrefix("Book the boiler") }?.id)
        model.open(id)
        try await until("the pane") { model.page?.open?.id == id }
        let entry = try #require(
            find(NSTextField.self, in: host) { $0.isEditable && $0.stringValue.isEmpty })
        #expect(window.makeFirstResponder(entry))
        try key("a", 0, in: window)
        try key(" ", 49, in: window)
        try key("b", 11, in: window)
        try key("\u{7f}", 51, in: window)
        try await until("the typed words") { model.entry == "a " }
        await model.settled()
        #expect(model.page?.rows.count == 5 && model.page?.open?.done == false, "nothing was ticked or deleted")
        // Escape empties the entry first.
        try key("\u{1b}", 53, in: window)
        try await until("an empty entry") { model.entry.isEmpty }
        #expect(model.page?.open?.id == id, "the pane stays")

        // On the row, they act on the task.
        let table = try #require(find(NSTableView.self, in: host))
        #expect(window.makeFirstResponder(table))
        try await Task.sleep(for: .milliseconds(100))
        try key(" ", 49, in: window)
        try await until("the tick") { model.page?.rows.contains { $0.id == id } == false }
        await model.undo()
        try await until("the row back") { model.page?.rows.contains { $0.id == id } == true }
        model.open(id)
        try await until("the pane again") { model.page?.open?.id == id }
        #expect(window.makeFirstResponder(try #require(find(NSTableView.self, in: host))))
        try await Task.sleep(for: .milliseconds(100))
        try key("\u{1b}", 53, in: window)
        try await until("the pane closed") { model.page?.open == nil }
        model.open(id)
        try await until("the pane once more") { model.page?.open?.id == id }
        #expect(window.makeFirstResponder(try #require(find(NSTableView.self, in: host))))
        try await Task.sleep(for: .milliseconds(100))
        try key("\u{7f}", 51, in: window)
        try await until("the row deleted") { model.page?.rows.contains { $0.id == id } == false }
    }

    // MARK: Pictures

    @Test func newTaskTheStripsAndTheRingsRender() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        _ = try await openMarked(model)
        await model.conversation.beginTask()
        let form = try #require(model.conversation.newTask)
        await model.calendar.open()
        try await until("the week") { model.calendar.page?.tasks.isEmpty == false }
        let week = try #require(model.calendar.page)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let name = dark ? "dark" : "light"
            let popover = NewTaskView(form: form, add: {}, cancel: {})
                .background(Color(nsColor: .windowBackgroundColor))
            #expect(
                try pictures.render(
                    popover, named: "new-task-\(name)", dark: dark, size: CGSize(width: 340, height: 380)) > 500)
            let strips = TaskStrips(conversation: model.conversation)
                .background(Color(nsColor: .windowBackgroundColor))
            #expect(
                try pictures.render(
                    strips, named: "task-strips-\(name)", dark: dark, size: CGSize(width: 700, height: 130)) > 500)
            let lane = TaskLaneView(days: week.tasks, columnWidth: 140, model: model.calendar)
                .background(Color(nsColor: .windowBackgroundColor))
            #expect(
                try pictures.render(
                    lane, named: "task-lane-\(name)", dark: dark, size: CGSize(width: 980, height: 100)) > 200)
        }
        model.conversation.newTask = nil
    }
}
