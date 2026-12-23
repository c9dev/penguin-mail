import Foundation
import Observation
import PenguinMailFFI

/// One address field of a message: the chips it holds, the word being
/// typed, and the people Rust suggests for it. Rust makes the chips out of
/// text, ranks the suggestions and says where the focus goes after one is
/// removed; this holds what is on screen and drops an answer that comes
/// after the writer moved on.
@MainActor @Observable
public final class Recipients {
    public let field: RecipientField
    public private(set) var chips: [ChipData] = []
    /// What is typed after the last chip. A comma or a semicolon ends a
    /// recipient; so does Return and leaving the field.
    public var typing = "" {
        didSet { if typing != oldValue { typed() } }
    }
    public private(set) var suggestions: [RecipientSuggestion] = []
    /// The suggestion Return or Tab would pick.
    public var chosen: Int?
    /// The chip the keys act on, set by a click or by the arrows.
    public var selected: Int?

    @ObservationIgnored var changed: () -> Void = {}
    /// The account the message goes out from, whose contacts come first.
    @ObservationIgnored var sending: () -> Int64? = { nil }
    /// How suggestions are asked for. A test holds an answer here.
    @ObservationIgnored var suggester: (@MainActor (String, [String], Int64?) async throws -> [RecipientSuggestion])?
    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var stopped = false
    /// The question out for the word typed. Until it answers, the people on
    /// screen were found for an earlier one.
    @ObservationIgnored private var asking: Task<Void, Never>?

    init(field: RecipientField, mail: PenguinMail, texts: [String]) {
        self.field = field
        self.mail = mail
        chips = texts.flatMap { mail.commitRecipients(text: $0) }
    }

    /// Nothing is in the field: no chip and no word typed.
    public var isEmpty: Bool {
        chips.isEmpty && typing.allSatisfy(\.isWhitespace)
    }

    /// The recipients as the draft keeps them, the word still being typed
    /// among them so that nothing typed is lost to a save.
    public var texts: [String] {
        chips.map(\.text) + mail.commitRecipients(text: typing).map(\.text)
    }

    /// The addresses already in the field, which are not offered again.
    var emails: [String] { chips.map(\.email) }

    // MARK: Chips

    /// Turns the word being typed into chips.
    public func commit() {
        let made = mail.commitRecipients(text: typing)
        guard !made.isEmpty else { return }
        typing = ""
        add(made)
    }

    func add(_ made: [ChipData]) {
        guard !made.isEmpty else { return }
        chips.append(contentsOf: made)
        suggestions = []
        chosen = nil
        changed()
    }

    public func remove(at index: Int) {
        guard chips.indices.contains(index) else { return }
        chips.remove(at: index)
        selected = nil
        changed()
    }

    /// Removes the chip the keys act on, and says which one takes the
    /// selection next as Rust decides: none means the entry.
    public func removeSelected(backspace: Bool) {
        guard let index = selected, chips.indices.contains(index) else { return }
        let count = chips.count
        chips.remove(at: index)
        selected = mail.chipAfterRemoval(index: UInt32(index), count: UInt32(count), backspace: backspace)
            .map { Int($0) }
        changed()
    }

    /// Backspace in an empty entry steps onto the last chip.
    public func selectLast() {
        selected = chips.isEmpty ? nil : chips.count - 1
    }

    // MARK: Suggestions

    private func typed() {
        // A separator ends a recipient, unless it sits inside quotes, as in
        // "Lee, Ann" <ann@example.com>.
        if let at = Self.lastSeparator(in: typing) {
            let head = String(typing[..<at])
            let tail = String(typing[typing.index(after: at)...]).trimmingCharacters(in: .whitespaces)
            add(mail.commitRecipients(text: head))
            typing = tail
            return
        }
        selected = nil
        changed()
        ticket += 1
        let mine = ticket
        let word = typing.trimmingCharacters(in: .whitespacesAndNewlines)
        // The highlight goes at once: no key may take a person found for
        // the word as it was.
        chosen = nil
        guard !word.isEmpty else {
            asking = nil
            suggestions = []
            return
        }
        asking = Task { await ask(word, ticket: mine) }
    }

    /// The last comma or semicolon outside quotes.
    private static func lastSeparator(in text: String) -> String.Index? {
        var quoted = false
        var found: String.Index?
        for index in text.indices {
            switch text[index] {
            case "\"": quoted.toggle()
            case "," where !quoted, ";" where !quoted: found = index
            default: break
            }
        }
        return found
    }

    private func ask(_ word: String, ticket mine: Int) async {
        let found: [RecipientSuggestion]
        do {
            if let suggester {
                found = try await suggester(word, emails, sending())
            } else {
                found = try await mail.suggestRecipients(query: word, entered: emails, from: sending())
            }
        } catch {
            if mine == ticket { asking = nil }
            return
        }
        // The writer typed on, or the window went, while Rust looked.
        guard !stopped, mine == ticket else { return }
        asking = nil
        suggestions = found
        chosen = mail.preselectedRecipient(typed: word, offered: found).map { Int($0) }
    }

    /// The people for the word typed are still being looked up, and the
    /// word is no address of its own, so what a key takes is not known yet.
    public var isLookingUp: Bool {
        guard asking != nil else { return false }
        let made = mail.commitRecipients(text: typing)
        return !(made.count == 1 && made[0].valid)
    }

    /// Return, and Tab: takes the person highlighted, or the words as they
    /// were typed. A key pressed before Rust answered waits for the answer,
    /// so it never takes a person found for an earlier word.
    public func submit() async {
        if isLookingUp, let asking {
            let mine = ticket
            await asking.value
            guard !stopped, mine == ticket else { return }
        }
        if let row = chosen, suggestions.indices.contains(row) {
            pick(row)
        } else {
            commit()
        }
    }

    /// Takes suggestion `index` as a chip.
    public func pick(_ index: Int) {
        guard suggestions.indices.contains(index) else { return }
        let text = suggestions[index].text
        ticket += 1
        asking = nil
        typing = ""
        add(mail.commitRecipients(text: text))
    }

    /// Moves the highlight by `delta` rows.
    public func step(_ delta: Int) {
        guard !suggestions.isEmpty else { return }
        chosen = min(max((chosen ?? -1) + delta, 0), suggestions.count - 1)
    }

    public func closeSuggestions() {
        ticket += 1
        asking = nil
        suggestions = []
        chosen = nil
    }

    func stop() {
        stopped = true
        suggestions = []
    }
}
