import Foundation
import Observation
import PenguinMailFFI

/// The menus of the sidebar's rows and account headings, and what choosing
/// an item does. Rust words and orders the items and says which are on;
/// this keeps the answers so a menu can open at once, asks again when a
/// row changes, and drops an answer that comes after a newer question or
/// after the window closed.
@MainActor @Observable
public final class SidebarMenus {
    public private(set) var rows: [MailboxKey: [MenuItemData]] = [:]
    public private(set) var headings: [Int64: [MenuItemData]] = [:]
    /// Empty Trash or Empty Junk, asked and not yet answered.
    public private(set) var emptying: Emptying?
    /// The messages an account's POP3 server would not hand over.
    public private(set) var failing: FailingData?

    public struct Emptying: Identifiable {
        public let id = UUID()
        public let key: MailboxKey
        public let question: QuestionData
    }

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var tickets: [String: Int] = [:]
    @ObservationIgnored private var closed = false

    /// Says a line at the bottom of the window.
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// Tells the window what a command came to: its line and Undo.
    @ObservationIgnored public var report: (ActOutcome) -> Void = { _ in }
    /// Making, renaming and deleting labels and folders; the host sets it.
    @ObservationIgnored public var organize: Organize?
    /// Opens the smart mailbox editor for an id; the host sets it.
    @ObservationIgnored public var editSmart: (String) -> Void = { _ in }
    /// The question before a smart mailbox goes, while one is asked.
    public private(set) var deletingSmart: SmartDeletion?

    public struct SmartDeletion: Identifiable {
        public let id: String
        public let question: QuestionData
    }

    /// Opens Manage Folders for an account; the host sets it.
    @ObservationIgnored public var manageFolders: (Int64) -> Void = { _ in }
    /// Reads the sidebar again, after a change it does not hear of itself.
    @ObservationIgnored public var refresh: () -> Void = {}

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    /// Lets go: an answer still on its way changes nothing.
    public func close() {
        closed = true
        for key in tickets.keys { tickets[key, default: 0] += 1 }
    }

    public func reopen() {
        closed = false
    }

    private func next(_ name: String) -> Int {
        tickets[name, default: 0] += 1
        return tickets[name] ?? 0
    }

    /// Asks Rust for the menu of the row `key`.
    public func load(row key: MailboxKey) async {
        let mine = next("row \(key)")
        guard let menu = try? await mail.rowMenu(key: key) else { return }
        guard !closed, tickets["row \(key)"] == mine else { return }
        if rows[key] != menu { rows[key] = menu }
    }

    /// Asks Rust for the menu of an account's heading.
    public func load(heading account: Int64) async {
        let mine = next("heading \(account)")
        guard let menu = try? await mail.headingMenu(account: account) else { return }
        guard !closed, tickets["heading \(account)"] == mine else { return }
        if headings[account] != menu { headings[account] = menu }
    }

    /// Does what choosing `item` on the row `key` means.
    public func choose(_ item: MenuItemData, row key: MailboxKey) async {
        switch item.id {
        case .markAllRead:
            guard let outcome = try? await mail.markAllRead(key: key), !closed else { return }
            report(outcome)
            refresh()
        case .muteInbox, .unmuteInbox:
            if let account = key.account {
                mail.setInboxMuted(account: account, muted: item.id == .muteInbox)
                refresh()
                await load(row: key)
            }
        case .emptyTrash, .emptyJunk:
            guard let question = try? await mail.emptyQuestion(key: key), !closed else { return }
            emptying = Emptying(key: key, question: question)
        case .removeVip:
            if case .vip(let email) = key { mail.removeVip(email: email) }
        case .editSmart:
            if case .smart(let id) = key { editSmart(id) }
        case .deleteSmart:
            guard case .smart(let id) = key, let question = try? await mail.smartDeleteQuestion(id: id), !closed else { return }
            deletingSmart = SmartDeletion(id: id, question: question)
        case .moveUp where key.isSmart, .moveDown where key.isSmart:
            guard case .smart(let id) = key else { return }
            mail.moveSmart(id: id, up: item.id == .moveUp)
            refresh()
        case .rename, .newInside, .deleteLabel, .moveUp, .moveDown:
            guard case .label(let account, let id) = key, let organize else { return }
            let name = sidebarTitle?(key) ?? id
            switch item.id {
            case .rename: await organize.beginRename(account: account, id: id)
            case .newInside: await organize.beginCreate(account: account, inside: id)
            case .deleteLabel: await organize.beginDelete(account: account, id: id, label: name)
            case .moveUp: await organize.step(account: account, id: id, up: true)
            default: await organize.step(account: account, id: id, up: false)
            }
        default:
            break
        }
    }

    /// The person's answer to the question before emptying.
    public func answer(emptying yes: Bool) async {
        guard let asked = emptying else { return }
        emptying = nil
        guard yes else { return }
        let lines = (try? await mail.empty(key: asked.key)) ?? []
        guard !closed else { return }
        if !lines.isEmpty { say(lines.joined(separator: "\n")) }
        refresh()
    }

    /// The sidebar's title for a row, which the host supplies.
    @ObservationIgnored public var sidebarTitle: ((MailboxKey) -> String?)?

    /// Chooses a color for the label `key` names.
    public func choose(color index: UInt32, label key: MailboxKey) async {
        guard case .label(let account, let id) = key, let organize else { return }
        await organize.color(account: account, id: id, index: index)
    }

    /// Opens the list of messages an account's server would not hand over.
    public func showNotDownloading(account: Int64) async {
        guard let found = try? await mail.notDownloading(account: account), !closed else { return }
        failing = found
    }

    /// The person's answer to the question before a smart mailbox goes.
    public func answer(deletingSmart yes: Bool) {
        guard let asked = deletingSmart else { return }
        deletingSmart = nil
        guard yes, !closed else { return }
        mail.deleteSmart(id: asked.id)
        refresh()
    }

    public func dismissFailing() {
        failing = nil
    }

    /// Does what choosing `item` on an account's heading means, for the
    /// ones that need no sheet of the window's own.
    public func choose(_ item: MenuItemData, heading account: Int64, color: UInt32? = nil) async {
        switch item.id {
        case .checkMail:
            mail.checkMail(account: account)
        case .moveUp:
            try? await mail.moveAccount(account: account, step: -1)
        case .moveDown:
            try? await mail.moveAccount(account: account, step: 1)
        case .notDownloading:
            await showNotDownloading(account: account)
        case .newFolder:
            await organize?.beginCreate(account: account)
        case .manageFolders:
            manageFolders(account)
        default:
            break
        }
    }
}

extension MailboxKey {
    /// Whether the key names a smart mailbox.
    var isSmart: Bool {
        if case .smart = self { true } else { false }
    }
}
