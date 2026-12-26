import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Changing events on a demo core: the question, Undo and what a turned
/// down change says.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarChangesTests {
    func opened() async throws -> (MainModel, CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        await main.start()
        await main.calendar.open()
        try await until("the week") { main.calendar.page?.timed.isEmpty == false }
        return (main, main.calendar, mail)
    }

    /// Until the calendar list arrives Rust takes every calendar for a
    /// read-only one, so an event has no Delete yet and a delete is left
    /// unanswered. Waits for the Delete.
    func editable(_ model: CalendarModel, _ spot: EventSpotData) async throws {
        for _ in 0..<1200 {
            if await model.details(spot)?.delete != nil { return }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func has(_ model: CalendarModel, _ spot: EventSpotData) -> Bool {
        model.page?.timed.contains { $0.block.spot == spot } == true
    }

    @Test func deleteShowsRustsUndoAndUndoPutsTheEventBack() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let spot = try #require(model.page?.timed.first { $0.block.title == "Dentist" }?.block.spot)
        try await editable(model, spot)
        let outcome = await model.delete(spot)
        #expect(outcome == .done)
        try await until("Rust's offer") { main.eventChanges.offer != nil }
        #expect(main.toast == "Deleted “Dentist”", "the toast says it in Rust's words")
        #expect(main.toastButton?.title == "Undo")
        try await until("the week without it") { !has(model, spot) }
        main.toastButton?.action()
        try await until("the week with it") { has(model, spot) }
        try await until("the offer to end") { main.eventChanges.offer == nil }
    }

    @Test func commandZInTheCalendarTakesTheChangeBack() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        await main.spaces.show(.calendar)
        defer { Task { await main.spaces.show(.mail) } }
        let spot = try #require(model.page?.timed.first { $0.block.title == "Dentist" }?.block.spot)
        try await editable(model, spot)
        #expect(await model.delete(spot) == .done)
        try await until("Rust's offer") { main.eventChanges.offer != nil }
        try await until("the week without it") { !has(model, spot) }
        let press = KeyPressData(
            keyCode: 6, characters: "z", command: true, shift: false, option: false, control: false)
        #expect(main.letter(press, typing: false), "the calendar takes the key")
        try await until("the week with it") { has(model, spot) }
        await main.spaces.show(.mail)
    }

    @Test func theQuestionShowsRustsButtonsAndEscapeGivesItsCloseResponse() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let spot = try #require(model.page?.timed.filter { $0.block.title == "Lunch with Ana" }.map(\.block.spot).min { $0.account < $1.account })
        try await editable(model, spot)
        let deleting = Task { await model.delete(spot) }
        try await until("the question") { main.eventChanges.question != nil }
        let question = try #require(main.eventChanges.question)
        #expect(question.heading == "Delete “Lunch with Ana”?")
        #expect(question.responses.contains { $0.look == .destructive })
        #expect(question.closeResponse == "cancel")
        await main.eventChanges.cancelQuestion()
        #expect(main.eventChanges.question == nil)
        #expect(await deleting.value == .canceled, "Escape is Cancel and nothing is written")
        #expect(has(model, spot))
    }

    @Test func aTurnedDownChangeOffersShowEvent() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let spot = try #require(model.page?.timed.first { $0.block.title == "Quarterly review" }?.block.spot)
        let bridge = CalendarChangesBridge(main.eventChanges)
        bridge.turnedDown(line: "Google turned down a change to “Quarterly review”", spot: spot)
        try await until("the toast") { main.toast == "Google turned down a change to “Quarterly review”" }
        #expect(main.toastButton?.title == "Show Event")
        main.toastButton?.action()
        try await until("the popover") { model.popover?.details.spot == spot }
        try await leaveOnMail(main.spaces)
    }

    @Test func aClosedWindowLeavesNoQuestionUp() async throws {
        let (main, model, mail) = try await opened()
        defer { mail.close() }
        let spot = try #require(model.page?.timed.filter { $0.block.title == "Lunch with Ana" }.map(\.block.spot).min { $0.account < $1.account })
        try await editable(model, spot)
        let deleting = Task { await model.delete(spot) }
        try await until("the question") { main.eventChanges.question != nil }
        main.stop()
        #expect(main.eventChanges.question == nil, "closing the window takes it down")
        _ = await deleting.value
        let bridge = CalendarChangesBridge(main.eventChanges)
        bridge.undoOffered(undo: CalendarUndoData(token: 99, line: "late", seconds: 10))
        try await Task.sleep(for: .milliseconds(200))
        #expect(main.eventChanges.offer == nil, "an offer after the close is not shown")
    }
}
