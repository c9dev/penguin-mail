import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// An event's popover on a demo core: Rust's rows, what the buttons do and
/// what a late answer may not.
@Suite(.serialized, .takesTurns) @MainActor
struct EventDetailsTests {
    func opened() async throws -> (CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        await model.open()
        try await until("the week") { model.page?.timed.isEmpty == false }
        return (model, mail)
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

    func spot(_ model: CalendarModel, _ title: String) throws -> EventSpotData {
        try #require(model.page?.timed.first { $0.block.title == title }?.block.spot)
    }

    @Test func aClickOpensThePopoverWithRustsRows() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.show(try spot(model, "Quarterly review"))
        let popover = try #require(model.popover)
        let details = popover.details
        #expect(details.title == "Quarterly review")
        #expect(details.calendar == "Design team")
        #expect(details.join?.title == "Join with Google Meet")
        #expect(popover.guestsShown.count == Int(details.guestsShown))
        #expect(popover.guestsShown.count < details.guests.count, "Show All has more to show")
        popover.showAllGuests = true
        #expect(popover.guestsShown.count == details.guests.count)
        #expect(details.files.first?.title == "Quarterly review deck")
        #expect(details.answers?.buttons.map(\.title) == ["Yes", "Maybe", "No"])
        #expect(details.focus == .answer)
        #expect(popover.notes == details.notesShort, "the notes start short")
        popover.showMoreNotes = true
        #expect(popover.notes == details.notes)
    }

    @Test func yesWithANoteSendsBoth() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let target = try spot(model, "Quarterly review")
        await model.show(target)
        let popover = try #require(model.popover)
        popover.note = "See you there"
        await popover.answer(.yes)
        #expect(model.popover == nil, "the popover goes once the answer is sent")
        try await until("Yes filled") {
            model.page != nil
        }
        var filled = false
        for _ in 0..<50 {
            let again = await model.details(target)
            filled = again?.answers?.buttons.contains { $0.filled && $0.kind == .yes } == true
            if filled { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        #expect(filled)
    }

    @Test func aLinkClosesThePopoverUnlessANoteIsTyped() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        var opened: [String] = []
        model.openURL = { opened.append($0) }
        let target = try spot(model, "Quarterly review")
        await model.show(target)
        let first = try #require(model.popover)
        first.open("https://meet.google.com/fernwood-quarterly")
        #expect(opened == ["https://meet.google.com/fernwood-quarterly"])
        #expect(model.popover == nil, "the link closes it")
        await model.show(target)
        let second = try #require(model.popover)
        second.note = "Running late"
        second.open("https://docs.example.com/quarterly-review")
        #expect(model.popover === second, "a typed note keeps it open")
    }

    @Test func aClosedPopoverDropsLateDetails() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let target = try spot(model, "Quarterly review")
        let asking = Task { await model.show(target) }
        // Rust is answering when the popover is closed.
        await Task.yield()
        model.closePopover()
        await asking.value
        #expect(model.popover == nil, "the late details open nothing")
    }

    @Test func rustAsksForAnEventAndItsPopoverOpens() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let target = try spot(model, "Quarterly review")
        model.reveal(target)
        try await until("the popover Rust asked for") { model.popover?.details.spot == target }
        try await until("its mail lookup is over") { true }
    }

    @Test func aGuestsPopoverRenders() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.show(try spot(model, "Quarterly review"))
        let popover = try #require(model.popover)
        popover.showAllGuests = true
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                EventPopoverView(model: popover).background(Color(nsColor: .windowBackgroundColor)),
                named: "event-popover-guest-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 340, height: 640))
            #expect(drawn > 800, "the popover draws its rows: \(drawn) inked pixels")
        }
    }

    @Test func anOrganizersPopoverRenders() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let lunch = try spot(model, "Lunch with Ana")
        try await editable(model, lunch)
        await model.show(lunch)
        let popover = try #require(model.popover)
        #expect(popover.details.edit && popover.details.delete == "Delete")
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                EventPopoverView(model: popover).background(Color(nsColor: .windowBackgroundColor)),
                named: "event-popover-organizer-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 340, height: 520))
            #expect(drawn > 800, "the popover draws its rows: \(drawn) inked pixels")
        }
    }
}
