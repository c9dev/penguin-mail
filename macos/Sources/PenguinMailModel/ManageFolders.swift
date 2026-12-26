import Foundation
import Observation
import PenguinMailFFI

/// Manage Folders: every folder on an IMAP account's server with a box for
/// whether the sidebar shows it. Rust lists the rows, keeps the order of
/// requests per folder and says why the server refused one; this holds the
/// sheet. A sheet closed while Rust answers takes the answer for nothing.
@MainActor @Observable
public final class ManageFolders: Identifiable {
    public let id = UUID()
    public let account: Int64
    public let email: String
    public private(set) var page: FoldersPageData?
    public private(set) var text = ""
    /// Why the last change was turned down.
    public private(set) var failure: String?

    @ObservationIgnored private let handle: ManageFoldersHandle
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var ticket = 0

    /// How a search goes to Rust; tests put their own here to hold an answer.
    @ObservationIgnored var searcher: (@MainActor (String) async -> FoldersPageData?)?

    public init(account: Int64, email: String, handle: ManageFoldersHandle) {
        self.account = account
        self.email = email
        self.handle = handle
    }

    /// Opens the sheet for an IMAP account, or nothing for another kind.
    public static func open(mail: PenguinMail, account: Int64, email: String) async -> ManageFolders? {
        guard let handle = try? await mail.openManageFolders(account: account) else { return nil }
        return ManageFolders(account: account, email: email, handle: handle)
    }

    /// Reads the folders from the server.
    public func load() async {
        guard let answer = try? await handle.load() else { return }
        guard !closed else { return }
        page = answer
    }

    public func search(_ typed: String) async {
        text = typed
        ticket += 1
        let mine = ticket
        let found: FoldersPageData?
        if let searcher { found = await searcher(typed) } else { found = try? await handle.search(text: typed) }
        guard let answer = found else { return }
        guard !closed, ticket == mine else { return }
        page = answer
    }

    /// Opens or closes the folder at `path`.
    public func flip(_ path: String) async {
        guard let answer = try? await handle.flip(path: path) else { return }
        guard !closed else { return }
        page = answer
    }

    /// Subscribes to a folder or stops; the box shows what the server has.
    public func set(_ row: FolderLineData, on: Bool) async {
        failure = nil
        guard let answer = try? await handle.setSubscribed(id: row.id, on: on) else { return }
        guard !closed else { return }
        page = answer.page
        failure = answer.line
    }

    public func stop() {
        closed = true
        ticket += 1
        handle.close()
    }
}
