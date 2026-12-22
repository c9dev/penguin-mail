import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Draws the demo's calendar off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarRenderTests {
    func page(_ view: CalendarViewKind) async throws -> (CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        await model.open()
        try await until("the week") { model.page?.timed.isEmpty == false }
        if view != .week {
            model.setView(view)
            try await until("the \(view)") { model.page?.view == view && model.page?.days.count == 1 }
        }
        return (model, mail)
    }

    func draw(_ model: CalendarModel, named: String, size: CGSize) throws {
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                CalendarContent(model: model).background(Color(nsColor: .windowBackgroundColor)), named: "\(named)-\(dark ? "dark" : "light")", dark: dark,
                size: size)
            #expect(drawn > 800, "\(named) draws its blocks: \(drawn) inked pixels")
        }
    }

    @Test func withNoAccountLeftTheEmptyPageStandsInForTheGrid() async throws {
        let (model, mail) = try await page(.week)
        defer { model.close(); mail.close() }
        try await until("the sidebar") { model.sidebar != nil }
        #expect(model.bar?.empty == nil, "the demo reaches calendars")
        for account in model.sidebar?.accounts ?? [] {
            _ = try await mail.removeAccount(account: account.account, anyway: true)
        }
        try await until("the empty page") { model.bar?.empty != nil }
        let empty = try #require(model.bar?.empty)
        #expect(empty.title == "No Calendars Yet")
        #expect(empty.linkSuggested)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                CalendarContent(model: model).background(Color(nsColor: .windowBackgroundColor)),
                named: "calendar-empty-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 700, height: 500))
            #expect(drawn > 300, "the page draws its words and buttons: \(drawn) inked pixels")
        }
    }

    @Test func theDemoWeekRenders() async throws {
        let (model, mail) = try await page(.week)
        defer { model.close(); mail.close() }
        try draw(model, named: "calendar-week", size: CGSize(width: 1000, height: 720))
    }

    @Test func theDemoDayRenders() async throws {
        let (model, mail) = try await page(.day)
        defer { model.close(); mail.close() }
        try draw(model, named: "calendar-day", size: CGSize(width: 700, height: 720))
    }

    @Test func theDemoMonthRenders() async throws {
        let (model, mail) = try await page(.week)
        defer { model.close(); mail.close() }
        model.setView(.month)
        try await until("the month") { model.page?.weeks.isEmpty == false }
        try draw(model, named: "calendar-month", size: CGSize(width: 1000, height: 720))
    }

    @Test func theDemoAgendaRenders() async throws {
        let (model, mail) = try await page(.week)
        defer { model.close(); mail.close() }
        model.setView(.agenda)
        try await until("the agenda") { !model.agenda.isEmpty }
        try draw(model, named: "calendar-agenda", size: CGSize(width: 700, height: 720))
    }

    @Test func theDemoResultsRender() async throws {
        let (model, mail) = try await page(.week)
        defer { model.close(); mail.close() }
        model.search("Stand")
        try await until("the results") { !model.results.isEmpty }
        try draw(model, named: "calendar-results", size: CGSize(width: 700, height: 520))
    }
}
