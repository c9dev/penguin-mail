import Foundation
import Observation
import PenguinMailFFI

/// The event editor's sheet: Rust keeps the draft and answers the form after
/// every pick (`EventFormData`); this keeps what the person typed and hands
/// each change back. The answers go to Rust one after another, and only the
/// newest one is drawn, so a slow answer never undoes a later pick. Text the
/// person types is never overwritten by an answer, except where Rust itself
/// changed it (a type fills in its own name) and nothing was typed since.
/// Closing ends the editor: an answer that comes after is dropped.
@MainActor @Observable
public final class EventEditorModel: Identifiable {
    public let id = UUID()
    /// What Rust says the rows are.
    public private(set) var form: EventFormData
    public var title: String { didSet { if !adopting, title != oldValue { titleEdited() } } }
    public var place: String { didSet { if place != oldValue { placeEdited() } } }
    public var declineMessage: String {
        didSet { if !adopting, declineMessage != oldValue { declineEdited() } }
    }
    public var notes: String { didSet { if notes != oldValue { notesEdited() } } }
    /// What is typed in the Guests field. A comma or a semicolon ends a guest,
    /// and Return adds what is there.
    public var guests = "" { didSet { if guests != oldValue { guestsTyped() } } }
    /// What Rust says is wrong with the text left in the Guests field.
    public private(set) var guestsWrong: String?
    /// The people Rust suggests for the word being typed.
    public private(set) var suggestions: [RecipientSuggestion] = []
    /// The suggestion Return would pick.
    public var chosen: Int?
    /// Whether Save has an event to write, as Rust says.
    public private(set) var canSave: Bool
    /// Save was pressed and the draft is on its way.
    public private(set) var saving = false
    /// The Custom repeat sheet's page, while it shows.
    public var custom: CustomRepeatData?

    @ObservationIgnored weak var calendar: CalendarModel?
    @ObservationIgnored var handle: EventEditorHandle?
    @ObservationIgnored private var tail: Task<Void, Never>?
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var titleEdits = 0
    @ObservationIgnored private var declineEdits = 0
    @ObservationIgnored private var adopting = false
    @ObservationIgnored private var suggestTicket = 0
    @ObservationIgnored private var guestEdits = 0
    @ObservationIgnored private var watching: Task<Void, Never>?
    /// How suggestions are asked for. A test holds an answer here.
    @ObservationIgnored var suggester: (@MainActor (String, [String]) async throws -> [RecipientSuggestion])?
    @ObservationIgnored public private(set) var closed = false
    /// Awaited after each answer from Rust and before it is drawn. A test
    /// holds an answer here.
    @ObservationIgnored var answered: (@MainActor () async -> Void)?

    init(handle: EventEditorHandle, form: EventFormData, calendar: CalendarModel) {
        self.handle = handle
        self.form = form
        self.calendar = calendar
        title = form.title
        place = form.place
        declineMessage = form.declines?.message ?? ""
        notes = form.notes
        canSave = form.canSave
        watchUploads()
    }

    // MARK: Asking Rust

    /// Sends one change and draws the form it leaves, unless the editor has
    /// closed or a later change has been sent since.
    private func ask(_ call: @escaping @MainActor (EventEditorHandle) async throws -> EventFormData) {
        ticket += 1
        let mine = ticket
        let edits = (titleEdits, declineEdits)
        let before = tail
        tail = Task { @MainActor [weak self] in
            await before?.value
            guard let self, let handle = self.handle, !self.closed else { return }
            let answer = try? await call(handle)
            await self.answered?()
            guard !self.closed, mine == self.ticket, let answer, !answer.closed else { return }
            self.apply(answer, edits: edits)
        }
    }

    /// Sends a change that has nothing to draw: typed text.
    private func tell(_ call: @escaping @MainActor (EventEditorHandle) async throws -> Void) {
        let before = tail
        tail = Task { @MainActor [weak self] in
            await before?.value
            guard let self, let handle = self.handle, !self.closed else { return }
            try? await call(handle)
        }
    }

    func apply(_ answer: EventFormData, edits: (title: Int, decline: Int)) {
        form = answer
        canSave = answer.canSave
        // Rust changed the title itself (a type fills in its name): take it
        // unless the person typed since.
        adopting = true
        if edits.title == titleEdits, answer.title != title { title = answer.title }
        if edits.decline == declineEdits, let declines = answer.declines, declines.message != declineMessage {
            declineMessage = declines.message
        }
        adopting = false
        watchUploads()
    }

    /// Waits until every change sent so far has been answered.
    public func settle() async {
        let last = tail
        await last?.value
        if tail != last { await settle() }
    }

    // MARK: Typed text

    private func titleEdited() {
        titleEdits += 1
        let text = title
        let before = tail
        tail = Task { @MainActor [weak self] in
            await before?.value
            guard let self, let handle = self.handle, !self.closed else { return }
            let can = (try? await handle.setTitle(text: text)) ?? false
            guard !self.closed, text == self.title else { return }
            self.canSave = can
        }
    }

    private func placeEdited() {
        let text = place
        tell { try await $0.setPlace(text: text) }
    }

    private func declineEdited() {
        declineEdits += 1
        let text = declineMessage
        tell { try await $0.setDeclineMessage(text: text) }
    }

    // MARK: The rows

    public func setKind(_ index: Int) { ask { try await $0.setType(index: UInt32(index)) } }
    public func setDeclines(_ index: Int) { ask { try await $0.setDeclines(index: UInt32(index)) } }
    public func setAllDay(_ on: Bool) { ask { try await $0.setAllDay(on: on) } }
    public func setStart(day: String, minutes: UInt32) { ask { try await $0.setStart(day: day, minutes: minutes) } }
    public func setEnd(day: String, minutes: UInt32) { ask { try await $0.setEnd(day: day, minutes: minutes) } }
    public func setZone(_ id: String) { ask { try await $0.setZone(id: id) } }
    public func setCalendar(_ index: Int) { ask { try await $0.setCalendar(index: UInt32(index)) } }

    /// Picks the Repeats row's entry. The one after the presets is Custom…,
    /// which opens its page and changes nothing until the page is done.
    public func setRepeat(_ index: Int) {
        if index == form.repeats.count - 1 {
            Task { await openCustom() }
        } else {
            ask { try await $0.setRepeat(index: UInt32(index)) }
        }
    }

    /// The zones whose names hold `search`.
    public func zones(_ search: String) async -> [FormZoneData] {
        guard let handle, let found = try? await handle.zones(search: search), !closed else { return [] }
        return found
    }

    // MARK: Guests

    private func notesEdited() {
        let text = notes
        tell { try await $0.setNotes(text: text) }
    }

    /// The question out for the word in the Guests field.
    @ObservationIgnored private var suggesting: Task<Void, Never>?

    private func guestsTyped() {
        guestEdits += 1
        guestsWrong = nil
        // A separator ends a guest, unless it sits inside quotes, as in
        // "Lee, Ann" <ann@example.com>.
        if let at = Self.lastSeparator(in: guests) {
            let head = String(guests[..<at])
            let tail = String(guests[guests.index(after: at)...]).trimmingCharacters(in: .whitespaces)
            Task { await addGuests(head, keeping: tail) }
            return
        }
        suggestTicket += 1
        let mine = suggestTicket
        let word = guests.trimmingCharacters(in: .whitespacesAndNewlines)
        // Return may not take a person found for the word as it was.
        chosen = nil
        guard !word.isEmpty else {
            suggestions = []
            suggesting = nil
            return
        }
        suggesting = Task { await suggest(word, ticket: mine) }
    }

    private static func lastSeparator(in text: String) -> String.Index? {
        var quoted = false
        var found: String.Index?
        for index in text.indices {
            switch text[index] {
            case "\"": quoted.toggle()
            case "," where !quoted, ";" where !quoted: found = index
            default: break
            }
        }
        return found
    }

    private func suggest(_ word: String, ticket mine: Int) async {
        let entered = form.guests.map(\.email)
        let found: [RecipientSuggestion]
        do {
            if let suggester {
                found = try await suggester(word, entered)
            } else {
                guard let mail = calendar?.mail else { return }
                found = try await mail.suggestRecipients(query: word, entered: entered, from: nil)
            }
        } catch {
            return
        }
        // The person typed on, or the sheet closed, while Rust looked.
        guard !closed, mine == suggestTicket else { return }
        suggesting = nil
        suggestions = found
        chosen = calendar?.mail.preselectedRecipient(typed: word, offered: found).map { Int($0) }
    }

    /// Return in the Guests field: takes the person highlighted, or the
    /// words as they were typed, once Rust answered for the word typed.
    public func submitGuests() async {
        if let suggesting {
            let mine = suggestTicket
            await suggesting.value
            guard !closed, mine == suggestTicket else { return }
        }
        if let chosen, suggestions.indices.contains(chosen) {
            await pick(chosen)
        } else {
            await addGuests()
        }
    }

    /// Adds the guests the field holds: what is no address stays in the
    /// field, with Rust's line under it.
    public func addGuests() async { await addGuests(guests, keeping: nil) }

    private func addGuests(_ text: String, keeping rest: String?) async {
        guard let handle, !closed, !text.trimmingCharacters(in: .whitespaces).isEmpty else {
            if let rest { guests = rest }
            return
        }
        suggestTicket += 1
        suggesting = nil
        suggestions = []
        chosen = nil
        let edits = guestEdits
        ticket += 1
        let mine = ticket
        guard let answer = try? await handle.addGuests(text: text) else { return }
        guard !closed, !answer.form.closed else { return }
        if mine == ticket { apply(answer.form, edits: (titleEdits, declineEdits)) }
        // Text typed since is the person's: only an untouched field takes the leftover.
        guard edits == guestEdits else { return }
        let left = answer.left
        guests = rest.map { left.isEmpty ? $0 : "\(left), \($0)" } ?? left
        guestsWrong = answer.wrong
    }

    /// Takes suggestion `index` as a guest.
    public func pick(_ index: Int) async {
        guard suggestions.indices.contains(index) else { return }
        let text = suggestions[index].text
        guests = ""
        await addGuests(text, keeping: nil)
    }

    /// Moves the highlight by `delta` rows.
    public func step(_ delta: Int) {
        guard !suggestions.isEmpty else { return }
        chosen = min(max((chosen ?? -1) + delta, 0), suggestions.count - 1)
    }

    public func closeSuggestions() {
        suggestTicket += 1
        suggesting = nil
        suggestions = []
        chosen = nil
    }

    public func removeGuest(_ index: Int) { ask { try await $0.removeGuest(index: UInt32(index)) } }
    public func setVideoCall(_ on: Bool) { ask { try await $0.setVideoCall(on: on) } }

    // MARK: Reminders and the rest

    public func addReminder() { ask { try await $0.addReminder() } }

    public func setReminder(_ index: Int, minutes: UInt32, byEmail: Bool) {
        ask { try await $0.setReminder(index: UInt32(index), minutes: minutes, byEmail: byEmail) }
    }

    public func removeReminder(_ index: Int) { ask { try await $0.removeReminder(index: UInt32(index)) } }
    /// Picks the colour at `index` of the form's list; the first is the calendar's own.
    public func setColor(_ index: Int) {
        ask { try await $0.setColor(index: index == 0 ? nil : UInt32(index)) }
    }
    public func setBusy(_ on: Bool) { ask { try await $0.setBusy(on: on) } }
    public func setPrivate(_ on: Bool) { ask { try await $0.setPrivate(on: on) } }

    // MARK: Files

    /// Attach File…: the panel the host gives, then each file goes up.
    public func attach() async {
        guard let calendar else { return }
        for file in await calendar.chooseAttachments() {
            attach(path: file.path)
        }
    }

    func attach(path: String) { ask { try await $0.attach(path: path) } }
    public func cancelUpload(_ id: UInt64) { ask { try await $0.cancelUpload(id: id) } }
    public func detach(_ index: Int) { ask { try await $0.detach(index: UInt32(index)) } }
    public func setShare(_ index: Int, _ on: Bool) { ask { try await $0.setShare(index: UInt32(index), on: on) } }
    public func grantAccess() { tell { try await $0.grantAccess() } }

    /// Reads the form again, for the progress of a file going up.
    public func refreshUploads() { ask { try await $0.uploads() } }

    /// While a file goes up, asks Rust how far it got every fifth of a second.
    private func watchUploads() {
        guard watching == nil, form.files.contains(where: { $0.state == .uploading }) else { return }
        watching = Task { @MainActor [weak self] in
            while let self, !self.closed, self.form.files.contains(where: { $0.state == .uploading }) {
                try? await Task.sleep(for: .milliseconds(200))
                guard !self.closed else { break }
                self.refreshUploads()
                await self.settle()
            }
            self?.watching = nil
        }
    }

    // MARK: Custom repeat

    /// Shows the Custom page, seeded from the draft's own rule.
    public func openCustom() async {
        guard let handle, let seed = try? await handle.customRepeat(), !closed else { return }
        custom = seed
    }

    /// Done: the page's rule becomes the draft's repeat.
    public func doneCustom() {
        guard let page = custom else { return }
        custom = nil
        ask { try await $0.setCustomRepeat(custom: page) }
    }

    /// Cancel or Escape: the Repeats row stays as it was.
    public func cancelCustom() { custom = nil }

    // MARK: Saving and closing

    /// Hands the event over to be written and closes the sheet. Rust's
    /// question, if the change needs one, and the outcome go to the window.
    @discardableResult
    public func save() async -> Bool {
        guard let handle, !closed, !saving else { return false }
        saving = true
        defer { saving = false }
        await settle()
        guard !closed, let written = try? await handle.save(), written else { return false }
        calendar?.closeEditor(self)
        return true
    }

    /// Escape or Cancel: nothing is written.
    public func cancel() { calendar?.closeEditor(self) }

    /// Ends the editor: answers still on their way are dropped.
    func end() {
        closed = true
        watching?.cancel()
        handle?.close()
        handle = nil
    }

    // MARK: Days

    /// A day as Rust says it, `2026-09-24`, as a date at noon in this zone.
    public static func date(of day: String) -> Date {
        var parts = DateComponents()
        let numbers = day.split(separator: "-").compactMap { Int($0) }
        if numbers.count == 3 { (parts.year, parts.month, parts.day) = (numbers[0], numbers[1], numbers[2]) }
        parts.hour = 12
        return Calendar(identifier: .gregorian).date(from: parts) ?? Date()
    }

    /// The day `date` falls on, as Rust says it.
    public static func day(of date: Date) -> String {
        let parts = Calendar(identifier: .gregorian).dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year ?? 1970, parts.month ?? 1, parts.day ?? 1)
    }
}

extension CalendarModel {
    /// Opens the editor on the event `spot` names, or its popover where the
    /// person may not edit it. A sheet that was open goes first.
    public func edit(_ spot: EventSpotData) {
        Task {
            guard let shown = await details(spot) else { return }
            if shown.edit { await openEditor(spot) } else { await show(spot) }
        }
    }

    public func openEditor(_ spot: EventSpotData) async {
        let mine = generation
        guard let handle else { return }
        guard let opened = (try? await handle.edit(spot: spot)) ?? nil else { return }
        await take(opened, mine)
    }

    /// The editor on a new event of `kind`, or the default type for none.
    public func newEvent(_ kind: EventTypeKind? = nil) async {
        let mine = generation
        guard let handle else { return }
        guard let opened = (try? await handle.newEvent(kind: kind)) ?? nil else { return }
        await take(opened, mine)
    }

    /// More Details in quick create: the editor with the title and picks so far.
    func moreDetails(_ shown: QuickEventModel) async {
        let mine = generation
        guard let handle, quick === shown else { return }
        let token = shown.data.token
        let (title, index, kind) = (
            shown.title.trimmingCharacters(in: .whitespacesAndNewlines), UInt32(shown.picked), shown.kind
        )
        quick = nil
        quickDay = nil
        ghost = nil
        guard
            let opened = (try? await handle.quickMore(token: token, title: title, calendar: index, kind: kind))
                ?? nil
        else { return }
        await take(opened, mine)
    }

    private func take(_ opened: EventEditorHandle, _ mine: Int) async {
        let form = try? await opened.form()
        guard mine == generation, !closed, let form, !form.closed else {
            opened.close()
            return
        }
        popover = nil
        more = nil
        editor?.end()
        editor = EventEditorModel(handle: opened, form: form, calendar: self)
    }

    /// Takes the sheet away.
    func closeEditor(_ shown: EventEditorModel) {
        guard editor === shown else { return }
        shown.end()
        editor = nil
    }
}
