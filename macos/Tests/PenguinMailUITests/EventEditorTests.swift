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

    @Test func theNewEventMenuOpensFocusTimeAndOutOfOffice() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let types = try #require(model.bar?.newEvent.types).map(\.kind)
        #expect(types == [.event, .focusTime, .outOfOffice], "the menu lists what the calendars take")
        for kind in [EventTypeKind.focusTime, .outOfOffice] {
            await model.newEvent(kind)
            let editor = try #require(model.editor, "the editor opens")
            let chosen = editor.form.kind.map { editor.form.kinds[Int($0)].kind }
            #expect(chosen == kind)
            editor.cancel()
        }
    }

    @Test func aNewStartShowsRustsNewEnd() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        // A new event made late in the evening ends after midnight, on the
        // next day's minutes.
        var length = Int(editor.form.endMinutes) - Int(editor.form.startMinutes)
        if editor.form.endDay != editor.form.startDay { length += 24 * 60 }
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

    // MARK: Guests, reminders and files

    @Test func typingAGuestOffersTheComposersSuggestions() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.guests = "mara"
        try await until("Rust's suggestions") { !editor.suggestions.isEmpty }
        #expect(editor.suggestions.contains { $0.email == "mara.okafor@example.org" })
        #expect(editor.chosen == 0, "Return would pick the first")
        await editor.pick(0)
        #expect(editor.suggestions.isEmpty && editor.guests.isEmpty)
        await editor.settle()
        #expect(editor.form.guests.count == 1, "the picked suggestion is a guest")
        #expect(editor.form.guests[0].removeTitle?.hasPrefix("Remove ") == true)
    }

    @Test func aWrongAddressShowsRustsLineAndStaysInTheField() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.guests = "nope"
        await editor.addGuests()
        #expect(editor.guests == "nope", "it stays where it was typed")
        #expect(editor.guestsWrong == "Not an address: nope")
        #expect(editor.form.guests.isEmpty)
    }

    @Test func aCommaEndsAGuest() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.guests = "ana@example.com, jo"
        try await until("the guest") { editor.form.guests.count == 1 }
        #expect(editor.guests == "jo", "what follows the comma is the next word")
    }

    @Test func removingAReminderAsksRust() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        #expect(editor.form.reminders.count == 1)
        #expect(editor.form.remindersNote != nil, "they are the calendar's own")
        editor.removeReminder(0)
        await editor.settle()
        #expect(editor.form.reminders.isEmpty)
        #expect(editor.form.remindersNote == nil, "now they are the person's")
        editor.addReminder()
        await editor.settle()
        #expect(editor.form.reminders.count == 1)
    }

    func scratchFile(_ name: String) throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("editor-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent(name)
        try Data(repeating: 120, count: 4096).write(to: url)
        return url
    }

    @Test func attachOpensThePanelAndListsTheFileWhileItGoesUp() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        #expect(editor.form.attach == "Attach File…")
        let file = try scratchFile("Plan.odp")
        model.chooseAttachments = { [file] }
        await editor.attach()
        try await until("the file in the list") { editor.form.files.contains { $0.title == "Plan.odp" } }
        try await until("the file on Drive") {
            editor.form.files.first?.state == .attached
        }
        #expect(editor.form.files[0].url?.hasPrefix("https://") == true)
    }

    @Test func cancelUploadTakesTheRowAway() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        // A row for a file going up, as Rust draws one while it does.
        var going = editor.form
        going.files = [
            FormFileData(
                title: "Big.odp", note: nil, mime: "application/vnd.oasis.opendocument.presentation",
                state: .uploading, sent: 0.3, upload: 99, share: nil, shareTitle: nil, removeTitle: nil,
                cancelTitle: "Cancel upload of Big.odp", grantTitle: nil, url: nil)
        ]
        editor.apply(going, edits: (0, 0))
        #expect(editor.form.files.count == 1)
        editor.cancelUpload(99)
        await editor.settle()
        #expect(editor.form.files.isEmpty, "Rust's form has no such row")
    }

    @Test func aClosedSheetDropsLateSuggestions() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        let held = AsyncStream<Void>.makeStream()
        let late = RecipientSuggestion(
            text: "Ana <ana@example.com>", name: "Ana", email: "ana@example.com", cue: "", spoken: "Ana",
            accounts: [])
        editor.suggester = { _, _ in
            for await _ in held.stream { break }
            return [late]
        }
        editor.guests = "an"
        await Task.yield()
        model.close()
        held.continuation.yield()
        try await Task.sleep(for: .milliseconds(200))
        #expect(editor.suggestions.isEmpty, "suggestions for a sheet that closed are not drawn")
    }

    @Test func anUploadEndingAfterTheSheetClosedChangesNothing() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        let file = try scratchFile("Late.odp")
        // The file goes up behind the model's back, so its form knows nothing of it.
        _ = try await editor.handle?.attach(path: file.path)
        #expect(editor.form.files.isEmpty)
        let held = AsyncStream<Void>.makeStream()
        editor.answered = { for await _ in held.stream { break } }
        editor.refreshUploads()
        await Task.yield()
        model.close()
        held.continuation.yield()
        await editor.settle()
        #expect(editor.form.files.isEmpty, "the late form of a closed sheet draws nothing")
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

    @Test func theWholeEditorRenders() async throws {
        let (main, model, mail) = try await opened()
        defer { main.stop(); mail.close() }
        let editor = try await newEditor(model)
        editor.title = "Offsite planning"
        editor.place = "Rua Augusta 118"
        editor.notes = "Bring the roadmap."
        let file = try scratchFile("Roadmap.odp")
        model.chooseAttachments = { [file] }
        editor.guests = "ana@example.com, rita@example.com, "
        try await until("the guests") { editor.form.guests.count == 2 }
        await editor.attach()
        try await until("the file") { editor.form.files.first?.state == .attached }
        editor.addReminder()
        await editor.settle()
        for dark in [false, true] {
            let drawn = try ThreadRowRenderTests().render(
                EventEditorSheet(editor: editor, height: 1500).background(Color(nsColor: .windowBackgroundColor)),
                named: "event-editor-whole-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 520, height: 1500))
            #expect(drawn > 1500, "the sheet draws all its rows: \(drawn) inked pixels")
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
