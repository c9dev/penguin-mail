import Foundation
import Observation
import PenguinMailFFI

/// The picker that files the selected conversations: under a label, or in
/// a folder. Rust words it and decides every row and mark; this keeps the
/// answer, the typed search and the question a pick may raise. An answer
/// that comes after the picker closed, or after a newer search, changes
/// nothing on screen.
@MainActor @Observable
public final class LabelPickerModel: Identifiable {
    public let id = UUID()
    public private(set) var data: LabelPickerData?
    /// The rows the search leaves.
    public private(set) var rows: [LabelPickRow] = []
    public private(set) var text = ""
    /// Rust's question before a label is made in an account that lacks it.
    public private(set) var asking: CreateAsk?

    @ObservationIgnored private let handle: LabelPickerHandle
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var pending: String?

    /// Tells the window what a pick came to: its line and Undo.
    @ObservationIgnored public var report: (ActOutcome) -> Void = { _ in }
    /// Says the pick is done and the picker can go.
    @ObservationIgnored public var finished: () -> Void = {}

    public init(handle: LabelPickerHandle) {
        self.handle = handle
    }

    /// Opens the picker for `keys` picked from `mailbox`: of labels or
    /// folders, or of an Outlook account's tags when `tags`. With `moving` a
    /// label also takes the mail out of `mailbox`.
    public static func open(
        mail: PenguinMail, keys: [ThreadKey], from mailbox: MailboxKey, tags: Bool = false,
        moving: Bool = false
    ) async -> LabelPickerModel? {
        let opened: LabelPickerHandle?
        if tags {
            opened = try? await mail.openTagPicker(keys: keys, from: mailbox)
        } else if moving {
            opened = try? await mail.openMovePicker(keys: keys, from: mailbox)
        } else {
            opened = try? await mail.openLabelPicker(keys: keys, from: mailbox)
        }
        return opened.map { LabelPickerModel(handle: $0) }
    }

    /// Asks Rust for the rows.
    public func load() async {
        guard let answer = try? await handle.rows() else { return }
        guard !closed else { return }
        data = answer
        rows = answer.rows
    }

    /// Narrows the rows to those Rust finds for `typed`.
    public func search(_ typed: String) async {
        text = typed
        ticket += 1
        let mine = ticket
        guard let found = try? await handle.find(text: typed) else { return }
        // A newer search went out, or the picker closed, meanwhile.
        guard !closed, ticket == mine else { return }
        rows = found
    }

    /// Chooses `row`: files the mail there, or puts the label on or takes
    /// it off.
    public func pick(_ row: LabelPickRow) async {
        guard row.enabled else { return }
        pending = row.id
        await pick(id: row.id, create: nil)
    }

    private func pick(id: String, create: Bool?) async {
        guard let answer = try? await handle.pick(row: id, create: create) else { return }
        guard !closed else { return }
        if let ask = answer.ask {
            asking = ask
            return
        }
        asking = nil
        report(answer.outcome)
        finished()
    }

    /// The person's answer to the question: make the label where it is
    /// missing, or file only where it exists. Nil drops the pick.
    public func answer(create: Bool?) async {
        asking = nil
        guard let create, let id = pending else { return }
        await pick(id: id, create: create)
    }

    /// Moves the mail to its account's Inbox.
    public func moveToInbox() async {
        guard let outcome = try? await handle.moveToInbox() else { return }
        guard !closed else { return }
        report(outcome)
        finished()
    }

    /// Makes a label or folder called as typed and files the mail under it.
    public func createAndApply() async {
        let name = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        guard let outcome = try? await handle.createAndApply(name: name) else { return }
        guard !closed else { return }
        report(outcome)
        finished()
    }

    /// Closes the picker: answers still on their way are dropped.
    public func stop() {
        closed = true
        ticket += 1
        handle.close()
    }
}
