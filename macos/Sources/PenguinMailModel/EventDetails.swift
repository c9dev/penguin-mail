import Foundation
import Observation
import PenguinMailFFI

/// The popover of one event: Rust's rows, and what a person does in it.
/// Rust words every row and decides which show; this keeps the note typed,
/// the lists opened and what the actions answer.
@MainActor @Observable
public final class EventPopover: Identifiable {
    public let id = UUID()
    public let details: EventDetailsData
    /// Words the organizer reads with the answer.
    public var note = ""
    public var showAllGuests = false
    public var showMoreNotes = false
    /// The conversation the invitation came in, once Rust finds it.
    public internal(set) var mail: ThreadKey?
    /// The times Propose New Time offers, once asked for.
    public internal(set) var times: [LaterChoice] = []
    /// A change was sent and the popover is on its way out.
    public internal(set) var sending = false

    @ObservationIgnored weak var calendar: CalendarModel?

    init(details: EventDetailsData, calendar: CalendarModel) {
        self.details = details
        self.calendar = calendar
    }

    public var spot: EventSpotData { details.spot }

    /// The guests that show now: Rust's count until Show All.
    public var guestsShown: [DetailsGuestData] {
        showAllGuests ? details.guests : Array(details.guests.prefix(Int(details.guestsShown)))
    }

    /// The notes that show now: the short form until Show More.
    public var notes: [NoteRunData] {
        showMoreNotes ? details.notes : (details.notesShort ?? details.notes)
    }

    func loadMail() async {
        guard let calendar else { return }
        let key = await calendar.invitationMail(spot)
        guard calendar.popover === self else { return }
        mail = key
    }

    /// Yes, Maybe or No, with the note typed. Rust asks which occurrences
    /// first for a repeating event.
    public func answer(_ kind: InvitationAnswerKind) async {
        guard let calendar, !sending else { return }
        let words = note.trimmingCharacters(in: .whitespacesAndNewlines)
        sending = true
        let outcome = await calendar.answerEvent(spot, kind, note: words.isEmpty ? nil : words)
        sending = false
        // A question that was canceled keeps the popover for another try.
        if outcome != .canceled { calendar.closePopover(self) }
    }

    /// Delete, or Remove from My Calendar: Rust offers Undo.
    public func delete() async {
        guard let calendar else { return }
        calendar.closePopover(self)
        _ = await calendar.delete(spot)
    }

    public func edit() {
        guard let calendar else { return }
        calendar.closePopover(self)
        calendar.edit(spot)
    }

    /// A link was pressed. It closes the popover, unless a note is typed,
    /// which closing would lose.
    public func open(_ url: String) {
        guard let calendar else { return }
        calendar.openURL(url)
        if note.isEmpty { calendar.closePopover(self) }
    }

    public func openMail() {
        guard let calendar, let mail else { return }
        calendar.closePopover(self)
        calendar.openMail(mail)
    }

    /// Reads the times Propose New Time offers.
    public func loadTimes() async {
        guard let calendar else { return }
        times = await calendar.proposeTimes(spot)
    }

    /// Mails the organizer a proposal to move the event to `at`.
    public func propose(at: Int64) async {
        guard let calendar else { return }
        calendar.closePopover(self)
        await calendar.propose(spot, at: at)
    }
}

/// What a "N more" card hides, listed.
@MainActor @Observable
public final class MoreEvents: Identifiable {
    public let id = UUID()
    public let card: MoreCardData
    public let rows: [AgendaRowData]

    init(card: MoreCardData, rows: [AgendaRowData]) {
        self.card = card
        self.rows = rows
    }
}

extension CalendarModel {
    /// Opens the popover of `spot`, with what Rust says of it. A popover
    /// closed or replaced while Rust answered is not opened.
    public func show(_ spot: EventSpotData) async {
        popoverTicket += 1
        let mine = popoverTicket
        guard let details = await details(spot), mine == popoverTicket, !closed else { return }
        await present(details)
    }

    func present(_ details: EventDetailsData) async {
        guard !closed else { return }
        let shown = EventPopover(details: details, calendar: self)
        popover = shown
        more = nil
        await shown.loadMail()
    }

    /// Closes `shown`, if it is the popover that is up.
    public func closePopover(_ shown: EventPopover? = nil) {
        guard shown == nil || popover === shown else { return }
        popoverTicket += 1
        popover = nil
    }

    /// Lists what a "N more" card hides.
    public func showMore(_ card: MoreCardData) async {
        popoverTicket += 1
        let mine = popoverTicket
        let found = await rows(card.spots)
        guard mine == popoverTicket, !closed else { return }
        popover = nil
        more = MoreEvents(card: card, rows: found)
    }

    public func closeMore() { more = nil }

    /// Goes to the event's day and opens its popover, as Show in Calendar
    /// does.
    public func reveal(_ spot: EventSpotData) {
        handle?.openWaiting(spot: spot)
    }

    /// Answers an invitation from the calendar.
    public func answerEvent(_ spot: EventSpotData, _ kind: InvitationAnswerKind, note: String?) async -> EventChangeOutcome {
        guard let handle else { return .closed }
        return (try? await handle.answerEvent(spot: spot, answer: kind, note: note)) ?? .failed
    }

    /// Deletes an event, with Undo; a repeating or shared one asks first.
    public func delete(_ spot: EventSpotData) async -> EventChangeOutcome {
        guard let handle else { return .closed }
        return (try? await handle.delete(spot: spot)) ?? .failed
    }

    public func proposeTimes(_ spot: EventSpotData) async -> [LaterChoice] {
        guard let handle else { return [] }
        return (try? await handle.proposeTimes(spot: spot)) ?? []
    }

    /// Mails the organizer a proposal, and says where it went.
    public func propose(_ spot: EventSpotData, at: Int64) async {
        guard let handle else { return }
        do {
            let line = try await handle.proposeEvent(spot: spot, at: at)
            if !line.isEmpty && !closed { say(line) }
        } catch {
            if !closed { say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription) }
        }
    }
}
