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

    /// Opens the list of messages an account's server would not hand over.
    public func showNotDownloading(account: Int64) async {
        guard let found = try? await mail.notDownloading(account: account), !closed else { return }
        failing = found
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
        default:
            break
        }
    }
}
