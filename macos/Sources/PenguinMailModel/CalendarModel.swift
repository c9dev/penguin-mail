import Foundation
import Observation
import PenguinMailFFI

/// The calendar page the main window shows: the header, the day or week
/// Rust laid out, and where to scroll. Rust reads and places everything;
/// this keeps what it said and hands the person's presses back. Closing it
/// ends the page: an answer that comes after that goes nowhere.
@MainActor @Observable
public final class CalendarModel {
    /// The header: the title, the view switch, the arrows and New Event.
    public private(set) var bar: CalendarBarData?
    /// The days, their blocks and the hours around them.
    public private(set) var page: CalendarPageData?
    /// The sizes Rust's placement shares with the drawing.
    public private(set) var metrics: CalendarMetricsData?
    /// The hour the time grid scrolls to, with a number so asking for the
    /// same hour twice scrolls twice.
    public private(set) var scroll: ScrollRequest?

    /// The agenda's days, as Rust has sent them.
    public private(set) var agenda: [AgendaDayData] = []
    /// Rust says the copy holds nothing earlier than the agenda's first day.
    public private(set) var noEarlier = false
    /// Counts the agenda's fresh lists: each one starts at its top.
    public private(set) var agendaStarts = 0
    /// The day the agenda held first before earlier days went above it, so
    /// the list can keep it where it was; the number tells one such change
    /// from the next.
    public private(set) var agendaKept: KeptDay?
    /// What the search found, a heading per day.
    public private(set) var results: [AgendaDayData] = []
    /// Why the search lists nothing, in Rust's words.
    public private(set) var noResults: String?
    /// The mini month and the calendar list, as Rust says them.
    public private(set) var sidebar: CalendarSidebarData?
    /// The invitations waiting for an answer.
    public private(set) var waiting: [WaitingCardData] = []
    /// The event whose popover Rust asked to show: Show in Calendar, a
    /// waiting card, a reminder or a search result opened it.
    public internal(set) var popover: EventPopover?
    /// What a "N more" card hides, while its list shows.
    public internal(set) var more: MoreEvents?
    @ObservationIgnored var popoverTicket = 0
    /// The event editor's sheet, while one is open.
    public internal(set) var editor: EventEditorModel?
    /// The quick create popover, while one is open.
    public internal(set) var quick: QuickEventModel?
    /// The Month cell quick create hangs from, when a click or N on a day opened it.
    public internal(set) var quickDay: String?
    /// The span a ghost block marks on the grid: where quick create points.
    public internal(set) var ghost: EventSpanData?
    /// Where a card the person dropped or nudged sits until Rust has
    /// written the move and the page draws it there, or turned it down.
    public internal(set) var landed: [EventSpotData: EventSpanData] = [:]
    /// The block with the keyboard focus, which Shift with the arrows nudges.
    public internal(set) var focused: EventSpotData?
    /// Counts the times the page closed, so an answer that comes after one
    /// does not touch the page that follows.
    @ObservationIgnored var generation = 0
    /// How a drop reaches Rust. A test holds an answer here.
    @ObservationIgnored var mover: (@MainActor (EventSpotData, EventSpanData) async -> EventChangeOutcome)?
    /// How quick create opens. A test holds an answer here.
    @ObservationIgnored var quickOpener:
        (@MainActor (EventSpotData?, Int64?, String?, EventSpanData?) async -> QuickEventData?)?
    /// How a quick create saves. A test holds an answer here.
    @ObservationIgnored var quickSaver:
        (@MainActor (UInt64, String, UInt32, EventTypeKind) async -> EventChangeOutcome)?
    /// Times a switch to this space. The host sets it.
    @ObservationIgnored public var trace: SwitchTrace?
    /// Says a line at the foot of the window. The host sets it.
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// The files the person picks to attach to an event. The host sets it.
    @ObservationIgnored public var chooseAttachments: @MainActor () async -> [URL] = { [] }
    /// Opens an address in the browser. The host sets it.
    @ObservationIgnored public var openURL: (String) -> Void = { _ in }
    /// Shows the conversation an invitation came in. The host sets it.
    @ObservationIgnored public var openMail: (ThreadKey) -> Void = { _ in }
    /// Opens Add Account on its calendar page, from the empty page's Add
    /// Calendar.
    @ObservationIgnored public var addCalendarAccount: () -> Void = {}
    /// The words in the search field.
    public var searchText = ""
    /// A search is on: the page gives way to its results.
    public private(set) var searching = false

    public struct KeptDay: Equatable {
        public let day: String
        public let number: Int
    }

    public struct ScrollRequest: Equatable {
        public let hour: Double
        public let number: Int
    }

    let mail: PenguinMail
    @ObservationIgnored var handle: CalendarHandle?
    @ObservationIgnored private var bridge: CalendarBridge?
    @ObservationIgnored private(set) var closed = true
    @ObservationIgnored private var opening = false
    @ObservationIgnored private var scrolls = 0

    /// The sidebar's work: the list, the sheets and the mini month.
    @ObservationIgnored public private(set) var side: CalendarSidebarModel!

    public init(mail: PenguinMail) {
        self.mail = mail
        side = CalendarSidebarModel(calendar: self)
    }

    /// Opens the page, which then reads and draws. A page already open stays.
    public func open() async {
        closed = false
        guard handle == nil, !opening else { return }
        opening = true
        defer { opening = false }
        let bridge = CalendarBridge()
        bridge.model = self
        guard let opened = try? await mail.openCalendar(sink: bridge) else { return }
        // A window closed while the page was opening wants none.
        guard !closed else {
            opened.close()
            return
        }
        metrics = mail.calendarMetrics()
        self.bridge = bridge
        handle = opened
        startClock()
    }

    /// How often the page is drawn again so the red line at now moves, as
    /// GTK's grid does every minute. Tests shorten it.
    @ObservationIgnored var clockInterval: Duration = .seconds(60)
    @ObservationIgnored private var clock: Task<Void, Never>?
    /// How many pages Rust has drawn, for tests.
    public private(set) var pagesHeard = 0

    private func startClock() {
        clock?.cancel()
        clock = Task { [weak self] in
            while !Task.isCancelled {
                guard let interval = self?.clockInterval else { return }
                try? await Task.sleep(for: interval)
                guard !Task.isCancelled, let self, !self.closed else { return }
                // Rust draws nothing while the calendar is off screen.
                self.dayChanged()
            }
        }
    }

    /// Closes the page: no answer is wanted any more.
    public func close() {
        closed = true
        clock?.cancel()
        clock = nil
        agenda = []
        sidebar = nil
        waiting = []
        results = []
        noResults = nil
        searching = false
        noEarlier = false
        handle?.close()
        handle = nil
        bridge = nil
        page = nil
        bar = nil
        scroll = nil
        popover = nil
        more = nil
        popoverTicket += 1
        generation += 1
        editor?.end()
        editor = nil
        quick = nil
        quickDay = nil
        ghost = nil
        landed = [:]
        settled = []
        focused = nil
        side.sheet = nil
        side.ask = nil
        side.holidays = nil
        dateAsked = false
    }

    /// Whether the calendar is on screen. Off screen the page draws
    /// nothing, and it reads afresh when it comes back.
    public func onScreen(_ shown: Bool) {
        handle?.onScreen(shown: shown)
    }

    public func setView(_ view: CalendarViewKind) { handle?.setView(view: view) }
    public func step(_ by: Int32) { handle?.step(by: by) }
    public func today() { handle?.today() }
    /// Goes to `day`, as `2026-09-24`.
    public func goTo(_ day: String) { handle?.goTo(day: day) }
    /// Says midnight passed.
    public func dayChanged() { handle?.dayChanged() }

    /// Whether the Go to Date sheet is up.
    public var dateAsked = false
    /// Whether a Refresh is running: the toolbar button turns into a
    /// spinner until Rust says the pass ended.
    public private(set) var refreshing = false

    /// Puts the Go to Date sheet up.
    public func askForDate() { dateAsked = true }

    /// Shows the day a sheet picked, as `2026-09-24`, and puts the sheet away.
    public func goToDate(_ day: String) {
        dateAsked = false
        goTo(day)
    }

    /// Starts a sync of every account's calendars. A second press while one
    /// runs waits for it.
    public func refresh() async {
        guard !refreshing, !closed else { return }
        refreshing = true
        await mail.refreshCalendars()
        refreshing = false
    }

    /// Whether a sheet, the editor or the quick event holds the keyboard, so
    /// the letters are not the calendar's.
    var modal: Bool {
        dateAsked || editor != nil || quick != nil || side.sheet != nil || side.ask != nil
            || side.holidays != nil
    }

    /// Hands a key press to Rust, which says whether it is one of the
    /// calendar's own. True when it was, and the press is not to go on; the
    /// letters give way while a field has the focus or a sheet is up.
    public func letter(_ press: KeyPressData, typing: Bool) -> Bool {
        if modal { return false }
        // Shift with the arrows nudges the block with the focus.
        if !typing, let focused, handle != nil, let key = mail.gridLetter(press: press) {
            Task { await nudge(focused, key) }
            return true
        }
        guard handle != nil, let key = mail.calendarLetter(press: press, typing: typing) else {
            return false
        }
        run(key)
        return true
    }

    /// What a calendar key asks for.
    public func run(_ key: CalendarKeyKind) {
        switch key {
        case .today: today()
        case .day: setView(.day)
        case .week: setView(.week)
        case .month: setView(.month)
        case .agenda: setView(.agenda)
        case .previous: step(-1)
        case .next: step(1)
        case .search:
            searchRequested += 1
        case .newEvent:
            // A quick popover hangs off the time grid or a month cell. Where
            // there is none, in the agenda, among search results or in a
            // month that does not hold today, N opens the editor.
            if hostsQuickPopover {
                Task { await openQuick(focused: focused, day: monthSlotDay) }
            } else {
                Task { await newEvent() }
            }
        case .goToDate: askForDate()
        case .refresh: Task { await refresh() }
        case .delete:
            if let focused { Task { _ = await delete(focused) } }
        case .undo:
            requested(key)
        }
    }

    /// Whether the page on screen has a place for the quick event's popover.
    var hostsQuickPopover: Bool {
        guard !searching, let view = page?.view else { return false }
        switch view {
        case .day, .week: return true
        case .month: return monthSlotDay != nil
        case .agenda: return false
        }
    }

    /// The day N opens quick create on in Month: today, a month cell having
    /// no time of its own to point at. Nil for the grids, which use a slot.
    var monthSlotDay: String? {
        guard page?.view == .month else { return nil }
        return page?.weeks.lazy.flatMap(\.days).first(where: \.today)?.day
    }

    /// Counts Command-F presses: the toolbar's search field takes the focus.
    public private(set) var searchRequested = 0

    /// A key whose work belongs to a later part of the window: the host sets
    /// it as those parts arrive.
    @ObservationIgnored public var requested: (CalendarKeyKind) -> Void = { _ in }

    // MARK: Tasks

    /// Shows a task on the Tasks page, and ticks one. The host sets them.
    @ObservationIgnored public var openTask: (Int64) -> Void = { _ in }
    @ObservationIgnored public var tickTask: (Int64) -> Void = { _ in }

    /// A press on a task's name, wherever the calendar lists it.
    public func show(task id: Int64) {
        closeMore()
        openTask(id)
    }

    /// A press on a task's ring.
    public func tick(task id: Int64) {
        closeMore()
        tickTask(id)
    }

    // MARK: What Rust says

    func heard(bar: CalendarBarData) {
        guard !closed else { return }
        self.bar = bar
    }

    func heard(page: CalendarPageData) {
        guard !closed else { return }
        pagesHeard += 1
        trace?.note("calendar page arrived (\(page.timed.count) timed, \(page.strip.count) all-day)")
        self.page = page
        // A focus on an event the page no longer draws is gone: Delete and
        // the nudge keys would act on an event nobody sees.
        if let held = focused,
            !page.timed.contains(where: { $0.block.spot == held })
                && !page.strip.contains(where: { $0.block.spot == held })
        {
            focused = nil
        }
        // A card that was written to its new place is drawn there now; one
        // still on its way keeps where the person put it.
        landed = landed.filter { held in
            !settled.contains(held.key)
                && (page.timed.contains { $0.block.spot == held.key }
                    || page.strip.contains { $0.block.spot == held.key })
        }
        settled = []
    }

    /// The cards whose write finished and which wait for the next page to
    /// go home.
    @ObservationIgnored var settled: Set<EventSpotData> = []

    func heard(nudgeOver spot: EventSpotData, done: Bool) {
        guard !closed else { return }
        if done {
            if landed[spot] != nil { settled.insert(spot) }
        } else {
            landed[spot] = nil
        }
    }

    func heard(scroll hour: Double) {
        guard !closed else { return }
        scrolls += 1
        scroll = ScrollRequest(hour: hour, number: scrolls)
    }

    func heard(agenda change: AgendaChange) {
        guard !closed else { return }
        switch change {
        case .replace(let days):
            agenda = days
            noEarlier = false
            agendaStarts += 1
        case .redraw(let days):
            agenda = days
        case .prepend(let days):
            if let first = agenda.first {
                agendaKept = KeptDay(day: first.day, number: (agendaKept?.number ?? 0) + 1)
            }
            agenda = AgendaJoin.days(days, then: agenda)
        case .append(let days):
            agenda = AgendaJoin.days(agenda, then: days)
        case .noEarlier:
            noEarlier = true
        }
    }

    func heard(sidebar: CalendarSidebarData) {
        guard !closed else { return }
        self.sidebar = sidebar
        side.sidebarChanged()
    }

    func heard(opened details: EventDetailsData) {
        guard !closed else { return }
        popoverTicket += 1
        Task { await present(details) }
    }

    func heard(waiting cards: [WaitingCardData]) {
        guard !closed else { return }
        waiting = cards
    }

    func heard(results days: [AgendaDayData], none: String?) {
        guard !closed, searching else { return }
        results = days
        noResults = none
    }

    // MARK: The agenda, the month and the search

    /// Shows `day` alone, as a click on its number does.
    public func openDay(_ day: String) { handle?.openDay(day: day) }

    /// The rows of an event's popover, as Rust words them.
    public func details(_ spot: EventSpotData) async -> EventDetailsData? {
        guard let handle, let shown = try? await handle.details(spot: spot), !closed else { return nil }
        return shown
    }

    /// The conversation an event's invitation arrived in, once Rust finds it.
    public func invitationMail(_ spot: EventSpotData) async -> ThreadKey? {
        guard let handle, let key = try? await handle.invitationMail(spot: spot), !closed else { return nil }
        return key
    }

    /// The rows of the events a "N more" card hides.
    public func rows(_ spots: [EventSpotData]) async -> [AgendaRowData] {
        guard let handle, let rows = try? await handle.rows(spots: spots), !closed else { return [] }
        return rows
    }
    /// The agenda scrolled near its end.
    public func nearEnd() { handle?.nearEnd() }
    /// The agenda scrolled to its top.
    public func nearStart() { handle?.nearStart() }
    /// The page's size, which the month's rows are laid out for.
    public func resized(width: Double, height: Double) { handle?.resized(width: width, height: height) }

    /// Lists the events that mention `text`; empty text ends the search.
    public func search(_ text: String) {
        searchText = text
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty else {
            if searching { endSearch() }
            return
        }
        searching = true
        handle?.search(text: text)
    }

    /// Leaves the search: the page it covered comes back.
    public func endSearch() {
        let was = searching
        searching = false
        searchText = ""
        results = []
        noResults = nil
        if was { handle?.endSearch() }
    }

    /// Goes to the day a result falls on and opens it.
    public func pick(_ spot: EventSpotData) {
        searching = false
        searchText = ""
        results = []
        noResults = nil
        handle?.pickResult(spot: spot)
    }
}

/// Puts agenda days together: the days Rust sends for one end of the list
/// may end, or start, on the day the list already holds, when an event
/// that began before it runs in. Their rows then go in the one day.
public enum AgendaJoin {
    public static func days(_ earlier: [AgendaDayData], then later: [AgendaDayData]) -> [AgendaDayData] {
        guard let meeting = earlier.last, let next = later.first, meeting.day == next.day else {
            return earlier + later
        }
        let joined = AgendaDayData(day: next.day, heading: next.heading, rows: meeting.rows + next.rows)
        return earlier.dropLast() + [joined] + later.dropFirst()
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class CalendarBridge: CalendarSink, @unchecked Sendable {
    @MainActor weak var model: CalendarModel?

    func bar(bar: CalendarBarData) {
        Task { @MainActor [weak self] in self?.model?.heard(bar: bar) }
    }

    func page(page: CalendarPageData) {
        Task { @MainActor [weak self] in self?.model?.heard(page: page) }
    }

    func scroll(hour: Double) {
        Task { @MainActor [weak self] in self?.model?.heard(scroll: hour) }
    }

    func agenda(change: AgendaChange) {
        Task { @MainActor [weak self] in self?.model?.heard(agenda: change) }
    }

    func sidebar(sidebar: CalendarSidebarData) {
        Task { @MainActor [weak self] in self?.model?.heard(sidebar: sidebar) }
    }

    func nudgeOver(spot: EventSpotData, done: Bool) {
        Task { @MainActor [weak self] in self?.model?.heard(nudgeOver: spot, done: done) }
    }

    func showDetails(details: EventDetailsData) {
        Task { @MainActor [weak self] in self?.model?.heard(opened: details) }
    }

    func waiting(cards: [WaitingCardData]) {
        Task { @MainActor [weak self] in self?.model?.heard(waiting: cards) }
    }

    func results(days: [AgendaDayData], none: String?) {
        Task { @MainActor [weak self] in self?.model?.heard(results: days, none: none) }
    }
}
