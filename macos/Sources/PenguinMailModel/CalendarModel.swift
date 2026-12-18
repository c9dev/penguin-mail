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

    public struct ScrollRequest: Equatable {
        public let hour: Double
        public let number: Int
    }

    private let mail: PenguinMail
    @ObservationIgnored private var handle: CalendarHandle?
    @ObservationIgnored private var bridge: CalendarBridge?
    @ObservationIgnored private var closed = true
    @ObservationIgnored private var opening = false
    @ObservationIgnored private var scrolls = 0

    public init(mail: PenguinMail) {
        self.mail = mail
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
    }

    /// Closes the page: no answer is wanted any more.
    public func close() {
        closed = true
        handle?.close()
        handle = nil
        bridge = nil
        page = nil
        bar = nil
        scroll = nil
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

    /// Hands a key press to Rust, which says whether it is one of the
    /// calendar's own. True when it was, and the press is not to go on; the
    /// letters give way while a field has the focus.
    public func letter(_ press: KeyPressData, typing: Bool) -> Bool {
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
        case .search, .delete, .newEvent, .goToDate, .undo, .refresh:
            requested(key)
        }
    }

    /// A key whose work belongs to a later part of the window: the host sets
    /// it as those parts arrive.
    @ObservationIgnored public var requested: (CalendarKeyKind) -> Void = { _ in }

    // MARK: What Rust says

    func heard(bar: CalendarBarData) {
        guard !closed else { return }
        self.bar = bar
    }

    func heard(page: CalendarPageData) {
        guard !closed else { return }
        self.page = page
    }

    func heard(scroll hour: Double) {
        guard !closed else { return }
        scrolls += 1
        scroll = ScrollRequest(hour: hour, number: scrolls)
    }

    func heard(agenda change: AgendaChange) {}
    func heard(results rows: [AgendaRowData], none: String?) {}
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

    func results(rows: [AgendaRowData], none: String?) {
        Task { @MainActor [weak self] in self?.model?.heard(results: rows, none: none) }
    }
}
