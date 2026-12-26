import Foundation
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The calendar page's model on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarModelTests {
    func opened() async throws -> (CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        await model.open()
        try await until("the week") { model.page?.timed.isEmpty == false && model.bar != nil }
        return (model, mail)
    }

    func press(_ code: UInt16, _ characters: String) -> KeyPressData {
        KeyPressData(
            keyCode: code, characters: characters, command: false, shift: false, option: false,
            control: false)
    }

    @Test func steppingDrawsRustsNextPage() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let first = try #require(model.page?.days.first?.day)
        let week = try #require(model.bar?.week)
        model.step(1)
        try await until("the next week") { model.page?.days.first?.day != first }
        #expect(model.bar?.week != week, "the title moved with the page")
        #expect(model.page?.days.count == 7)
    }

    @Test func tGoesToTodayAndTypingDoesNot() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        // Rust answers a calendar letter only while the calendar shows.
        let spaces = Spaces(mail: mail)
        await spaces.show(.calendar)
        let home = try #require(model.page?.days.first?.day)
        model.step(3)
        try await until("three weeks on") { model.page?.days.first?.day != home }
        #expect(!model.letter(press(17, "t"), typing: true), "a field has the focus")
        #expect(model.letter(press(17, "t"), typing: false))
        try await until("today") { model.page?.days.first?.day == home }
        // The choice is kept in settings the demo cores share.
        try await leaveOnMail(spaces)
    }

    @Test func aFocusDoesNotOutliveItsPage() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let spot = try #require(model.page?.timed.first?.block.spot)
        model.focus(spot)
        #expect(model.focused == spot)
        let first = model.page?.days.first?.day
        model.step(1)
        try await until("the next week") { model.page?.days.first?.day != first }
        #expect(model.focused == nil, "Delete would take an event off screen")
        // A page that still holds the event keeps the focus.
        model.step(-1)
        try await until("the week back") { model.page?.days.first?.day == first }
        model.focus(spot)
        model.today()
        try await until("settled") { model.page != nil }
        #expect(model.focused == spot || model.page?.timed.contains { $0.block.spot == spot } != true)
    }

    @Test func nInTheAgendaOpensTheEditorNotAnInvisiblePopover() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.setView(.agenda)
        try await until("the agenda") { model.bar?.view == .agenda && model.page?.view == .agenda }
        model.run(.newEvent)
        try await until("the editor") { model.editor != nil }
        #expect(model.quick == nil, "no popover hangs off the agenda")
        model.editor?.end()
        model.editor = nil
        // The week still takes N as a quick event.
        model.setView(.week)
        try await until("the week") { model.bar?.view == .week && model.page?.view == .week }
        model.run(.newEvent)
        try await until("the quick popover") { model.quick != nil }
        #expect(model.editor == nil)
    }

    @Test func theClockDrawsThePageAgainSoTheNowLineMoves() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = CalendarModel(mail: mail)
        model.clockInterval = .milliseconds(200)
        await model.open()
        defer { model.close() }
        let spaces = Spaces(mail: mail)
        await spaces.show(.calendar)
        try await until("the week") { model.page?.timed.isEmpty == false }
        // Let the first reads settle, then count what a quiet second draws.
        try await Task.sleep(for: .seconds(1))
        let drawn = model.pagesHeard
        try await Task.sleep(for: .seconds(1))
        #expect(model.pagesHeard >= drawn + 3, "the clock asks for a new drawing with nothing changed")
        try await leaveOnMail(spaces)
    }

    @Test func goToDateShowsThatDay() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.askForDate()
        #expect(model.dateAsked)
        model.goToDate("2027-03-10")
        #expect(!model.dateAsked, "the sheet goes away with the answer")
        try await until("that week") {
            model.page?.days.contains { $0.day == "2027-03-10" } == true
        }
        model.today()
    }

    @Test func theSheetHandsOverTheDayRustReads() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Europe/Prague")!
        let day = DateComponents(
            calendar: calendar, timeZone: calendar.timeZone, year: 2027, month: 3, day: 9, hour: 23, minute: 30
        ).date!
        #expect(GoToDateSheet.text(of: day, in: calendar) == "2027-03-09")
    }

    @Test func gDoesNothingWhileASheetIsUp() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let spaces = Spaces(mail: mail)
        await spaces.show(.calendar)
        defer { Task { await spaces.show(.mail) } }
        // With nothing up, G asks for the date.
        #expect(model.letter(press(5, "g"), typing: false))
        #expect(model.dateAsked)
        // With the sheet up, the same key is nobody's: the sheet's field has it.
        model.dateAsked = true
        #expect(!model.letter(press(5, "g"), typing: false))
        model.dateAsked = false
        model.askForDate()
        #expect(!model.letter(press(17, "t"), typing: false), "T does not leave the sheet either")
        model.dateAsked = false
        try await leaveOnMail(spaces)
    }

    @Test func aRefreshSpinsUntilRustsPassEnded() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let running = Task { await model.refresh() }
        await running.value
        #expect(!model.refreshing, "the spinner stopped once the pass ended")
        // A press while one runs starts none of its own.
        model.askForDate()
        #expect(model.dateAsked)
        model.dateAsked = false
    }

    @Test func aNewWeekStartRedrawsTheWeek() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let spaces = Spaces(mail: mail)
        await spaces.show(.calendar)
        let before = try #require(model.page?.days.first?.weekday)
        let settings = try await mail.openSettings()
        // Rust redraws the open page itself when the setting changes.
        let other: UInt32 = before == "Mon" ? 2 : 1
        _ = try await settings.setChoice(key: "week-start", index: other)
        defer { Task { _ = try? await settings.setChoice(key: "week-start", index: 0) } }
        try await until("the week to start on another day") {
            model.page?.days.first?.weekday != before
        }
        try await leaveOnMail(spaces)
    }

    @Test func aBlockReadsRustsSpokenName() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        // The first sync can store the events before the page has read the
        // calendar they are on, and until then nothing says they may move.
        var found: EventBlockData?
        try await until("the review that can move") {
            found = model.page?.timed.first { $0.block.title == "Design review" }?.block
            return found?.movable == true
        }
        let block = try #require(found)
        let speech = BlockSpeech(block)
        #expect(speech.label == block.spoken)
        #expect(speech.label.hasPrefix("Design review, "))
        #expect(speech.hint == block.hint)
        #expect(speech.hint.hasPrefix("Shift+Up"), "the hint names the keys that move it")
    }

    @Test func withNoNetworkTheBarSaysRustsOfflineLine() async throws {
        setenv("MAILRS_DEMO_NETWORK", "off", 1)
        defer { unsetenv("MAILRS_DEMO_NETWORK") }
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.open()
        try await until("the offline line") { model.bar?.offline != nil }
        #expect(model.bar?.offline?.hasPrefix(tr("Offline")) == true)
    }

    @Test func aClosedWindowDropsALatePage() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let before = model.page
        let late = try #require(before)
        model.close()
        // What the owner's thread says after the window went is not drawn.
        model.heard(page: CalendarPageData(
            view: late.view, spoken: "late", days: [], timed: [], strip: [], stripRows: 0,
            more: [], now: nil, working: [], weeks: []))
        model.heard(scroll: 3)
        #expect(model.page == nil, "closing forgot the page and a late one did not bring it back")
        #expect(model.scroll == nil)
    }

    // MARK: Month, agenda and search

    func inView(_ model: CalendarModel, _ view: CalendarViewKind) async throws {
        model.setView(view)
        try await until("the \(view)") {
            switch view {
            case .month: model.page?.view == .month && model.page?.weeks.isEmpty == false
            case .agenda: !model.agenda.isEmpty
            default: model.page?.view == view
            }
        }
    }

    @Test func theMonthFoldsAsRustSays() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await inView(model, .month)
        let weeks = try #require(model.page?.weeks)
        #expect((4...6).contains(weeks.count))
        #expect(weeks.allSatisfy { $0.days.count == 7 })
        // The drawing takes each row's height from Rust and adds none.
        #expect(MonthLayout.heights(weeks) == weeks.map { CGFloat($0.height) })
        let bar = try #require(weeks.flatMap(\.bars).first { $0.multiDay })
        let frame = MonthLayout.frame(of: bar, in: weeks[0], width: 700, metrics: try #require(model.metrics))
        #expect(abs(frame.width - 700.0 / 7 * CGFloat(bar.span)) <= 4.001, "a bar spans its days less its inset")
    }

    @Test func aDayNumberOpensItsDay() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await inView(model, .month)
        let cell = try #require(model.page?.weeks.flatMap(\.days).first { $0.inMonth && !$0.today })
        model.openDay(cell.day)
        try await until("the day") { model.page?.view == .day && model.page?.days.first?.day == cell.day }
        #expect(model.bar?.view == .day)
    }

    @Test func theAgendaAsksForLaterDaysNearItsEnd() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await inView(model, .agenda)
        let before = model.agenda.count
        let last = model.agenda.last?.day
        model.nearEnd()
        try await until("later days") { model.agenda.count > before }
        #expect(model.agenda.last?.day != last)
        let days = model.agenda.map(\.day)
        #expect(days == days.sorted(), "the new days went below the last")
        #expect(Set(days).count == days.count, "a day never shows twice")
    }

    @Test func earlierDaysJoinTheDayTheyRunInto() {
        func row(_ title: String) -> AgendaRowData {
            let spot = EventSpotData(account: 1, calendar: "c", id: title, start: 0)
            let block = EventBlockData(
                spot: spot, title: title, time: "", startTime: "", color: "", state: .answered,
                look: .plain, pending: false, compact: false, movable: false, end: 0, allDay: false, zone: "UTC",
                spoken: title, hint: "",
                tooltip: "")
            return AgendaRowData(block: block, when: "", subtitle: "")
        }
        let held = [AgendaDayData(day: "2026-12-14", heading: "Mon", rows: [row("own")])]
        let earlier = [
            AgendaDayData(day: "2026-12-13", heading: "Sun", rows: [row("old")]),
            AgendaDayData(day: "2026-12-14", heading: "Mon", rows: [row("ran in")]),
        ]
        let joined = AgendaJoin.days(earlier, then: held)
        #expect(joined.map(\.day) == ["2026-12-13", "2026-12-14"])
        #expect(joined[1].rows.map(\.block.title) == ["ran in", "own"])
    }

    @Test func aSearchShowsRustsResultsAndAPickOpensItsDay() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.search("Lunch")
        try await until("the results") { !model.results.isEmpty }
        #expect(model.searching)
        let rows = model.results.flatMap(\.rows)
        #expect(rows.contains { $0.block.title == "Lunch with Ana" })
        model.search("zzzznothing")
        try await until("the empty line") { model.noResults != nil }
        #expect(model.noResults == tr("No matches"))
        #expect(model.results.isEmpty)
        model.search("Lunch")
        try await until("the results again") { !model.results.isEmpty }
        let spot = try #require(model.results.flatMap(\.rows).last { $0.block.title == "Lunch with Ana" }).block.spot
        model.pick(spot)
        #expect(!model.searching, "a pick ends the search")
        try await until("its page") {
            model.page?.days.contains { $0.day == CalendarModelTests.day(of: spot.start) } == true
        }
    }

    @Test func escapeEndsTheSearch() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let week = try #require(model.page?.days.first?.day)
        model.search("Lunch")
        try await until("the results") { !model.results.isEmpty }
        model.endSearch()
        #expect(!model.searching)
        #expect(model.results.isEmpty)
        #expect(model.searchText.isEmpty)
        try await until("the page") { model.page?.days.first?.day == week }
    }

    @Test func aClosedWindowDropsALateSearch() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        model.search("Lunch")
        try await until("the results") { !model.results.isEmpty }
        model.close()
        model.heard(results: [AgendaDayData(day: "2026-12-14", heading: "Mon", rows: [])], none: nil)
        model.heard(agenda: .replace(days: [AgendaDayData(day: "2026-12-14", heading: "Mon", rows: [])]))
        #expect(model.results.isEmpty, "a search answer after the window closed is not kept")
        #expect(model.agenda.isEmpty)
    }

    @Test func aLateAnswerAfterTheSearchEndedIsDropped() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        model.search("Lunch")
        try await until("the results") { !model.results.isEmpty }
        model.endSearch()
        model.heard(results: [AgendaDayData(day: "2026-12-14", heading: "Mon", rows: [])], none: nil)
        #expect(model.results.isEmpty, "the page is back, and a slow answer does not cover it")
    }

    @Test func theSidebarAndTheWaitingCardsArriveWithTheCalendar() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await until("the sidebar") { model.sidebar?.accounts.contains { !$0.rows.isEmpty } == true }
        let side = try #require(model.sidebar)
        #expect(side.mini.weekdays.count == 7)
        #expect(side.mini.days.count % 7 == 0)
        try await until("a waiting card") { !model.waiting.isEmpty }
        model.close()
        #expect(model.sidebar == nil && model.waiting.isEmpty, "closing forgot them")
    }

    static func day(of milliseconds: Int64) -> String {
        let date = Date(timeIntervalSince1970: Double(milliseconds) / 1000)
        let parts = Calendar.current.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year!, parts.month!, parts.day!)
    }
}
