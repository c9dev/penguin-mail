import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Moving events and creating them quickly on a demo core: the drop, its
/// question, the nudge, and the popover a drag across empty time opens.
@Suite(.serialized, .takesTurns) @MainActor
struct EventDragTests {
    func opened() async throws -> (MainModel, CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        await main.start()
        await main.calendar.open()
        try await until("the week") { main.calendar.page?.timed.isEmpty == false }
        return (main, main.calendar, mail)
    }

    /// The Dentist block once the calendar list arrived and it may be dragged.
    func dentist(_ model: CalendarModel) async throws -> EventBlockData {
        try await until("a draggable Dentist") {
            model.page?.timed.contains { $0.block.title == "Dentist" && $0.block.movable } == true
        }
        return try #require(model.page?.timed.first { $0.block.title == "Dentist" && $0.block.movable }?.block)
    }

    func hour(_ n: Int64) -> Int64 { n * 3_600_000 }

    @Test func aDropAsksRustAndKeepsTheCardWhereItLanded() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        let to = EventSpanData(start: block.spot.start + hour(2), end: block.end + hour(2), allDay: false)
        let moving = Task { await model.move(block.spot, to: to) }
        try await until("Rust's question") { main.eventChanges.question != nil }
        #expect(model.landed[block.spot] == to, "the card stays where it landed while Rust asks")
        #expect(!model.draggable(block), "a second drag would start from the old time")
        let question = try #require(main.eventChanges.question)
        await main.eventChanges.answer(question.defaultResponse)
        #expect(await moving.value == .done)
        try await until("the card at its new time") {
            model.page?.timed.contains { $0.block.title == "Dentist" && $0.block.spot.start == to.start } == true
        }
        #expect(model.landed.isEmpty, "the page draws it there now")
        let there = try #require(model.page?.timed.first { $0.block.title == "Dentist" && $0.block.spot.start == to.start })
        #expect(model.draggable(there.block))
        try await until("the offer") { main.eventChanges.offer != nil }
    }

    @Test func aResizeThatKeepsTheStartIsNotLeftWhereItLanded() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        // Stretching the bottom edge keeps the spot, so the page names the
        // same one before and after; the card must still go home.
        let to = EventSpanData(start: block.spot.start, end: block.end + hour(1), allDay: false)
        let moving = Task { await model.move(block.spot, to: to) }
        try await until("Rust's question") { main.eventChanges.question != nil }
        let question = try #require(main.eventChanges.question)
        await main.eventChanges.answer(question.defaultResponse)
        #expect(await moving.value == .done)
        try await until("the longer card") {
            model.page?.timed.contains { $0.block.title == "Dentist" && $0.block.end == to.end } == true
        }
        try await until("the landing to be let go") { model.landed[block.spot] == nil }
    }

    @Test func anEdgeDragStaysInItsColumnAndNeverTurnsAllDay() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        let days = try #require(model.page?.days.map(\.day))
        let measure = GridMeasure(gutter: 50, width: 100, hour: 48, viewportTop: 40, scrollY: 0, days: days)
        let home = try #require(days.firstIndex { dragInstant(day: $0, hours: 0) <= block.spot.start && block.spot.start < dragInstant(day: $0, hours: 24) })
        let height: CGFloat = 60
        // The press is on the bottom edge: it stretches the end.
        let bottom = TimedDrag(
            block: block, pressInCard: CGPoint(x: 10, y: height - 2), cardHeight: height,
            pointer: block.end, column: home)
        let sideways = CGPoint(x: measure.gutter + measure.width * CGFloat(min(home + 2, days.count - 1)) + 20, y: 300)
        let landed = bottom.landing(at: sideways, in: measure)
        let (from, to) = measure.bounds(ofColumn: home)
        #expect(landed.start == block.spot.start, "the start stays")
        #expect(landed.end > from && landed.end <= to, "the end settles in the column the drag began in")
        #expect(!landed.allDay)
        // The press is on the top edge and the pointer leaves the hours.
        let top = TimedDrag(
            block: block, pressInCard: CGPoint(x: 10, y: 1), cardHeight: height,
            pointer: block.spot.start, column: home)
        let above = top.landing(at: CGPoint(x: measure.gutter + measure.width * CGFloat(home) + 20, y: 10), in: measure)
        #expect(!above.allDay, "only the body goes to the strip")
        #expect(above.end == block.end)
        // The body still can.
        let body = TimedDrag(
            block: block, pressInCard: CGPoint(x: 10, y: height / 2), cardHeight: height,
            pointer: block.spot.start, column: home)
        #expect(body.landing(at: CGPoint(x: measure.gutter + measure.width * CGFloat(home) + 20, y: 10), in: measure).allDay)
    }

    @Test func aCanceledMoveSpringsBack() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        let to = EventSpanData(start: block.spot.start + hour(1), end: block.end + hour(1), allDay: false)
        let moving = Task { await model.move(block.spot, to: to) }
        try await until("Rust's question") { main.eventChanges.question != nil }
        await main.eventChanges.cancelQuestion()
        #expect(await moving.value == .canceled)
        #expect(model.landed[block.spot] == nil, "the card goes back")
    }

    @Test func aPressRustCallsAClickOpensThePopover() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        #expect(model.release(block.spot, dx: 20, dy: 0) == false, "a drag is not a click")
        #expect(model.popover == nil)
        #expect(model.release(block.spot, dx: 2, dy: 3), "Rust calls it a click")
        try await until("the popover") { model.popover?.details.spot == block.spot }
        #expect(model.focused == block.spot, "and the block has the focus")
    }

    @Test func aDragAcrossEmptyTimeOpensQuickCreateOnRustsSpan() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let day = try #require(model.page?.days.first?.day)
        let at = dragInstant(day: day, hours: 14)
        // The hand strays a few minutes either side; Rust makes whole quarter hours.
        let span = dragSelection(a: at + 3 * 60_000, b: at + 40 * 60_000)
        #expect(span.start == at && span.end == at + 45 * 60_000)
        await model.openQuick(span: span)
        let quick = try #require(model.quick)
        #expect(model.ghost == span, "a ghost block marks the span")
        #expect(quick.data.ghost == span)
        #expect(!quick.when.isEmpty)
        #expect(!quick.calendars.isEmpty)
        model.closeQuick()
        #expect(model.quick == nil && model.ghost == nil)
    }

    @Test func returnSavesTheTitledEvent() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let day = try #require(model.page?.days.first?.day)
        let at = dragInstant(day: day, hours: 15)
        try await until("the calendar list") { model.sidebar?.accounts.contains { !$0.rows.isEmpty } == true }
        await model.openQuick(span: EventSpanData(start: at, end: at + hour(1), allDay: false))
        let quick = try #require(model.quick)
        #expect(await quick.save() == nil, "no title, nothing to write")
        quick.title = "Planning sync"
        #expect(await quick.save() == .done)
        #expect(model.quick == nil, "the popover goes")
        try await until("the new event") {
            model.page?.timed.contains { $0.block.title == "Planning sync" && $0.block.spot.start == at } == true
        }
    }

    @Test func shiftDownNudgesTheFocusedBlock() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        await main.spaces.show(.calendar)
        defer { Task { try? await leaveOnMail(main.spaces) } }
        let block = try await dentist(model)
        model.focus(block.spot)
        let press = KeyPressData(
            keyCode: 125, characters: "\u{F701}", command: false, shift: true, option: false, control: false)
        #expect(model.letter(press, typing: false), "Rust knows the key")
        try await until("the card moved") {
            model.landed[block.spot]?.start == block.spot.start + 15 * 60_000
        }
        // The run goes out as one move after the quiet second; turn it down.
        try await until("Rust's question") { main.eventChanges.question != nil }
        await main.eventChanges.cancelQuestion()
        try await until("the card back") { model.landed[block.spot] == nil }
    }

    @Test func aClosedQuickCreateDropsItsAnswer() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let day = try #require(model.page?.days.first?.day)
        let at = dragInstant(day: day, hours: 14)
        let held = AsyncStream<Void>.makeStream()
        let answer = QuickEventData(
            token: 77, when: "when", ghost: nil,
            calendars: [QuickCalendarData(name: "Personal", account: nil, color: "", spoken: "Personal", types: [])],
            picked: 0, placeholder: "Add title")
        model.quickOpener = { _, _, _, _ in
            for await _ in held.stream { break }
            return answer
        }
        let opening = Task {
            await model.openQuick(span: EventSpanData(start: at, end: at + hour(1), allDay: false))
        }
        await Task.yield()
        model.close()
        held.continuation.yield()
        await opening.value
        #expect(model.quick == nil, "the popover of a page that closed does not open")
        #expect(model.ghost == nil)
    }

    @Test func aDropAnsweredAfterTheWindowClosedMovesNothingOnScreen() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let block = try await dentist(model)
        let first = EventSpanData(start: block.spot.start + hour(1), end: block.end + hour(1), allDay: false)
        let second = EventSpanData(start: block.spot.start + hour(2), end: block.end + hour(2), allDay: false)
        let held = AsyncStream<EventChangeOutcome>.makeStream()
        model.mover = { _, _ in
            for await outcome in held.stream { return outcome }
            return .failed
        }
        let old = Task { await model.move(block.spot, to: first) }
        await Task.yield()
        // The window closes and opens again, and the person drags the card once more.
        model.close()
        await model.open()
        try await until("the week again") { model.page?.timed.isEmpty == false }
        let held2 = AsyncStream<EventChangeOutcome>.makeStream()
        model.mover = { _, _ in
            for await outcome in held2.stream { return outcome }
            return .failed
        }
        let new = Task { await model.move(block.spot, to: second) }
        await Task.yield()
        #expect(model.landed[block.spot] == second)
        // The first drop's answer arrives late: a turned-down move of a page that is gone.
        held.continuation.yield(.canceled)
        #expect(await old.value == .closed)
        #expect(model.landed[block.spot] == second, "the new drag's card stays where it landed")
        held2.continuation.yield(.done)
        _ = await new.value
    }

    @Test func quickCreateRenders() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let day = try #require(model.page?.days.first?.day)
        let at = dragInstant(day: day, hours: 14)
        try await until("the calendar list") { model.sidebar?.accounts.contains { !$0.rows.isEmpty } == true }
        await model.openQuick(span: EventSpanData(start: at, end: at + hour(1), allDay: false))
        let quick = try #require(model.quick)
        quick.title = "Planning sync"
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                QuickEventPopover(quick: quick).background(Color(nsColor: .windowBackgroundColor)),
                named: "quick-create-\(dark ? "dark" : "light")", dark: dark, size: CGSize(width: 280, height: 190))
            #expect(drawn > 500, "quick create draws its rows: \(drawn) inked pixels")
        }
    }
}
