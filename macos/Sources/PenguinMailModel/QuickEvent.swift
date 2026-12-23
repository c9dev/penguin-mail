import Foundation
import Observation
import PenguinMailFFI

/// The small popover a drag across empty time, a click on it or N opens:
/// the time, a title with the cursor in it, the type where the calendar
/// takes more than events, the calendar it goes on, and Return to save.
/// Rust decides the slot, the calendars and the draft; this keeps what the
/// person typed and picked.
@MainActor @Observable
public final class QuickEventModel: Identifiable {
    public let id = UUID()
    public let data: QuickEventData
    public var title = ""
    public private(set) var picked: Int
    public private(set) var kind: EventTypeKind = .event
    public private(set) var when: String
    /// Return was pressed and the save is on its way.
    public private(set) var saving = false

    @ObservationIgnored weak var calendar: CalendarModel?
    @ObservationIgnored private var ticket = 0

    init(data: QuickEventData, calendar: CalendarModel) {
        self.data = data
        self.calendar = calendar
        picked = Int(data.picked)
        when = data.when
    }

    public var calendars: [QuickCalendarData] { data.calendars }

    /// The types the picked calendar's switch offers, none where it takes
    /// events alone and the switch stays hidden.
    public var types: [EventTypeData] {
        calendars.indices.contains(picked) ? calendars[picked].types : []
    }

    /// Whether Save has a title to write.
    public var canSave: Bool { !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// Picks the calendar at `index`, keeping the type where it still takes it.
    public func pick(calendar index: Int) async {
        guard calendars.indices.contains(index) else { return }
        picked = index
        let kept = quickKeptType(kind: kind, types: types.map(\.kind))
        await pick(kind: kept, force: true)
    }

    /// Makes the entry of type `kind`: its time line and ghost, and its name
    /// in the title unless the person typed one.
    public func pick(kind new: EventTypeKind, force: Bool = false) async {
        guard force || new != kind else { return }
        let old = kind
        kind = new
        if let retitled = quickRetitle(text: title, from: old, to: new) { title = retitled }
        ticket += 1
        let mine = ticket
        guard let calendar, let said = await calendar.quickWhen(data.token, new) else { return }
        guard mine == ticket else { return }
        when = said.words
        calendar.setGhost(said.ghost, for: self)
    }

    /// Return or Save: writes the titled event and closes the popover.
    @discardableResult
    public func save() async -> EventChangeOutcome? {
        guard let calendar, canSave, !saving else { return nil }
        saving = true
        return await calendar.saveQuick(self)
    }

    /// More Details: the full editor, with the title and picks so far.
    public func moreDetails() async {
        await calendar?.moreDetails(self)
    }

    /// Escape or a click away: nothing is written.
    public func close() {
        calendar?.closeQuick(self)
    }
}

extension CalendarModel {
    /// Opens quick create on Rust's slot, or the span a drag ended on. A
    /// popover that was open goes first.
    public func openQuick(
        focused: EventSpotData? = nil, cursor: Int64? = nil, day: String? = nil,
        span: EventSpanData? = nil
    ) async {
        let mine = generation
        let found: QuickEventData?
        if let quickOpener {
            found = await quickOpener(focused, cursor, day, span)
        } else {
            guard let handle else { return }
            found = (try? await handle.quickOpen(focused: focused, cursor: cursor, day: day, span: span)) ?? nil
        }
        guard mine == generation, !closed, let found else { return }
        if let old = quick { handle?.quickClose(token: old.data.token) }
        popover = nil
        more = nil
        quick = QuickEventModel(data: found, calendar: self)
        quickDay = day
        ghost = found.ghost
    }

    func quickWhen(_ token: UInt64, _ kind: EventTypeKind) async -> QuickWhenData? {
        guard let handle, let said = try? await handle.quickWhen(token: token, kind: kind), !closed else { return nil }
        return said
    }

    /// Marks `span` on the grid while `shown` is the popover that is up.
    func setGhost(_ span: EventSpanData?, for shown: QuickEventModel) {
        guard quick === shown else { return }
        ghost = span
    }

    func saveQuick(_ shown: QuickEventModel) async -> EventChangeOutcome {
        let mine = generation
        let token = shown.data.token
        let (title, index, kind) = (
            shown.title.trimmingCharacters(in: .whitespacesAndNewlines), UInt32(shown.picked), shown.kind
        )
        // The popover goes at once, as GTK's does; Rust keeps the draft.
        if quick === shown {
            quick = nil
            quickDay = nil
            ghost = nil
        }
        let outcome: EventChangeOutcome
        if let quickSaver {
            outcome = await quickSaver(token, title, index, kind)
        } else {
            guard let handle else { return .closed }
            outcome = (try? await handle.quickSave(token: token, title: title, calendar: index, kind: kind)) ?? .failed
        }
        guard mine == generation, !closed else { return .closed }
        return outcome
    }

    /// Closes the popover without writing, and takes the ghost off.
    public func closeQuick(_ shown: QuickEventModel? = nil) {
        guard let open = quick, shown == nil || open === shown else { return }
        handle?.quickClose(token: open.data.token)
        quick = nil
        quickDay = nil
        ghost = nil
    }

    // MARK: Moving events

    /// A drop moved or resized the event `spot` names to `span`. The card
    /// stays where it landed while Rust asks and writes; anything but Done
    /// puts it back.
    @discardableResult
    public func move(_ spot: EventSpotData, to span: EventSpanData) async -> EventChangeOutcome {
        let mine = generation
        let pagesBefore = pagesHeard
        landed[spot] = span
        let outcome: EventChangeOutcome
        if let mover {
            outcome = await mover(spot, span)
        } else {
            guard let handle else {
                landed[spot] = nil
                return .closed
            }
            outcome = (try? await handle.moved(spot: spot, to: span)) ?? .failed
        }
        // A page closed since belongs to nobody; one opened since has its own cards.
        guard mine == generation, !closed else { return .closed }
        if outcome != .done {
            landed[spot] = nil
        } else if pagesHeard > pagesBefore {
            // The page that shows the write was drawn while Rust answered.
            landed[spot] = nil
        } else {
            // The page that shows it is on its way; it lets the card go. A
            // change that keeps the start leaves the spot on the page, so
            // the spot alone cannot say the write landed.
            settled.insert(spot)
        }
        return outcome
    }

    /// One press of a nudging key on the block with the focus. The card
    /// moves where Rust says at once; the presses of a quiet second go out as
    /// one move.
    public func nudge(_ spot: EventSpotData, _ key: GridKeyKind) async {
        let mine = generation
        guard let handle, let to = (try? await handle.nudge(spot: spot, key: key)) ?? nil else { return }
        guard mine == generation, !closed else { return }
        landed[spot] = to
    }

    /// Whether a drag may take hold of the card. One still on its way from a
    /// drop or a nudge waits: its event is at the old time until Rust has
    /// written the new one, and a drag would start from there.
    public func draggable(_ block: EventBlockData) -> Bool {
        block.movable && landed[block.spot] == nil
    }

    /// Gives the block the keyboard focus, for the keys that nudge it.
    public func focus(_ spot: EventSpotData?) { focused = spot }

    /// A press on a block ended: Rust says whether it moved too little to be
    /// more than a click, which opens the popover. True when it was one.
    public func release(_ spot: EventSpotData, dx: Double, dy: Double) -> Bool {
        guard dragIsClick(dx: dx, dy: dy) else { return false }
        focused = spot
        Task { await show(spot) }
        return true
    }
}
