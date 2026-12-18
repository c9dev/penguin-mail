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

    @Test func aBlockReadsRustsSpokenName() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        let block = try #require(model.page?.timed.first { $0.block.title == "Design review" }?.block)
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
}
