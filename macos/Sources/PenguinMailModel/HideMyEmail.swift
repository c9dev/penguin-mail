import Foundation
import Observation
import PenguinMailFFI

/// One Hide My Email sheet: the addresses made so far, the form for a new
/// one, and the page that shows the address just made. Rust words
/// everything and keeps the addresses; this holds the page and the form
/// for the views to draw. An answer that comes after the sheet closed goes
/// nowhere.
@MainActor @Observable
public final class HideMyEmail {
    /// The page the sheet shows.
    public enum Page: Equatable {
        case list
        case form
        /// The address just made and what its mail does.
        case created(address: String, line: String)
        /// Gmail wants the settings permission first.
        case access(account: Int64, heading: String, body: String, browser: BrowserKind)
    }

    public private(set) var list: HideMyEmailList?
    public private(set) var page = Page.list
    /// Reading the list from the core.
    public private(set) var isLoading = false
    /// Making an address.
    public private(set) var isCreating = false
    /// The line a toast says: what a change did or why it failed.
    public var toast: String? { didSet { toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0
    /// The account the form makes an address for.
    public var accountID: Int64 = 0
    public var site = ""
    public var note = ""

    /// Puts `text` on the clipboard. The host sets it.
    public var copy: (String) -> Void = { _ in }
    /// Signs the account in again through the provider's own page, for
    /// Grant Access.
    public var grant: (_ account: Int64, _ browser: BrowserKind) -> Void = { _, _ in }

    private let mail: PenguinMail
    private var closed = false
    /// Counts reads, so a list read for an earlier one is dropped.
    private var reads = 0
    private let preselect: Int64?

    public init(mail: PenguinMail, preselect: Int64? = nil) {
        self.mail = mail
        self.preselect = preselect
    }

    /// The account the form's picker names.
    public var chosen: AccountChoice? {
        list?.accounts.first { $0.id == accountID }
    }

    /// The form takes a website: the chosen account's server makes masked
    /// addresses.
    public var asksForSite: Bool {
        chosen?.masked == true
    }

    /// Reads the addresses. With none to show and nothing masked, the
    /// sheet opens on the form.
    public func load() async {
        reads += 1
        let mine = reads
        isLoading = true
        defer { if mine == reads { isLoading = false } }
        guard let read = try? await mail.hideMyEmail(), !closed, mine == reads else { return }
        let first = list == nil
        list = read
        if !read.accounts.contains(where: { $0.id == accountID }) {
            accountID = read.accounts.first(where: { $0.id == preselect })?.id
                ?? read.accounts.first?.id ?? 0
        }
        if first, read.rows.isEmpty, read.masked.isEmpty, !read.accounts.isEmpty {
            page = .form
        }
    }

    /// The + button: the form for a new address.
    public func showForm() {
        guard let list else { return }
        guard !list.accounts.isEmpty else {
            toast = tr("Add an account first")
            return
        }
        page = .form
    }

    /// Back to the list.
    public func showList() {
        page = .list
    }

    /// Whether Create can go.
    public var canCreate: Bool {
        !isCreating && chosen != nil
    }

    /// Create: a masked address for the site or a plus address with the
    /// note, on the chosen account.
    public func create() async {
        guard !isCreating else { return }
        isCreating = true
        defer { isCreating = false }
        let (account, site, note) = (accountID, self.site, note)
        guard let outcome = try? await mail.createHiddenAddress(account: account, note: note, site: site),
            !closed
        else { return }
        switch outcome {
        case .done(let address, let line):
            self.site = ""
            self.note = ""
            copy(address)
            await load()
            page = .created(address: address, line: line)
        case .needsPermission(let account, let heading, let body, let browser):
            page = .access(account: account, heading: heading, body: body, browser: browser)
        case .failed(let line):
            toast = line
        }
    }

    /// The switch on a plus address's row.
    public func set(_ row: HiddenRow, active: Bool) async {
        guard let outcome = try? await mail.setHiddenActive(address: row.address, active: active),
            !closed
        else { return }
        await changed(outcome)
    }

    /// The switch on a masked address's row.
    public func set(_ row: MaskedRow, active: Bool) async {
        let state: MaskedStateKind = active ? .enabled : .disabled
        guard
            let outcome = try? await mail.setMaskedState(account: row.account, id: row.id, state: state),
            !closed
        else { return }
        await changed(outcome)
    }

    /// Deletes a plus address, once the person confirmed.
    public func delete(_ row: HiddenRow) async {
        guard let outcome = try? await mail.deleteHiddenAddress(address: row.address), !closed
        else { return }
        await changed(outcome)
    }

    /// Deletes a masked address, once the person confirmed.
    public func delete(_ row: MaskedRow) async {
        guard
            let outcome = try? await mail.setMaskedState(account: row.account, id: row.id, state: .deleted),
            !closed
        else { return }
        await changed(outcome)
    }

    private func changed(_ outcome: HiddenOutcome) async {
        switch outcome {
        case .done(_, let line):
            toast = line
        case .needsPermission(let account, let heading, let body, let browser):
            page = .access(account: account, heading: heading, body: body, browser: browser)
        case .failed(let line):
            toast = line
        }
        await load()
    }

    /// Copy on a row.
    public func copyAddress(_ address: String) {
        copy(address)
        toast = tr("Address copied")
    }

    /// Grant Access on the permission page.
    public func grantAccess() {
        guard case .access(let account, _, _, let browser) = page else { return }
        grant(account, browser)
    }

    /// Closes the sheet: no answer is wanted.
    public func close() {
        closed = true
        list = nil
    }
}
