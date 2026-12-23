import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The Tasks page on a demo core. With `PENGUIN_RENDER_DIR` set its
/// pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct TasksTests {
    func opened() async throws -> (TasksModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = TasksModel(mail: mail)
        await model.open()
        try await until("the tasks") { model.page?.rows.count == 5 }
        return (model, mail)
    }

    func row(_ model: TasksModel, _ start: String) -> TaskRowData? {
        model.page?.rows.first { $0.title.hasPrefix(start) }
    }

    @Test func theEntrySaysWhatItReadAndEmptiesOnceTheTaskIsMade() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.entry = "Call the bank 10:00 #work"
        try await until("the chips") { model.chips.count == 3 }
        #expect(model.chips.last?.text == "Work")
        model.add()
        try await until("the task") { row(model, "Call the bank") != nil }
        try await until("an empty entry") { model.entry.isEmpty && model.chips.isEmpty }
        try await until("the lane") { model.canUndo }
        await model.undo()
        try await until("the task gone") { row(model, "Call the bank") == nil }
    }

    @Test func aTickedRowGoesAfterAMomentAndUndoKeepsIt() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.linger = .milliseconds(150)
        let id = try #require(row(model, "Book the boiler")?.id)
        model.tick(id)
        try await until("the tick") { row(model, "Book the boiler")?.leaving == true }
        try await until("the row gone") { row(model, "Book the boiler") == nil }
        await model.undo()
        try await until("the row back") { row(model, "Book the boiler")?.done == false }
        // An Undo before the row went leaves it where it is.
        model.linger = .milliseconds(400)
        model.tick(id)
        try await until("the tick") { row(model, "Book the boiler")?.leaving == true }
        try await until("the lane") { model.lane?.words.contains("boiler") == true }
        await model.undo()
        try await until("the row whole") { row(model, "Book the boiler")?.leaving == false }
        try await Task.sleep(for: .milliseconds(600))
        #expect(row(model, "Book the boiler")?.done == false)
    }

    @Test func textTypedInThePaneIsSavedBeforeAnotherTaskOpens() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.pause = .seconds(60)
        let (first, second) = (try #require(row(model, "Book the boiler")?.id), try #require(row(model, "Water")?.id))
        model.open(first)
        try await until("the pane") { model.page?.open?.id == first }
        model.notes = "Ask for a morning"
        model.title = "Book the boiler man"
        model.open(second)
        try await until("the other task") { model.page?.open?.id == second }
        #expect(model.title.hasPrefix("Water") && model.notes.isEmpty, "its own text shows")
        model.open(first)
        try await until("the first again") { model.page?.open?.id == first }
        #expect(model.notes == "Ask for a morning")
        #expect(model.title == "Book the boiler man")
    }

    @Test func aStepTypedButNotEnteredIsAddedAsTheTaskLeavesOrThePageCloses() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let (first, second) = (try #require(row(model, "Book the boiler")?.id), try #require(row(model, "Water")?.id))
        model.open(first)
        try await until("the pane") { model.page?.open?.id == first }
        let before = model.page?.open?.steps.count ?? 0
        model.step = "Find the manual"
        model.open(second)
        try await until("the other task") { model.page?.open?.id == second }
        #expect(model.step.isEmpty, "the other task's line starts empty")
        model.open(first)
        try await until("the step") { model.page?.open?.steps.count == before + 1 }
        #expect(model.page?.open?.steps.last?.title == "Find the manual")
        model.step = "Call them"
        model.close()
        await model.settled()
        let again = TasksModel(mail: mail)
        defer { again.close() }
        await again.open()
        again.open(first)
        try await until("the step the close added") { again.page?.open?.steps.count == before + 2 }
    }

    @Test func aDrawingDoesNotTakeTextStillBeingTyped() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.pause = .seconds(60)
        let id = try #require(row(model, "Book the boiler")?.id)
        model.open(id)
        try await until("the pane") { model.page?.open?.id == id }
        model.notes = "half a wor"
        model.dayChanged()
        await model.settled()
        try await Task.sleep(for: .milliseconds(100))
        #expect(model.notes == "half a wor")
        model.title = "   "
        model.endTitle()
        #expect(model.title == "Book the boiler service", "an empty name goes back")
    }

    @Test func theMessageOfATaskOpensInMail() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        var asked: (ThreadKey, Bool)?
        model.openMail = { asked = ($0, $1) }
        model.openMessage(try #require(row(model, "Send Priya")?.id), reply: true)
        try await until("the conversation") { asked != nil }
        #expect(asked?.1 == true)
    }

    @Test func aListIsMadeRenamedAndDeleted() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.naming = TaskListNaming()
        model.rename(to: "Garden")
        try await until("the list") { model.page?.title == "Garden" }
        #expect(model.naming == nil)
        guard case .list(let id) = model.page?.filter else { Issue.record("no list on screen"); return }
        model.naming = TaskListNaming(list: id, name: "Garden")
        model.rename(to: "Greenhouse")
        try await until("its new name") { model.page?.title == "Greenhouse" }
        model.delete(list: id)
        try await until("it goes at once, with nothing in it") { model.page?.lists.count == 5 }
        #expect(model.deleting == nil)
        let work = try #require(model.page?.lists.first { $0.label == "Work" })
        guard case .list(let full) = work.filter else { return }
        model.delete(list: full)
        try await until("the question") { model.deleting != nil }
        model.answerDelete(false)
        await model.settled()
        #expect(model.page?.lists.count == 5)
    }

    @Test func aPauseInTheNameKeepsTheSpaceJustTyped() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.pause = .milliseconds(20)
        let id = try #require(row(model, "Book the boiler")?.id)
        model.open(id)
        try await until("the pane") { model.page?.open?.id == id }
        model.title = "Call the bank "
        try await until("the save") { model.page?.open?.title == "Call the bank" }
        await model.settled()
        #expect(model.title == "Call the bank ", "the cursor stands after the space")
        model.title += "Friday"
        try await until("the whole name") { model.page?.open?.title == "Call the bank Friday" }
        #expect(model.title == "Call the bank Friday")
    }

    @Test func aSecondReturnMakesNoSecondTask() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.entry = "Call the bank"
        model.add()
        #expect(model.entry.isEmpty, "the next task can be typed at once")
        model.add()
        await model.settled()
        try await until("the task") { row(model, "Call the bank") != nil }
        #expect(model.page?.rows.filter { $0.title == "Call the bank" }.count == 1)
        // Words that made no task come back.
        mail.close()
        model.entry = "Call again"
        model.add()
        await model.settled()
        #expect(model.entry == "Call again")
    }

    @Test func aTaskAskedForWhileThePageOpensIsShown() async throws {
        let (first, mail) = try await opened()
        let id = try #require(row(first, "Book the boiler")?.id)
        first.close()
        await first.settled()
        let model = TasksModel(mail: mail)
        defer { model.close(); mail.close() }
        let opening = Task { await model.open() }
        await Task.yield()
        await model.show(task: id)
        await opening.value
        try await until("the pane") { model.page?.open?.id == id }
    }

    @Test func aPageThatClosesSavesWhatWasTyped() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        model.pause = .seconds(60)
        let id = try #require(row(model, "Book the boiler")?.id)
        model.open(id)
        try await until("the pane") { model.page?.open?.id == id }
        model.notes = "Ask for a morning"
        model.close()
        await model.settled()
        let again = TasksModel(mail: mail)
        defer { again.close() }
        await again.open()
        again.open(id)
        try await until("the pane again") { again.page?.open?.id == id }
        #expect(again.notes == "Ask for a morning")
    }

    @Test func theDemoTasksRender() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.entry = "Call the bank Friday 10:00 #work"
        try await until("the chips") { model.chips.count == 3 }
        model.open(try #require(row(model, "Send Priya")?.id))
        try await until("the pane") { model.page?.open != nil }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let name = dark ? "dark" : "light"
            let page = HStack(spacing: 0) {
                TaskLists(tasks: model).frame(width: 250)
                Divider()
                TasksContent(tasks: model)
            }
            .background(Color(nsColor: .windowBackgroundColor))
            let drawn = try pictures.render(
                page, named: "tasks-\(name)", dark: dark, size: CGSize(width: 1250, height: 820))
            #expect(drawn > 3000, "the page draws: \(drawn) inked pixels")
        }
    }
}
