import Foundation
import Observation
import PenguinMailFFI

/// A sheet that asks for a name, a color or an address: New Calendar, Rename,
/// Subscribe and Subscribe to Calendar Link. Rust says its heading, its words and what the field
/// starts with; the sheet keeps what the person types.
@MainActor @Observable
public final class CalendarSheetState: Identifiable {
    public enum Kind: Equatable {
        case new(account: Int64)
        case rename(account: Int64, calendar: String)
        case subscribe(account: Int64)
        /// A public calendar's link, which belongs to no account.
        case link
    }

    public let id = UUID()
    public let kind: Kind
    public let data: CalendarSheetData
    public var text: String
    /// The optional name a calendar link takes.
    public var name = ""
    public var color: UInt32
    /// Rust is making the change.
    public internal(set) var saving = false
    /// Whether the address typed is one Rust would subscribe to.
    public internal(set) var addressOK = false

    init(kind: Kind, data: CalendarSheetData) {
        self.kind = kind
        self.data = data
        text = data.text
        color = data.color
    }

    /// Save may go ahead: a name that is not blank (and, to rename, not the
    /// same), or an address Rust takes.
    public var canSave: Bool {
        guard !saving else { return false }
        let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        switch kind {
        case .new: return !typed.isEmpty
        case .rename: return !typed.isEmpty && typed != data.text
        case .subscribe, .link: return addressOK
        }
    }
}

/// A question before a calendar is deleted or unsubscribed from.
@MainActor @Observable
public final class CalendarAskState: Identifiable {
    public enum Kind: Equatable {
        case delete(account: Int64, calendar: String)
        case unsubscribe(account: Int64, calendar: String)
    }

    public let id = UUID()
    public let kind: Kind
    public let data: CalendarAskData
    public internal(set) var working = false

    init(kind: Kind, data: CalendarAskData) {
        self.kind = kind
        self.data = data
    }
}

/// The Holiday Calendars sheet: each region, with a switch.
@MainActor @Observable
public final class HolidaysState: Identifiable {
    public let id = UUID()
    public let account: Int64
    public let body: String
    public internal(set) var regions: [HolidayRegionData]
    /// The regions whose switch is waiting for Rust.
    public internal(set) var working: Set<String> = []

    init(account: Int64, body: String, regions: [HolidayRegionData]) {
        self.account = account
        self.body = body
        self.regions = regions
    }
}

/// What the calendar's sidebar does: ticking and hiding calendars, the row
/// menu, the sheets that make, rename and subscribe, the questions before a
/// deletion, the holiday regions, the waiting cards and the mini month. Rust
/// words and decides each; this keeps the sheet that is open and says how an
/// edit went.
@MainActor @Observable
public final class CalendarSidebarModel {
    public var sheet: CalendarSheetState?
    public var ask: CalendarAskState?
    public var holidays: HolidaysState?
    /// The label colors a swatch can take, from the sidebar Rust drew.
    public var colors: [CalendarColorData] { calendar.sidebar?.colors ?? [] }

    @ObservationIgnored unowned let calendar: CalendarModel
    /// Says a line at the foot of the window.
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// Takes the person to what an account needs: Connect, Grant Access or
    /// Sign In Again.
    @ObservationIgnored public var fix: (Int64, CalendarFixKind) -> Void = { _, _ in }
    /// Shows the conversation a waiting card's Open mail names.
    @ObservationIgnored public var openMail: (ThreadKey) -> Void = { _ in }
    /// Removes a calendar-only account, after its question.
    @ObservationIgnored public var removeAccount: (Int64) -> Void = { _ in }

    public init(calendar: CalendarModel) {
        self.calendar = calendar
    }

    var handle: CalendarHandle? { calendar.handle }

    // MARK: The list

    /// The check beside a calendar: Rust shows or hides its events and reads
    /// the week again.
    public func tick(_ row: CalendarListRowData, on: Bool) async {
        guard let handle else { return }
        let outcome = try? await handle.setShown(account: row.account, calendar: row.calendar, shown: on)
        finished(outcome, account: row.account)
    }

    public func mute(_ row: CalendarListRowData, on: Bool) async {
        try? await handle?.setMuted(account: row.account, calendar: row.calendar, muted: on)
    }

    public func fold(_ account: CalendarAccountData, on: Bool) async {
        try? await handle?.setFolded(account: account.account, folded: on)
    }

    public func birthdays(on: Bool) async {
        try? await handle?.setBirthdays(on: on)
    }

    /// Shows the tasks with a date in the calendar, or hides them.
    public func tasks(on: Bool) async {
        try? await handle?.setTasks(on: on)
    }

    public func hide(_ row: CalendarListRowData) async {
        await setListed(account: row.account, calendar: row.calendar, listed: false)
    }

    public func unhide(_ hidden: HiddenCalendarData) async {
        await setListed(account: hidden.account, calendar: hidden.calendar, listed: true)
    }

    private func setListed(account: Int64, calendar id: String, listed: Bool) async {
        guard let handle else { return }
        let outcome = try? await handle.setListed(account: account, calendar: id, listed: listed)
        finished(outcome, account: account)
    }

    public func recolor(_ row: CalendarListRowData, to color: UInt32?) async {
        guard let handle else { return }
        let outcome = try? await handle.recolorCalendar(
            account: row.account, calendar: row.calendar, color: color)
        finished(outcome, account: row.account)
    }

    /// Does what a row menu item says. The ones that open a sheet or a
    /// question do so; Color takes its own submenu.
    public func choose(_ item: CalendarRowItemData, of row: CalendarListRowData) async {
        switch item.kind {
        case .hide: await hide(row)
        case .muteReminders: await mute(row, on: !item.checked)
        case .rename: await beginRename(row)
        case .delete: await beginDelete(row)
        case .unsubscribe: await beginUnsubscribe(row)
        case .refresh: await refresh(row)
        case .color: break
        }
    }

    public func add(_ kind: AddCalendarKind, to account: AddCalendarData) async {
        switch kind {
        case .new: await beginNew(account: account.account)
        case .subscribe: await beginSubscribe(account: account.account)
        case .holidays: await beginHolidays(account: account.account)
        }
    }

    // MARK: The sheets

    public func beginNew(account: Int64) async {
        guard let handle else { return }
        let page = try? await handle.newCalendarPage(account: account)
        // A calendar that closed while Rust answered shows no sheet.
        guard !calendar.closed else { return }
        guard let page else { return fix(account, .grantAccess) }
        sheet = CalendarSheetState(kind: .new(account: account), data: page)
    }

    public func beginRename(_ row: CalendarListRowData) async {
        guard let handle else { return }
        let page = try? await handle.renamePage(account: row.account, calendar: row.calendar)
        guard !calendar.closed else { return }
        guard let page else { return fix(row.account, .grantAccess) }
        sheet = CalendarSheetState(kind: .rename(account: row.account, calendar: row.calendar), data: page)
    }

    public func beginSubscribe(account: Int64) async {
        guard let handle else { return }
        let page = try? await handle.subscribePage(account: account)
        guard !calendar.closed else { return }
        guard let page else { return fix(account, .grantAccess) }
        sheet = CalendarSheetState(kind: .subscribe(account: account), data: page)
    }

    /// Add Calendar's Subscribe to Calendar Link, which needs no account.
    public func beginLink() async {
        guard let handle else { return }
        let page = try? await handle.linkPage()
        guard !calendar.closed, let page else { return }
        sheet = CalendarSheetState(kind: .link, data: page)
    }

    /// Reads a subscription by link again now; a failure says why.
    public func refresh(_ row: CalendarListRowData) async {
        guard let handle else { return }
        let outcome = try? await handle.refreshLink(account: row.account, calendar: row.calendar)
        finished(outcome, account: row.account)
    }

    /// The address typed in the Subscribe sheet changed.
    public func typed(_ state: CalendarSheetState) {
        switch state.kind {
        case .subscribe, .link: break
        default: return
        }
        state.addressOK = calendar.mail.canSubscribe(address: state.text)
    }

    /// Save, in a sheet. A closed sheet, or one a newer one replaced, takes
    /// no answer.
    public func save(_ state: CalendarSheetState) async {
        guard let handle, state.canSave else { return }
        state.saving = true
        let outcome: CalendarEditOutcome?
        let account: Int64
        switch state.kind {
        case .new(let id):
            account = id
            outcome = try? await handle.newCalendar(account: id, name: state.text, color: state.color)
        case .rename(let id, let name):
            account = id
            outcome = try? await handle.renameCalendar(account: id, calendar: name, name: state.text)
        case .subscribe(let id):
            account = id
            outcome = try? await handle.subscribe(account: id, address: state.text)
        case .link:
            // A link belongs to no account, so no permission is asked for.
            account = 0
            outcome = try? await handle.subscribeToLink(link: state.text, name: state.name)
        }
        state.saving = false
        // The sheet was closed while Rust worked: the change stands and the
        // sheet does not come back.
        guard sheet === state else { return finished(outcome, account: account) }
        if case .failed? = outcome {
            // A refusal keeps the sheet open, with the line said under it.
        } else {
            sheet = nil
        }
        finished(outcome, account: account)
    }

    public func cancelSheet() {
        guard sheet?.saving != true else { return }
        sheet = nil
    }

    // MARK: The questions

    public func beginDelete(_ row: CalendarListRowData) async {
        guard let handle else { return }
        let question = try? await handle.deleteQuestion(account: row.account, calendar: row.calendar)
        guard !calendar.closed else { return }
        guard let question else { return fix(row.account, .grantAccess) }
        ask = CalendarAskState(kind: .delete(account: row.account, calendar: row.calendar), data: question)
    }

    public func beginUnsubscribe(_ row: CalendarListRowData) async {
        guard let handle else { return }
        let question = try? await handle.unsubscribeQuestion(account: row.account, calendar: row.calendar)
        guard !calendar.closed else { return }
        guard let question else { return fix(row.account, .grantAccess) }
        ask = CalendarAskState(
            kind: .unsubscribe(account: row.account, calendar: row.calendar), data: question)
    }

    /// The verb, in a question.
    public func confirm(_ state: CalendarAskState) async {
        guard let handle, !state.working else { return }
        state.working = true
        let outcome: CalendarEditOutcome?
        let account: Int64
        switch state.kind {
        case .delete(let id, let name):
            account = id
            outcome = try? await handle.deleteCalendar(account: id, calendar: name)
        case .unsubscribe(let id, let name):
            account = id
            outcome = try? await handle.unsubscribe(account: id, calendar: name)
        }
        state.working = false
        if ask === state { ask = nil }
        finished(outcome, account: account)
    }

    public func cancelAsk() {
        guard ask?.working != true else { return }
        ask = nil
    }

    // MARK: Holiday calendars

    public func beginHolidays(account: Int64) async {
        guard let handle else { return }
        let regions = try? await handle.holidays(account: account)
        guard !calendar.closed else { return }
        guard let regions, !regions.isEmpty else { return fix(account, .grantAccess) }
        let address = calendar.sidebar?.accounts.first { $0.account == account }?.address ?? ""
        holidays = HolidaysState(account: account, body: calendar.mail.holidaysBody(address: address), regions: regions)
    }

    /// A region's switch.
    public func setHoliday(_ region: HolidayRegionData, on: Bool) async {
        guard let handle, let state = holidays, !state.working.contains(region.id) else { return }
        state.working.insert(region.id)
        let outcome = try? await handle.setHoliday(account: state.account, region: region.id, on: on)
        state.working.remove(region.id)
        finished(outcome, account: state.account)
    }

    /// The list changed: a sheet of holiday regions asks Rust which of them
    /// the account has now.
    func sidebarChanged() {
        guard let state = holidays, let handle else { return }
        Task { [weak self] in
            guard let fresh = try? await handle.holidays(account: state.account),
                self?.holidays === state, !fresh.isEmpty
            else { return }
            state.regions = fresh
        }
    }

    public func closeHolidays() {
        holidays = nil
    }

    // MARK: The mini month and the waiting cards

    public func stepMonth(_ by: Int32) {
        handle?.miniStep(by: by)
    }

    public func go(to day: String) {
        calendar.goTo(day)
    }

    /// A waiting card: the page goes to the invitation and opens it.
    public func open(_ card: WaitingCardData) {
        handle?.openWaiting(spot: card.spot)
    }

    public func openMail(of card: WaitingCardData) {
        guard let key = card.mail else { return }
        openMail(key)
    }

    // MARK: How an edit went

    func finished(_ outcome: CalendarEditOutcome?, account: Int64) {
        switch outcome {
        case .done(let line)?:
            if let line { say(line) }
        case .needsPermission?:
            fix(account, .grantAccess)
        case .failed(let line)?:
            say(line)
        case .closed?, nil:
            break
        }
    }
}
