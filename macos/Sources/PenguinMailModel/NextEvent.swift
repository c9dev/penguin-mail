import Foundation
import Observation
import PenguinMailFFI

/// The card at the foot of the mail sidebar: the event under way or due
/// within three hours today, in Rust's two lines and the event's color.
/// Rust reads each minute and whenever the copy or a calendar's color or
/// visibility changes, and says so; this asks for the card again and keeps
/// the newest answer. A window that closed keeps no late card.
@MainActor @Observable
public final class NextEventModel {
    /// The event on the card, none while nothing is due.
    public private(set) var card: NextEventData?

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var stopped = false
    /// How the card is read. A test holds an answer here.
    @ObservationIgnored var reader: (@MainActor () async -> NextEventData?)?
    /// Shows the calendar on an event. The window sets it.
    @ObservationIgnored var show: (EventSpotData) async -> Void = { _ in }

    init(mail: PenguinMail) {
        self.mail = mail
    }

    func start() {
        stopped = false
    }

    /// Reads the card now.
    public func refresh() async {
        ticket += 1
        let mine = ticket
        let read: NextEventData?
        if let reader {
            read = await reader()
        } else {
            read = (try? await mail.nextEvent()) ?? nil
        }
        // The window closed, or a newer read started, while Rust looked.
        guard !stopped, mine == ticket else { return }
        card = read
    }

    /// A click: the calendar on the event, with its popover open.
    public func open() async {
        guard let card else { return }
        await show(card.spot)
    }

    func stop() {
        stopped = true
        card = nil
    }
}
