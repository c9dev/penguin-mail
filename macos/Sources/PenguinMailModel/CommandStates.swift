import Foundation
import Observation
import PenguinMailFFI

/// What each command of the window says and whether it is on, for the
/// rows selected. Rust words them and decides them: the same table the GTK
/// window reads. The answer is asked for again when the selection, the
/// mailbox or the rows change, and an answer that comes after another
/// question went out, or after the window closed, is dropped.
@MainActor @Observable
public final class CommandStates {
    public typealias Ask = @MainActor ([ThreadKey], MailboxKey) async -> [CommandState]?

    @ObservationIgnored private let ask: Ask
    public private(set) var states: [CommandId: CommandState] = [:]
    @ObservationIgnored private var ticket = 0

    public init(ask: @escaping Ask) {
        self.ask = ask
    }

    public convenience init(mail: PenguinMail) {
        self.init { keys, mailbox in try? await mail.commands(keys: keys, from: mailbox) }
    }

    /// Asks again for `keys` selected in `mailbox`.
    public func refresh(keys: [ThreadKey], from mailbox: MailboxKey?) {
        ticket += 1
        let mine = ticket
        guard let mailbox else {
            states = [:]
            return
        }
        Task { [weak self] in
            guard let self else { return }
            let answer = await self.ask(keys, mailbox)
            // Another question went out, or the window closed, meanwhile.
            guard self.ticket == mine, let answer else { return }
            self.states = Dictionary(answer.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
        }
    }

    /// Forgets what was said and drops any answer still on its way.
    public func close() {
        ticket += 1
        states = [:]
    }

    /// Rust's words for `id`, or `fallback` before the first answer.
    public func title(_ id: CommandId, or fallback: String) -> String {
        states[id]?.title ?? fallback
    }

    public func isOn(_ id: CommandId) -> Bool {
        states[id]?.on ?? false
    }
}
