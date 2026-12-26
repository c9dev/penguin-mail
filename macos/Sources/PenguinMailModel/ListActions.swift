import Foundation
import PenguinMailFFI

/// The question Unsubscribe puts, as Rust words it.
public struct UnsubscribeQuestion: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public var heading: String
    public var body: String?
    public var lines: [UnsubscribeLineData]
    public var verb: String
    /// True when a yes loads a page, which takes a while and says so.
    public var reads = false
}

/// Leaving a mailing list and blocking a sender. Rust asks the question
/// and words every answer; this holds the question for its sheet and
/// takes the answer back, for the conversation that asked.
extension Conversation {
    /// Asks what leaving the list of the conversation would do.
    public func unsubscribe() async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        guard let step = try? await handle.unsubscribe() else { return }
        guard session?.id == id else { return }
        take(step)
    }

    /// Answers the question above. The list is left whatever became of the
    /// conversation; its words and its page go only to one still on screen.
    public func answerUnsubscribe(_ yes: Bool) async {
        guard let asked = session, !unsubscribeWorking else { return }
        let (id, handle) = (asked.id, asked.handle)
        // A yes keeps the sheet up, with its buttons off, while Rust reads
        // the page or sends the request: the answer can take seconds.
        if yes { unsubscribeWorking = true } else { unsubscribing = nil }
        let step: UnsubscribeStep
        do {
            if let leaver {
                step = try await leaver(handle, yes)
            } else {
                step = try await handle.confirmUnsubscribe(yes: yes)
            }
        } catch {
            guard session?.id == id else { return }
            unsubscribing = nil
            unsubscribeWorking = false
            say(Self.reason(error))
            return
        }
        guard session?.id == id else { return }
        unsubscribing = nil
        unsubscribeWorking = false
        take(step)
    }

    /// Takes the band away for this sender from now on.
    public func hideListNotice() async {
        guard let handle = session?.handle else { return }
        try? await handle.hideListNotice()
    }

    /// Asks whether to block the sender of the conversation.
    public func blockSender() async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        guard let question = try? await handle.blockQuestion() else {
            guard session?.id == id else { return }
            say(tr("Open a message from the sender to block"))
            return
        }
        guard session?.id == id else { return }
        blocking = question
    }

    /// Answers the question above: a yes blocks the sender and moves the
    /// conversation to the Trash, and the host says it with its Undo.
    public func answerBlock(_ yes: Bool) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        blocking = nil
        guard yes else { return }
        let from = mailbox()
        let outcome: BlockOutcome
        do {
            if let blocker {
                outcome = try await blocker(handle, from)
            } else {
                outcome = try await handle.blockSender(from: from)
            }
        } catch {
            guard session?.id == id else { return }
            say(Self.reason(error))
            return
        }
        // The act went; the host shows what it said, with its Undo, and the
        // words that belong to the conversation only if it is still here.
        if let act = outcome.act { acted(act) }
        guard session?.id == id || outcome.act != nil else { return }
        if let ask = outcome.permission { permissionAsked(ask) }
        if let line = outcome.line { say(line) }
    }

    /// The alert closed without an answer.
    public func dropBlock() { blocking = nil }

    private func take(_ step: UnsubscribeStep) {
        switch step {
        case .confirm(let heading, let body, let lines, let verb):
            unsubscribing = UnsubscribeQuestion(heading: heading, body: body, lines: lines, verb: verb)
        case .loadPage(let heading, let body, let url, let verb):
            // The address goes where a list's name would, as plain text.
            unsubscribing = UnsubscribeQuestion(
                heading: heading, body: body,
                lines: [UnsubscribeLineData(name: url, text: "", request: nil)], verb: verb,
                reads: true)
        case .openPage(let url):
            if let page = URL(string: url) { openLink(page) }
        case .said(let line):
            if !line.isEmpty { say(line) }
        case .saidOpening(let line, let url):
            if let page = URL(string: url), let sayOpening { sayOpening(line, page) } else { say(line) }
        }
    }
}
