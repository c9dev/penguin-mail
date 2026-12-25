import Foundation
import Observation
import PenguinMailFFI

/// What the sender of the open message was asked into, and what Grant
/// Access should say when Gmail wants the settings permission first.
/// Whether a rule change that waited may take the place of the person's
/// own script on an account's server, in Rust's words.
public struct ReplaceAsk: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let account: Int64
    public let heading: String
    public let body: String
}

public struct PermissionAsk: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let account: Int64
    public let heading: String
    public let body: String
    public let browser: BrowserKind
}

extension Conversation {
    /// The slices Categorize Sender offers for the open message's account.
    public func categorizeChoices() async -> [CategoryChipData] {
        guard let handle = currentHandle else { return [] }
        return (try? await handle.categorizeChoices()) ?? []
    }

    /// Moves the open message's sender into `category`.
    func categorize(_ category: CategoryKind) async -> CategorizeAnswer? {
        guard let handle = currentHandle else { return nil }
        return try? await handle.categorizeSender(category: category)
    }
}

extension MainModel {
    /// Reads the category bar again: the tabs, their badges and the one
    /// Rust has chosen. A read that comes after a newer one is dropped.
    public func refreshCategoryBar() async {
        guard !isClosed else { return }
        barTicket += 1
        let mine = barTicket
        let answer: CategoryBarData?
        if let barReader {
            answer = await barReader()
        } else if let list = categoryList {
            answer = (try? await list.categoryBar()) ?? nil
        } else {
            return
        }
        guard !isClosed, mine == barTicket else { return }
        categoryBar = answer
    }

    /// A tab of the bar was chosen. Rust lists the slice and keeps the
    /// choice; the bar shows it at once.
    public func showCategory(_ category: CategoryKind) {
        categoryList?.showCategory(category: category)
        categoryBar?.selected = category
        Task { await refreshCategoryBar() }
    }

    /// Categorize Sender, with Rust's toast, and Grant Access when Gmail
    /// wants the permission.
    public func categorizeSender(_ category: CategoryKind) async {
        guard let answer = await conversation.categorize(category), !isClosed else { return }
        switch answer {
        case .done(let line), .failed(let line):
            say(line)
        case .needsPermission(let line, let account, let heading, let body, let browser):
            say(line)
            permission = PermissionAsk(account: account, heading: heading, body: body, browser: browser)
        }
    }

    /// The question was put off.
    public func dismissPermission() { permission = nil }

    /// Grant Access on the question above.
    public func grantAccess() async {
        guard let ask = permission else { return }
        permission = nil
        signInAgain(ask.account)
    }
}
