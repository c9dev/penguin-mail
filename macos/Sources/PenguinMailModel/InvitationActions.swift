import Foundation
import PenguinMailFFI

/// What the event card's buttons and the booking cards' links do. Rust
/// words every answer; this asks, holds what a sheet needs, and says the
/// line when the conversation that asked is still on screen.
extension Conversation {
    /// A press of an answer: sent to the organizer at once, unless Rust has
    /// a question first, as before a No to every meeting of a series.
    public func pressInvitation(_ kind: InvitationAnswerKind, series: Bool = false, note: String? = nil) async {
        guard let asked = session else { return }
        let line = (try? await asked.handle.declineQuestion(kind: kind, series: series)) ?? nil
        guard session?.id == asked.id else { return }
        if let line {
            declining = DeclineAsk(line: line, kind: kind, note: note)
        } else {
            await answerInvitation(kind, series: series, note: note)
        }
    }

    /// The person's word on the question above. A no sends nothing.
    public func answerDecline(_ yes: Bool) async {
        guard let ask = declining else { return }
        declining = nil
        if yes { await answerInvitation(ask.kind, series: true, note: ask.note) }
    }

    /// Sends the answer to the organizer, for this occurrence or the whole
    /// series, with the note written under the buttons.
    public func answerInvitation(_ kind: InvitationAnswerKind, series: Bool = false, note: String? = nil) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let outcome: InvitationAnswerOutcome
        do {
            if let answerer {
                outcome = try await answerer(handle, kind, series, note)
            } else {
                outcome = try await handle.answerInvitation(kind: kind, series: series, note: note)
            }
        } catch {
            // The failure is for the conversation that asked, as a toast is.
            guard session?.id == id else { return }
            say(Self.reason(error))
            return
        }
        // The answer went whatever became of the window; only the words go
        // with the conversation that asked.
        guard session?.id == id, !outcome.toast.isEmpty else { return }
        say(outcome.toast)
    }

    /// Asks the organizer for another time: one of Rust's four, or the one
    /// the person picked.
    public func proposeInvitation(at time: Date, series: Bool = false) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let millis = Int64((time.timeIntervalSince1970 * 1000).rounded())
        do {
            let line = try await handle.proposeInvitation(at: millis, series: series)
            guard session?.id == id, !line.isEmpty else { return }
            say(line)
        } catch {
            guard session?.id == id else { return }
            say(Self.reason(error))
        }
    }

    /// Adds the file's events to a calendar the card offered. `picked` names
    /// the events by their place on the card; none means every one.
    public func addInvitation(to target: AddTargetData, picked: [UInt32] = []) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        do {
            let line = try await handle.addInvitation(
                account: target.account, calendar: target.calendar, picked: picked)
            guard session?.id == id, !line.isEmpty else { return }
            say(line)
        } catch {
            guard session?.id == id else { return }
            say(Self.reason(error))
        }
    }

    /// Writes the invitation to a file and hands it to Calendar, which
    /// files the event.
    public func openInvitationInCalendar() async {
        guard let asked = session, let path = try? await asked.handle.invitationFile() else { return }
        guard session?.id == asked.id else { return }
        openFile(URL(fileURLWithPath: path))
    }

    /// Show in Calendar on the event card: Rust puts the Calendar on the
    /// event and the host raises the window, from a conversation window too.
    /// An event that left the calendar shows nothing, and the card offers Add
    /// to Calendar again.
    public func showInCalendar() async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let shown: Bool
        if let shower {
            shown = (try? await shower(handle)) ?? false
        } else {
            shown = (try? await handle.showInCalendar()) ?? false
        }
        // Rust answers false for a conversation that left; this checks again,
        // since the person may have moved on while the answer came.
        guard session?.id == id, shown else { return }
        calendarShown()
    }

    /// Grant Access on the event card: asks with Rust's words, then the
    /// host signs the account in again.
    public func grantCalendarAccess() async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let ask: PermissionAskData?
        if let accessor {
            ask = (try? await accessor(handle)) ?? nil
        } else {
            ask = (try? await handle.calendarAccess()) ?? nil
        }
        guard session?.id == id, let ask else { return }
        permissionAsked(ask)
    }

    /// A button of a booking or account card, as the page's link says.
    public func cardAction(_ link: String) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let answer: CardAnswer
        do {
            if let carder {
                answer = try await carder(handle, link)
            } else {
                answer = try await handle.card(link: link)
            }
        } catch {
            guard session?.id == id else { return }
            say(Self.reason(error))
            return
        }
        // Rust answers Nothing for a conversation that left; this checks
        // again, since the person may have moved on while the answer came.
        guard session?.id == id else { return }
        apply(answer)
    }

    /// Adds a booking to the calendar the person chose among several.
    public func addBooking(_ booking: Int64, to target: AddTargetData) async {
        guard let asked = session else { return }
        let id = asked.id
        calendarChoice = nil
        guard let answer = try? await asked.handle.addBooking(
            booking: booking, account: target.account, calendar: target.calendar)
        else { return }
        guard session?.id == id else { return }
        apply(answer)
    }

    /// Takes back a report, as the Undo bar offers.
    public func undoReport() async {
        guard let note = cardUndo, let handle = session?.handle else { return }
        cardUndo = nil
        try? await handle.undoCard(token: note.token)
    }

    public func dismissCardUndo() { cardUndo = nil }

    private func apply(_ answer: CardAnswer) {
        switch answer {
        case .said(let line, let undo):
            say(line)
            if let undo { cardUndo = CardUndo(line: line, token: undo) }
        case .copy(let text, let line):
            copyText(text)
            say(line)
        case .open(let url):
            if let target = URL(string: url), target.scheme != nil {
                openLink(target)
            } else {
                openFile(URL(fileURLWithPath: url))
            }
        case .pass(let legs, let quiet):
            pass = PassSheetData(legs: legs, quiet: Int(quiet))
        case .preview(let id):
            if let item = attachments.first(where: { $0.id == id }) {
                Task { await preview(item) }
            }
        case .chooseCalendar(let booking, let targets):
            calendarChoice = CalendarChoice(booking: booking, targets: targets)
        case .needsPermission, .nothing:
            break
        case .shown:
            calendarShown()
        case .acted(let outcome):
            acted(outcome)
        }
    }

    static func reason(_ error: Error) -> String {
        if case FfiError.Failed(let reason) = error { return reason }
        return error.localizedDescription
    }
}

/// The question before the whole series is declined, and the answer it
/// holds back.
public struct DeclineAsk: Equatable, Sendable {
    public var line: String
    public var kind: InvitationAnswerKind
    public var note: String?
}

/// An Undo for a report, while the bar offers it.
public struct CardUndo: Equatable, Sendable {
    public var line: String
    public var token: UInt64
}

/// The boarding pass the sheet draws.
public struct PassSheetData: Equatable, Sendable, Identifiable {
    public var id: String { legs.map(\.name).joined(separator: "|") }
    public var legs: [PassLegData]
    /// Modules of quiet zone around each code.
    public var quiet: Int
}

/// The calendars a booking can go on, for the person to choose among.
public struct CalendarChoice: Equatable, Sendable, Identifiable {
    public var id: Int64 { booking }
    public var booking: Int64
    public var targets: [AddTargetData]
}
