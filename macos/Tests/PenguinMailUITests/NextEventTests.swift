import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The next-event card under the mailboxes, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct NextEventTests {
    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        await main.start()
        return (main, mail)
    }

    /// The demo's engine events reach nobody here, so ask for the card as
    /// the window does when Rust says it changed.
    func card(_ main: MainModel) async throws {
        for _ in 0..<300 {
            await main.next.refresh()
            if main.next.card != nil { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        Issue.record("timed out waiting for the card")
        throw CancellationError()
    }

    @Test func theCardShowsRustsTwoLines() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        try await card(main)
        let card = try #require(main.next.card)
        #expect(card.when.hasPrefix("Next · in "))
        #expect(card.what.contains(" · "))
        #expect(card.color == "#3584e4", "the event's own color")
        #expect(card.spoken.contains(card.when) && card.spoken.contains(card.what))
    }

    @Test func aClickShowsTheCalendarOnTheEvent() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        defer { Task { try? await leaveOnMail(main.spaces) } }
        try await card(main)
        let spot = try #require(main.next.card?.spot)
        await main.next.open()
        #expect(main.spaces.shown == .calendar)
        try await until("the popover on the event") { main.calendar.popover?.details.spot == spot }
    }

    @Test func aClosedWindowKeepsNoLateCard() async throws {
        let (main, mail) = try await opened()
        defer { mail.close() }
        try await card(main)
        let late = try #require(main.next.card)
        let held = AsyncStream<Void>.makeStream()
        main.next.reader = {
            for await _ in held.stream { break }
            return late
        }
        let reading = Task { await main.next.refresh() }
        await Task.yield()
        main.stop()
        held.continuation.yield()
        await reading.value
        #expect(main.next.card == nil, "the card of a window that closed is not drawn")
    }

    @Test func theSidebarWithItsNextEventRenders() async throws {
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        try await card(main)
        for dark in [false, true] {
            let drawn = try ThreadRowRenderTests().render(
                SidebarFoot(model: main).frame(width: 240).background(Color(nsColor: .windowBackgroundColor)),
                named: "sidebar-next-event-\(dark ? "dark" : "light")", dark: dark, size: CGSize(width: 240, height: 120))
            #expect(drawn > 200, "the foot draws its card: \(drawn) inked pixels")
        }
    }
}
