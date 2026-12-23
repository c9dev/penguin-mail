import Foundation
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import Testing

@testable import PenguinMailUI

/// Waits, a little at a time, until `done` holds.
@MainActor
func until(_ what: String, seconds: Int = 60, _ done: @MainActor () -> Bool) async throws {
    let limit = ContinuousClock.now + .seconds(seconds)
    while !done() {
        if ContinuousClock.now > limit {
            Issue.record("timed out waiting for \(what)")
            throw CancellationError()
        }
        try await Task.sleep(for: .milliseconds(20))
    }
}

/// Puts the demo back on Mail, and waits until a core opened afterwards finds
/// it there. Rust keeps the space in the settings the demo cores share, and
/// the file is written on a thread of its own: a test that leaves it on the
/// calendar would start every later test there.
@MainActor
func leaveOnMail(_ spaces: Spaces) async throws {
    await spaces.show(.mail)
    for _ in 0..<100 {
        let next = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let reading = Spaces(mail: next)
        await reading.refresh()
        let there = reading.shown == .mail
        next.close()
        if there { return }
        try await Task.sleep(for: .milliseconds(100))
    }
    Issue.record("the demo kept the calendar as its space")
}

/// The switch between Mail and the Calendar, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct SpacesTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func started(_ spaces: Spaces) async throws {
        for _ in 0..<300 {
            await spaces.refresh()
            if spaces.toggles.contains(where: { $0.kind == .contacts }) { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        Issue.record("the calendar toggle never came")
    }

    @Test func theSwitchShowsWhatRustOffers() async throws {
        let mail = try demo()
        defer { mail.close() }
        let spaces = Spaces(mail: mail)
        try await started(spaces)
        #expect(spaces.visible)
        #expect(spaces.toggles.map(\.title) == [tr("Mail"), tr("Calendar"), tr("Contacts"), tr("Tasks")])
        #expect(spaces.shown == .mail)
        let calendar = try #require(spaces.toggles.first { $0.kind == .calendar })
        #expect(SpaceSwitchView.title(calendar).hasPrefix(tr("Calendar")))
        #expect(calendar.spoken.hasSuffix("waiting for your answer"), "Rust's spoken name, with its count")
    }

    @Test func eachSpaceHasItsOwnIcon() {
        let icons = [SpaceKind.mail, .calendar, .contacts].map(SpaceSwitchView.symbol)
        #expect(icons == ["envelope", "calendar", "person"])
    }

    @Test func pickingCalendarShowsTheWeekAndIsRemembered() async throws {
        let mail = try demo()
        defer { mail.close() }
        let spaces = Spaces(mail: mail)
        try await started(spaces)
        await spaces.show(.mail)
        await spaces.show(.calendar)
        #expect(spaces.shown == .calendar)
        let again = Spaces(mail: mail)
        await again.refresh()
        #expect(again.shown == .calendar, "a new reader of the switch finds Rust remembering it")
        #expect(again.toggles.first { $0.kind == .calendar }?.badge == 0, "the space on screen counts nothing")
        // Rust keeps the choice in the settings the demo cores share, and
        // every later test would start on the calendar.
        try await leaveOnMail(again)
        #expect(again.shown == .mail)
    }

    @Test func newEventIsOffWithRustsReason() {
        let off = NewEventLook(
            NewEventData(
                enabled: false, name: "None of your calendars take new events", types: []))
        #expect(!off.enabled)
        #expect(off.help == "None of your calendars take new events")
        let on = NewEventLook(NewEventData(enabled: true, name: "New Event (N)", types: []))
        #expect(on.enabled)
    }
}
