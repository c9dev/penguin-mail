import Foundation
import Observation
import PenguinMailFFI

/// What a calendar file's handle said, in order.
enum CalendarFileEvent: Sendable {
    case card(InvitationCardData?)
    case problem(title: String, why: String)
    case note(String?)
    case toast(String)
}

/// Carries Rust's calls to the window's model, which reads them on the
/// main actor.
final class CalendarFileBridge: CalendarFileSink {
    private let events: AsyncStream<CalendarFileEvent>.Continuation

    private init(_ events: AsyncStream<CalendarFileEvent>.Continuation) {
        self.events = events
    }

    static func make() -> (AsyncStream<CalendarFileEvent>, CalendarFileBridge) {
        let (stream, continuation) = AsyncStream.makeStream(of: CalendarFileEvent.self)
        return (stream, CalendarFileBridge(continuation))
    }

    func card(card: InvitationCardData?) { events.yield(.card(card)) }
    func problem(title: String, why: String) { events.yield(.problem(title: title, why: why)) }
    func note(note: String?) { events.yield(.note(note)) }
    func toast(text: String) { events.yield(.toast(text)) }
}

/// A calendar file in a window of its own: the card for its events, the
/// calendars they can go on and Add. Rust reads the file and words every
/// line; this holds what it said and sends the presses back.
@MainActor @Observable
public final class CalendarFileModel {
    /// The file the window shows.
    public let url: URL
    public private(set) var card: InvitationCardData?
    /// The title and the words under it, when the file gave no events.
    public private(set) var problem: (title: String, why: String)?
    /// A line under the card, as when no account has a calendar.
    public private(set) var note: String?
    /// What to say at the bottom of the window, once.
    public private(set) var toast: String? { didSet { toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0

    /// Raises the main window on the calendar. The host sets it.
    public var showCalendar: () -> Void = {}
    /// Closes the window. The host sets it.
    public var closeWindow: () -> Void = {}

    private let mail: PenguinMail
    private var handle: CalendarFileHandle?
    private var task: Task<Void, Never>?

    public init(mail: PenguinMail, url: URL) {
        self.mail = mail
        self.url = url
    }

    /// The window's title: the file's name.
    public var title: String { url.lastPathComponent }

    /// Whether Add to Calendar does anything: it needs a calendar to
    /// add to, which Rust offers once the accounts have listed them.
    public var canAdd: Bool { card?.targets.isEmpty == false }

    /// Opens the file. The host calls it as the window appears.
    public func start() {
        guard handle == nil else { return }
        let (events, sink) = CalendarFileBridge.make()
        handle = mail.openCalendarFile(path: url.path, sink: sink)
        task = Task { [weak self] in
            for await event in events {
                guard let self else { return }
                self.apply(event)
            }
        }
    }

    /// Lets go of the file. The window closing calls it.
    public func stop() {
        task?.cancel()
        task = nil
        handle = nil
    }

    func apply(_ event: CalendarFileEvent) {
        switch event {
        case .card(let card): self.card = card
        case .problem(let title, let why): problem = (title, why)
        case .note(let note): self.note = note
        case .toast(let text): toast = text
        }
    }

    /// Adds the events the person picked, or all, to `target`.
    public func add(to target: AddTargetData, picked: [UInt32]) async {
        guard let handle else { return }
        do {
            let line = try await handle.add(
                account: target.account, calendar: target.calendar, picked: picked)
            // The window closed while the events went: nobody is reading.
            guard self.handle === handle, !line.isEmpty else { return }
            toast = line
        } catch {
            guard self.handle === handle else { return }
            toast = (error as? FfiError)?.reason ?? error.localizedDescription
        }
    }

    /// Shows the calendar on the added event and closes this window, as the
    /// card's button means: the file has done its work.
    public func showInCalendar() async {
        guard let handle else { return }
        guard (try? await handle.showInCalendar()) == true, self.handle === handle else { return }
        showCalendar()
        closeWindow()
    }

    public func dismissToast() {
        toast = nil
    }
}
