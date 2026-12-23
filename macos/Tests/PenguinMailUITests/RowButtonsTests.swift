import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The buttons a row shows under the pointer: a press acts on that row
/// alone, and the second click of a double-click counts for nothing.
@Suite(.serialized, .takesTurns) @MainActor
struct RowButtonsTests {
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

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("the inbox") { model.listState == .loaded && model.rows.count >= 4 }
        return (model, mail)
    }

    @Test func trashOnAnotherRowLeavesTheOpenConversationOpen() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.doubleClickGap = .milliseconds(300)
        let open = model.rows[0].key
        let other = model.rows[1].key
        let third = model.rows[2].key
        model.select(thread: open)
        await model.pressRow(other, .trash)
        try await until("the row to go") { !model.rows.contains { $0.key == other } }
        #expect(model.selection == open, "the reader stays where they were")
        #expect(model.toastCanUndo)
        // The second click of a double-click lands on the row that moved
        // up, and takes nothing.
        await model.pressRow(third, .trash)
        try await Task.sleep(for: .milliseconds(400))
        #expect(model.rows.contains { $0.key == third })
        await model.undo()
        try await until("the row to come back") { model.rows.contains { $0.key == other } }
    }

    @Test func trashOnTheOpenRowMovesOnAndFlagFlagsIt() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.doubleClickGap = .zero
        let row = try #require(model.rows.first { !$0.flagged })
        await model.pressRow(row.key, .flag)
        try await until("the flag") { model.rows.contains { $0.key == row.key && $0.flagged } }
        let open = model.rows[0].key
        model.select(thread: open)
        await model.pressRow(open, .trash)
        try await until("the row to go") { !model.rows.contains { $0.key == open } }
        #expect(model.selection != open, "the window steps past what left")
    }
}
