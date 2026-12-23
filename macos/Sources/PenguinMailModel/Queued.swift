import Foundation
import PenguinMailFFI

extension Conversation {
    /// The card above a queued message, once Rust says the conversation on
    /// screen is one. A card for a thread that left is never kept.
    public func readQueuedCard() async -> QueuedCardData? {
        guard let handle = currentHandle else { return nil }
        let shown = key
        let card: QueuedCardData?
        if let cardReader { card = await cardReader() } else { card = (try? await handle.queuedCard()) ?? nil }
        guard key == shown, currentHandle === handle else { return nil }
        return card
    }
}

extension MainModel {
    /// The threads a queued-mail button acts on: the selection, or the
    /// open conversation.
    private var queuedKeys: [ThreadKey] {
        if !selected.isEmpty { return rows.filter { selected.contains($0.key) }.map(\.key) }
        return conversation.key.map { [$0] } ?? []
    }

    /// Send Now: Rust sends the waiting messages and words each outcome.
    public func sendQueued() async {
        let (keys, shown) = (queuedKeys, conversation.key)
        guard !keys.isEmpty, let lines = try? await mail.sendQueued(keys: keys), !isClosed else { return }
        if let line = lines.last { say(line) }
        await queuedChanged(shown)
    }

    /// Edit: the message leaves the outbox and its draft opens in a
    /// composer, so the writer decides again when it goes.
    public func editQueued() async {
        guard let key = queuedKeys.first else { return }
        let shown = conversation.key
        do {
            let draft: DraftData
            if let queuedEdit { draft = try await queuedEdit(key) } else { draft = try await mail.editQueued(key: key) }
            // Rust took the message out of the outbox before it answered and
            // the draft is its only copy, so it opens even when this window
            // has closed meanwhile.
            reopen(draft)
            guard !isClosed else { return }
            await queuedChanged(shown)
        } catch {
            guard !isClosed else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    /// Delete: nothing goes out and nothing is kept.
    public func dropQueued() async {
        let (keys, shown) = (queuedKeys, conversation.key)
        guard !keys.isEmpty else { return }
        do {
            let line = try await mail.dropQueued(keys: keys)
            guard !isClosed else { return }
            say(line)
            await queuedChanged(shown)
        } catch {
            guard !isClosed else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    /// Cancel Send: each message ends up in the server's Drafts; one the
    /// server could not take opens in a composer.
    public func cancelScheduled() async {
        let (keys, shown) = (queuedKeys, conversation.key)
        guard !keys.isEmpty else { return }
        do {
            let done = try await mail.cancelScheduled(keys: keys)
            // A message the server could not take is in `reopen` and nowhere
            // else, so it opens even when this window has closed.
            for draft in done.reopen { reopen(draft) }
            guard !isClosed else { return }
            for line in done.lines { say(line) }
            await queuedChanged(shown)
        } catch {
            guard !isClosed else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    /// The outbox changed: the list and the sidebar read it again. `shown`
    /// is the conversation that was open when the button was pressed.
    private func queuedChanged(_ shown: ThreadKey?) async {
        reload()
        await refreshSidebar()
        conversation.queuedLeft(shown)
    }
}
