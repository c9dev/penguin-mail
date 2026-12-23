import Foundation
import PenguinMailFFI

/// Replies and forwards one window asks Rust for. A press while the same
/// answer is still coming opens nothing more, and a forward that has to
/// wait for its message says so.
@MainActor
final class Replying {
    private struct Asked: Hashable {
        let kind: ReplyKindData
        let key: ThreadKey
    }

    private let mail: PenguinMail
    private var running: Set<Asked> = []
    /// How an answer reaches Rust. A test holds one here.
    var responder: ((ReplyKindData, ThreadKey) async throws -> DraftData)?
    /// How long a forward may take before the wait is worth a line.
    var patience = Duration.milliseconds(400)

    init(mail: PenguinMail) {
        self.mail = mail
    }

    /// The draft that answers the conversation `key` names, or nil when a
    /// press before this one is still waiting for it. `say` hears why a
    /// forward takes its time.
    func respond(
        _ kind: ReplyKindData, to key: ThreadKey, say: @escaping @MainActor (String) -> Void
    ) async throws -> DraftData? {
        let asked = Asked(kind: kind, key: key)
        guard running.insert(asked).inserted else { return nil }
        let waiting = Task { [patience] in
            try? await Task.sleep(for: patience)
            guard !Task.isCancelled, kind == .forward else { return }
            say(tr("Loading the message to forward…"))
        }
        defer {
            waiting.cancel()
            running.remove(asked)
        }
        if let responder { return try await responder(kind, key) }
        // The core answers the newest message unless the key names one.
        return try await mail.respond(kind: kind, to: key, messageId: key.messageId)
    }
}
