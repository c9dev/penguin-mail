import Foundation
import Observation
import PenguinMailFFI

/// What the translation and receipt cards do, and the find bar. Rust words
/// every state of the cards and the count; this carries the presses.
extension Conversation {
    /// The card's button: translates the message, or turns the translation
    /// over once there is one.
    public func translate() { session?.handle.translate() }

    /// Stops offering to translate messages in `language`, by its code, and
    /// keeps the line for its Undo.
    public func neverTranslate(_ language: String) async {
        guard let asked = session else { return }
        let id = asked.id
        let said: NeverTranslated?
        if let neverTranslator {
            said = try? await neverTranslator(asked.handle, language)
        } else {
            said = try? await asked.handle.neverTranslate(language: language)
        }
        guard let said else { return }
        // The line is for the conversation that asked; the choice is made.
        guard session?.id == id else { return }
        neverNote = said
        say(said.line)
    }

    /// Takes Never Translate back.
    public func undoNeverTranslate() async {
        guard let note = neverNote, let handle = session?.handle else { return }
        neverNote = nil
        try? await handle.undoNeverTranslate(language: note.language)
    }

    /// Lets the Undo go without being used.
    public func dismissNeverNote() { neverNote = nil }

    /// Answers the read receipt the page asks about: sends it, or declines.
    public func answerReceipt(_ messageId: String, send: Bool) {
        session?.handle.answerReceipt(messageId: messageId, send: send)
    }
}

/// How the page finds and counts words. The web view provides it.
public struct FindEngine {
    /// Highlights the next (or previous) match of `query`; false for none.
    public var find: @MainActor (_ query: String, _ forward: Bool, _ caseSensitive: Bool) async -> Bool
    /// How many matches the page holds.
    public var count: @MainActor (_ query: String, _ caseSensitive: Bool) async -> Int
    /// Takes the highlight off.
    public var clear: @MainActor () -> Void

    public init(
        find: @escaping @MainActor (String, Bool, Bool) async -> Bool,
        count: @escaping @MainActor (String, Bool) async -> Int,
        clear: @escaping @MainActor () -> Void
    ) {
        self.find = find
        self.count = count
        self.clear = clear
    }
}

/// The find bar over a conversation: the query, the place among the
/// matches, and the words Rust gives them.
@MainActor @Observable
public final class FindModel {
    public private(set) var isOpen = false
    public var query = ""
    /// "3 of 12 matches", "No matches", or nothing for no query.
    public private(set) var label = ""
    @ObservationIgnored var position = 0
    @ObservationIgnored var total = 0
    @ObservationIgnored var engine: FindEngine?
    @ObservationIgnored private var caseSensitive = false
    @ObservationIgnored private var turn = 0
    private let mail: PenguinMail

    init(mail: PenguinMail) { self.mail = mail }

    /// The web view hands over what finds, or nothing when it goes.
    public func use(_ engine: FindEngine?) { self.engine = engine }

    public func open() { isOpen = true }

    public func close() {
        isOpen = false
        query = ""
        label = ""
        position = 0
        total = 0
        turn += 1
        engine?.clear()
    }

    /// Looks for `query` from the top.
    public func search() async {
        turn += 1
        let mine = turn
        let asked = query
        position = 0
        total = 0
        guard !asked.isEmpty, let engine else {
            label = ""
            engine?.clear()
            return
        }
        caseSensitive = mail.findWords(query: asked, position: 0, total: 0, missed: true).caseSensitive
        let found = await engine.find(asked, true, caseSensitive)
        guard mine == turn else { return }
        if found {
            let counted = await engine.count(asked, caseSensitive)
            guard mine == turn else { return }
            total = max(counted, 1)
            position = 1
        }
        label = mail.findWords(query: asked, position: UInt32(position), total: UInt32(total), missed: !found).label
    }

    /// Goes to the next match, or the previous one, wrapping at the ends.
    public func step(forward: Bool) async {
        guard total > 0, let engine, !query.isEmpty else { return }
        turn += 1
        let mine = turn
        let asked = query
        let moved = mail.findStep(position: UInt32(position), total: UInt32(total), forward: forward)
        _ = await engine.find(asked, forward, caseSensitive)
        guard mine == turn else { return }
        position = Int(moved)
        label = mail.findWords(query: asked, position: moved, total: UInt32(total), missed: false).label
    }
}
