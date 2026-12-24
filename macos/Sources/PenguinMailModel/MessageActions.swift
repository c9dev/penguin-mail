import Foundation
import Observation
import PenguinMailFFI

/// The programs the person hands a message to: the Message Actions group of
/// Settings > Reading, and its editor. Rust keeps the list, reads what was
/// typed and runs the test.
@MainActor @Observable
public final class MessageActionsModel {
    public private(set) var data: MessageActionsData?
    /// The editor's sheet, while one is open.
    public var editing: ActionDraft?
    /// The conversation open in the main window, whose newest message a
    /// test hands over. The host sets it.
    @ObservationIgnored public var shown: () -> ThreadKey? = { nil }

    @ObservationIgnored private let handle: SettingsHandle
    @ObservationIgnored private var closed = false

    init(handle: SettingsHandle) {
        self.handle = handle
    }

    func load() async {
        guard let next = try? await handle.messageActions(), !closed else { return }
        data = next
    }

    public func set(_ name: String, on: Bool) async {
        try? await handle.setMessageAction(name: name, on: on)
        await load()
    }

    public func remove(_ name: String) async {
        try? await handle.removeMessageAction(name: name)
        await load()
    }

    /// Opens the editor on `row`, or on a new action with none, which is
    /// in the menus and off for new mail until the person turns that on.
    public func edit(_ row: MessageActionRow?) {
        editing = ActionDraft(
            was: row?.name, name: row?.name ?? "", command: row?.command ?? "",
            inMenus: row?.inMenus ?? true, onNewMail: row?.onNewMail ?? false,
            choices: row?.choices ?? data?.newChoices ?? [], chosen: Int(row?.chosen ?? 0))
    }

    /// Saves the editor's action: the sheet closes, or says in Rust's words
    /// what it needs.
    public func save() async {
        guard let draft = editing else { return }
        draft.problem = nil
        do {
            let problem = try await handle.saveMessageAction(input: draft.input)
            guard !closed else { return }
            if let problem {
                draft.problem = problem
                return
            }
            editing = nil
            await load()
        } catch {
            draft.problem = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// Runs the editor's action, saved or not, on the newest message of the
    /// conversation shown. Nothing the program asks for is done.
    public func test() async {
        guard let draft = editing, !draft.testing else { return }
        draft.problem = nil
        draft.answer = nil
        draft.testing = true
        defer { draft.testing = false }
        let said: ActionTest
        do {
            said = try await handle.testMessageAction(input: draft.input, on: shown())
        } catch {
            draft.answer = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
            return
        }
        switch said {
        case .problem(let line): draft.problem = line
        case .said(let line): draft.answer = line
        case .stopped: break
        }
    }

    func close() {
        closed = true
        editing = nil
    }
}

/// An action as the editor holds it.
@MainActor @Observable
public final class ActionDraft: Identifiable {
    /// The name the action has in the list; none for a new one.
    public let was: String?
    public var name: String
    public var command: String
    /// The Message Menus switch.
    public var inMenus: Bool
    /// The New Mail switch.
    public var onNewMail: Bool
    /// The Accounts row's choices, from Rust, and the one picked.
    public let choices: [AccountChoiceData]
    public var chosen: Int
    /// What a save or a test needs first.
    public internal(set) var problem: String?
    public internal(set) var testing = false
    /// What the last test came to.
    public internal(set) var answer: String?

    private let started: [String]

    public var isNew: Bool { was == nil }
    /// Whether closing the editor would lose something.
    public var changed: Bool { shape != started }

    private var shape: [String] { [name, command, "\(inMenus)", "\(onNewMail)", "\(chosen)"] }

    var input: MessageActionInput {
        MessageActionInput(
            was: was, name: name, command: command, inMenus: inMenus, onNewMail: onNewMail,
            accounts: choices.indices.contains(chosen) ? choices[chosen].accounts : [])
    }

    init(
        was: String?, name: String, command: String, inMenus: Bool = true, onNewMail: Bool = false,
        choices: [AccountChoiceData] = [], chosen: Int = 0
    ) {
        self.was = was
        self.name = name
        self.command = command
        self.inMenus = inMenus
        self.onNewMail = onNewMail
        self.choices = choices
        self.chosen = chosen
        started = [name, command, "\(inMenus)", "\(onNewMail)", "\(chosen)"]
    }
}

extension MainModel {
    /// Reads the message actions the menus list.
    func readMessageActions() async {
        if let names = try? await mail.listedMessageActions() { menu.messageActions = names }
    }

    /// Hands the conversation or message `key` names, or everything
    /// selected, to the program of the action `name`, and does what each
    /// answer says. A conversation hands over its newest message.
    public func runMessageAction(_ name: String, on key: ThreadKey? = nil) async {
        let keys = targets(for: key)
        guard !keys.isEmpty, let from = mailbox else { return }
        do {
            guard let run = try await mail.runMessageAction(name: name, keys: keys, from: from), !isClosed
            else { return }
            // The line drops an older action's Undo, which has no place
            // beside it.
            say(run.line())
            while let answer = try await run.next() {
                guard !isClosed else {
                    if let draft = answer.draft { try? await mail.closeComposer(draft: draft) }
                    return
                }
                if let draft = answer.draft { compose(draft) }
                if let line = answer.outcome.toast { say(line) } else { dismissToast() }
                undoToken = answer.outcome.undo
                refreshCommands()
                // The reader may have moved on while the program ran, and
                // then there is nothing to step past.
                if answer.outcome.moveOn, selection == answer.key { step(to: answer.outcome.next) }
            }
        } catch {
            guard !isClosed else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }
}

extension MessageModel {
    /// Hands the window's conversation to the program of the action
    /// `name`. An answer that takes the mail out of the mailbox closes the
    /// window, as a button's does.
    public func runMessageAction(_ name: String) async {
        do {
            guard let run = try await mail.runMessageAction(name: name, keys: [key], from: mailbox)
            else { return }
            say(run.line())
            while let answer = try await run.next() {
                if let draft = answer.draft { compose(draft) }
                if answer.outcome.toast == nil { dismissToast() }
                settle(answer.outcome)
            }
        } catch {
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }
}
