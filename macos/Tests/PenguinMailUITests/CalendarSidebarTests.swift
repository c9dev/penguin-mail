import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The calendar sidebar's model and views on a demo core. Rust words the
/// rows, the sheets and the questions; these check that the model asks it and
/// shows what it answers.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarSidebarTests {
    func opened() async throws -> (CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        await model.open()
        // The sidebar draws its accounts first and their calendars once Rust
        // has read them.
        try await until("the week and its calendars") {
            model.page?.timed.isEmpty == false && !rows(model).isEmpty
        }
        return (model, mail)
    }

    func rows(_ model: CalendarModel) -> [CalendarListRowData] {
        (model.sidebar?.accounts ?? []).flatMap(\.rows)
    }

    func row(_ model: CalendarModel, named name: String) -> CalendarListRowData? {
        rows(model).first { $0.name == name }
    }

    /// A calendar its account owns and may delete, as Rust lists it.
    func deletable(_ model: CalendarModel) throws -> CalendarListRowData {
        try #require(rows(model).first { $0.menu.contains { $0.kind == .delete } })
    }

    @Test func tickingACalendarAsksRustAndRedrawsTheWeek() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let target = try #require(
            rows(model).first { row in
                row.shown
                    && (model.page?.timed ?? []).contains {
                        $0.block.spot.calendar == row.calendar && $0.block.spot.account == row.account
                    }
            })
        await model.side.tick(target, on: false)
        try await until("the row unchecked") {
            rows(model).first { $0.calendar == target.calendar && $0.account == target.account }?.shown == false
        }
        try await until("its events off the week") {
            !(model.page?.timed ?? []).contains {
                $0.block.spot.calendar == target.calendar && $0.block.spot.account == target.account
            }
        }
        await model.side.tick(target, on: true)
        try await until("its events back") {
            (model.page?.timed ?? []).contains {
                $0.block.spot.calendar == target.calendar && $0.block.spot.account == target.account
            }
        }
    }

    @Test func theRowMenuIsRusts() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let readOnly = try #require(rows(model).first { $0.detail.contains("only read") })
        #expect(!readOnly.menu.contains { $0.kind == .rename || $0.kind == .delete })
        // Choosing Rename on a calendar Rust lets be renamed opens Rust's sheet.
        let owned = try deletable(model)
        let rename = try #require(owned.menu.first { $0.kind == .rename })
        await model.side.choose(rename, of: owned)
        let sheet = try #require(model.side.sheet)
        #expect(sheet.data.heading == "Rename Calendar")
        #expect(sheet.text == owned.name)
        #expect(!sheet.canSave, "the name has not changed")
        sheet.text = "Elsewhere"
        #expect(sheet.canSave)
        model.side.cancelSheet()
        #expect(model.side.sheet == nil)
    }

    @Test func addCalendarOffersALinkWithoutAnAccount() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let bar = try #require(model.sidebar)
        #expect(bar.linkTitle == "Subscribe to Calendar Link…")
        #expect(bar.linkHeading == "Without an Account")
        await model.side.beginLink()
        let sheet = try #require(model.side.sheet)
        #expect(sheet.kind == .link)
        #expect(sheet.data.heading == "Subscribe to Calendar Link")
        sheet.text = "team calendar"
        model.side.typed(sheet)
        #expect(!sheet.canSave, "Rust takes no such link")
        sheet.text = "webcal://example.com/team.ics"
        model.side.typed(sheet)
        #expect(sheet.canSave)
        model.side.cancelSheet()
    }

    @Test func aSubscriptionByLinkClosesTheListAndOffersRefresh() async throws {
        setenv("MAILRS_DEMO_SUBSCRIPTION", "1", 1)
        defer { unsetenv("MAILRS_DEMO_SUBSCRIPTION") }
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await until("the subscription") { row(model, named: "Feriados em Portugal") != nil }
        let group = try #require(model.sidebar?.accounts.last)
        #expect(group.title == "Subscriptions")
        #expect(!group.calendarOnly, "no account to sign in to or remove")
        let feed = try #require(row(model, named: "Feriados em Portugal"))
        #expect(feed.menu.contains { $0.kind == .refresh && $0.title == "Refresh" })
        #expect(feed.detail.hasPrefix("Subscription. You can only read this calendar"))
    }

    @Test func aNewCalendarIsSavedAndItsSheetCloses() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let account = try deletable(model).account
        await model.side.beginNew(account: account)
        let sheet = try #require(model.side.sheet)
        #expect(sheet.data.heading == "New Calendar")
        #expect(!sheet.canSave, "no name yet")
        sheet.text = "Hobbies"
        sheet.color = 2
        await model.side.save(sheet)
        #expect(model.side.sheet == nil)
        try await until("its row") { row(model, named: "Hobbies") != nil }
        #expect(row(model, named: "Hobbies")?.color == model.sidebar?.colors[2].hex)
    }

    @Test func deleteAsksWithRustsWordsFirst() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let target = try deletable(model)
        await model.side.beginDelete(target)
        let ask = try #require(model.side.ask)
        #expect(ask.data.heading.contains(target.name))
        #expect(ask.data.body.contains("This cannot be undone."))
        #expect(ask.data.destructive)
        #expect(row(model, named: target.name) != nil, "nothing goes before the answer")
        var said: [String] = []
        model.side.say = { said.append($0) }
        await model.side.confirm(ask)
        #expect(model.side.ask == nil)
        try await until("its row gone") { row(model, named: target.name) == nil }
        #expect(said.contains { $0.contains(target.name) }, "Rust's line: \(said)")
    }

    @Test func aHolidaySwitchAddsItsCalendar() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let account = try deletable(model).account
        // The provider may rename a holiday calendar once it hears of it,
        // so the rows are counted rather than named.
        func holidays() -> Int {
            (model.sidebar?.accounts ?? []).filter { $0.account == account }
                .flatMap(\.rows).filter { $0.name.hasPrefix("Holidays") }.count
        }
        let before = holidays()
        await model.side.beginHolidays(account: account)
        let state = try #require(model.side.holidays)
        let region = try #require(state.regions.first { !$0.added })
        #expect(!state.body.isEmpty)
        await model.side.setHoliday(region, on: true)
        try await until("its row") { holidays() == before + 1 }
        try await until("its switch on") { state.regions.first { $0.id == region.id }?.added == true }
        await model.side.setHoliday(region, on: false)
        try await until("its row gone") { holidays() == before }
    }

    @Test func aWaitingCardOpensItsEventAndOpenMailShowsTheThread() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        try await until("a waiting card") { !model.waiting.isEmpty }
        var shown: [ThreadKey] = []
        model.side.openMail = { shown.append($0) }
        let card = try #require(model.waiting.first { $0.mail != nil })
        model.side.openMail(of: card)
        #expect(shown == [try #require(card.mail)])
        model.side.open(card)
        try await until("the card's event opens with Rust's details") {
            model.popover?.details.spot == card.spot
        }
        let details = try #require(model.popover).details
        #expect(!details.when.isEmpty && !details.title.isEmpty)
        let again = await model.details(card.spot)
        #expect(again?.title == details.title)
        #expect(await model.invitationMail(card.spot) != nil, "a waiting card is an invitation that came by mail")
        let rows = await model.rows([card.spot])
        #expect(rows.count <= 1)
    }

    @Test func aMiniMonthDayGoesToThatDay() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let mini = try #require(model.sidebar?.mini)
        let other = try #require(mini.days.first { $0.inMonth && !$0.inView })
        model.side.go(to: other.day)
        try await until("that day") { model.page?.days.contains { $0.day == other.day } == true }
        model.side.stepMonth(1)
        try await until("the next month") { model.sidebar?.mini.title != mini.title }
    }

    @Test func aClosedWindowKeepsNoLateSidebar() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let account = try deletable(model).account
        var fixes: [Int64] = []
        model.side.fix = { account, _ in fixes.append(account) }
        let asking = Task { await model.side.beginNew(account: account) }
        // The call is on its way to Rust when the window goes.
        await Task.yield()
        model.close()
        await asking.value
        #expect(model.side.sheet == nil, "a closed calendar shows no sheet")
        #expect(fixes.isEmpty, "and sends nobody to Grant Access for an answer it never read")
    }

    @Test func aClosedSheetDropsItsAnswer() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let account = try deletable(model).account
        await model.side.beginNew(account: account)
        let sheet = try #require(model.side.sheet)
        sheet.text = "Late"
        var said: [String] = []
        model.side.say = { said.append($0) }
        let saving = Task { await model.side.save(sheet) }
        await Task.yield()
        model.close()
        await saving.value
        #expect(model.side.sheet == nil)
        #expect(said.isEmpty, "Rust said the calendar closed, and there is nothing to say: \(said)")
    }

    @Test func theDemoCalendarSidebarRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        await main.calendar.open()
        try await until("the sidebar") { main.calendar.sidebar != nil }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                CalendarSidebar(model: main).background(Color(nsColor: .windowBackgroundColor)),
                named: "calendar-sidebar-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 260, height: 1100))
            #expect(drawn > 800, "the sidebar draws its rows: \(drawn) inked pixels")
        }
    }
}
