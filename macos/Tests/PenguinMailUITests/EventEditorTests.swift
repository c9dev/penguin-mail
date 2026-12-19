import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The event editor's sheet on a demo core: Rust's form, the picks handed
/// back, and the answers that must not draw.
@Suite(.serialized, .takesTurns) @MainActor
struct EventEditorTests {
    func opened() async throws -> (MainModel, CalendarModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        await main.start()
        await main.calendar.open()
        try await until("the week") { main.calendar.page?.timed.isEmpty == false }
        try await until("the calendar list") {
            main.calendar.sidebar?.accounts.contains { !$0.rows.isEmpty } == true
        }
        return (main, main.calendar, mail)
    }

    func newEditor(_ model: CalendarModel) async throws -> EventEditorModel {
        await model.newEvent()
        return try #require(model.editor, "the editor opens")
    }

    @Test func theSheetShowsRustsFormAndSaveIsOffWithoutATitle() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        #expect(editor.form.heading == "New Event")
        #expect(!editor.canSave, "no title yet")
        #expect(editor.form.calendars[Int(editor.form.calendar)].name == "Personal")
        editor.title = "Planning"
        try await until("Save on") { editor.canSave }
        editor.title = "   "
        try await until("Save off again") { !editor.canSave }
    }

    @Test func aNewStartShowsRustsNewEnd() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        let length = Int(editor.form.endMinutes) - Int(editor.form.startMinutes)
        editor.setStart(day: editor.form.startDay, minutes: 14 * 60)
        await editor.settle()
        #expect(editor.form.startMinutes == 14 * 60)
        #expect(Int(editor.form.endMinutes) == 14 * 60 + length, "the end follows the start")
        #expect(editor.form.times.contains { $0.minutes == 14 * 60 })
    }

    @Test func allDayHidesTheTimesAndTheZone() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        #expect(editor.form.zone != nil)
        editor.setAllDay(true)
        await editor.settle()
        #expect(editor.form.allDay && editor.form.zone == nil)
        #expect(editor.form.startTag == nil && editor.form.endTag == nil)
        editor.setAllDay(false)
        await editor.settle()
        #expect(editor.form.zone != nil)
    }

    @Test func aCustomRepeatReadsBackRustsWords() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        // Custom… is the entry after the presets.
        editor.setRepeat(editor.form.repeats.count - 1)
        try await until("the Custom page") { editor.custom != nil }
        var page = try #require(editor.custom)
        page.every = 2
        page.ends = .afterTimes
        page.times = 3
        let words = customRepeatWords(custom: page)
        #expect(!words.isEmpty)
        editor.custom = page
        editor.doneCustom()
        await editor.settle()
        #expect(editor.custom == nil)
        #expect(Int(editor.form.repeat) == editor.form.repeats.count - 1)
        #expect(editor.form.repeatNote == words, "the Repeats row reads Rust's sentence")
    }

    @Test func aLimitedEventShowsItsLockedRowsReadOnly() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        try await until("the review") { model.page?.timed.contains { $0.block.title == "Quarterly review" } == true }
        let spot = try #require(model.page?.timed.first { $0.block.title == "Quarterly review" }?.block.spot)
        await model.openEditor(spot)
        let editor = try #require(model.editor)
        #expect(editor.form.heading == "Edit Event")
        #expect(editor.form.organizer?.contains("Rita") == true)
        #expect(editor.form.locked.contains(.title) && editor.form.locked.contains(.when))
        #expect(!editor.form.locked.contains(.reminders))
        #expect(editor.form.calendarLocked)
    }

    @Test func saveHandsTheEventOverAndClosesTheSheet() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.title = "From the sheet"
        let day = try #require(model.page?.days.first?.day)
        editor.setStart(day: day, minutes: 17 * 60)
        #expect(await editor.save())
        #expect(model.editor == nil, "the sheet closes")
        try await until("the new event") {
            model.page?.timed.contains { $0.block.title == "From the sheet" } == true
        }
    }

    @Test func aTitleTypedWhileAnAnswerIsOutIsKept() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        let held = AsyncStream<Void>.makeStream()
        editor.answered = { for await _ in held.stream { break } }
        editor.setAllDay(true)
        await Task.yield()
        editor.title = "Typed meanwhile"
        held.continuation.yield()
        await Task.yield()
        editor.answered = nil
        await editor.settle()
        #expect(editor.title == "Typed meanwhile", "the answer did not write the empty title over it")
        #expect(editor.form.allDay, "and the pick it answered is drawn")
    }

    @Test func aClosedSheetDropsALateForm() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        let held = AsyncStream<Void>.makeStream()
        editor.answered = { for await _ in held.stream { break } }
        editor.setAllDay(true)
        await Task.yield()
        model.close()
        held.continuation.yield()
        await editor.settle()
        #expect(!editor.form.allDay, "the form of a sheet that closed is not drawn")
        #expect(model.editor == nil)
    }

    // MARK: Renders

    @Test func theNewEventSheetRenders() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.title = "Design review"
        await editor.settle()
        for dark in [false, true] {
            let drawn = try ThreadRowRenderTests().render(
                EventEditorSheet(editor: editor).background(Color(nsColor: .windowBackgroundColor)),
                named: "event-editor-\(dark ? "dark" : "light")", dark: dark, size: CGSize(width: 520, height: 660))
            #expect(drawn > 800, "the sheet draws its rows: \(drawn) inked pixels")
        }
    }

    @Test func theCustomRepeatSheetRenders() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        await editor.openCustom()
        let seed = try #require(editor.custom)
        for dark in [false, true] {
            let drawn = try ThreadRowRenderTests().render(
                RepeatSheet(editor: editor, seed: seed).background(Color(nsColor: .windowBackgroundColor)),
                named: "custom-repeat-\(dark ? "dark" : "light")", dark: dark, size: CGSize(width: 420, height: 480))
            #expect(drawn > 500, "the page draws its rows: \(drawn) inked pixels")
        }
    }
}
