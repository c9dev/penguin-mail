import Foundation
import Observation
import PenguinMailFFI

/// The Contacts space the main window shows: the sidebar, the list, the
/// page and the lane Rust draws. Rust reads and words everything; this
/// keeps what it said and hands the person's choices back. Closing it ends
/// the space: an answer that comes after that goes nowhere.
@MainActor @Observable
public final class ContactsModel {
    /// The lists, the groups and the accounts.
    public private(set) var sidebar: ContactsSidebarData?
    /// The list column: its title, its rows and the words in place of rows.
    public private(set) var list: ContactListData?
    /// The page column.
    public private(set) var page: ContactPageData?
    /// The People API is off in the person's project.
    public private(set) var banner: ApiOffData?
    /// The Undo lane's words.
    public private(set) var lane: ContactLaneData?
    /// A move that would lose what the form holds.
    public private(set) var question: ContactsQuestionData?
    /// Counts the times the book changed.
    public private(set) var changes = 0
    /// Counts the times the search field was asked for.
    public private(set) var searchRequested = 0
    /// The words in the search field.
    public private(set) var searchText = ""

    /// The person's large photo, while View Photo shows it.
    public var viewingPhoto: ContactFaceData?

    /// Opens an address in the browser. The host sets it.
    @ObservationIgnored public var openURL: (String) -> Void = { _ in }
    /// Shows the conversation a Mail line names. The host sets it.
    @ObservationIgnored public var openMail: (ThreadKey) -> Void = { _ in }
    /// Searches mail for the words Rust built from a person's addresses.
    /// The host sets it.
    @ObservationIgnored public var searchMail: (String) -> Void = { _ in }
    /// Starts a message to an address from an account. The host sets it.
    @ObservationIgnored public var write: (Int64, String) -> Void = { _, _ in }
    /// Turns the remote images switch of the page's person. G14 gives
    /// Rust the call; a test names what the control asks.
    @ObservationIgnored public var setImages: @MainActor (Bool) async -> Void = { _ in }

    let mail: PenguinMail
    @ObservationIgnored var handle: ContactsHandle?
    @ObservationIgnored private var bridge: ContactsBridge?
    @ObservationIgnored private(set) var closed = true
    @ObservationIgnored private var opening = false

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    /// Opens the space, which then reads and draws. One already open stays.
    public func open() async {
        closed = false
        guard handle == nil, !opening else { return }
        opening = true
        defer { opening = false }
        let bridge = ContactsBridge()
        bridge.model = self
        guard let opened = try? await mail.openContacts(sink: bridge) else { return }
        // A window closed while the space was opening wants none.
        guard !closed else {
            opened.close()
            return
        }
        self.bridge = bridge
        handle = opened
    }

    /// Closes the space: no answer is wanted any more.
    public func close() {
        closed = true
        handle?.close()
        handle = nil
        bridge = nil
        sidebar = nil
        list = nil
        page = nil
        banner = nil
        lane = nil
        question = nil
        viewingPhoto = nil
        searchText = ""
    }

    /// Shows the list `id` names, such as `all` or `group:Family`. The
    /// search field empties with it, as Rust does.
    public func show(list id: String) async {
        searchText = ""
        _ = try? await handle?.showList(id: id)
    }

    /// The search field changed.
    public func search(_ text: String) {
        searchText = text
        guard let handle else { return }
        Task { _ = try? await handle.search(query: text) }
    }

    /// Selects a row of the list, or none.
    public func select(_ id: String?) {
        guard let handle else { return }
        Task { _ = try? await handle.select(id: id) }
    }

    /// Reads the book again.
    public func reload() async {
        _ = try? await handle?.reload()
    }

    /// What pressing a line of the page does: a site opens in the
    /// browser, a conversation shows in Mail, "other conversations" searches
    /// the person's addresses, and an address starts a message from the
    /// account Rust named.
    public func follow(_ link: ContactLinkData, writeFrom account: Int64) {
        switch link {
        case .web(let uri): openURL(uri)
        case .write(let email): write(account, email)
        case .thread(let account, let thread):
            openMail(ThreadKey(account: account, threadId: thread, messageId: nil))
        case .search(let emails): searchMail(mail.contactsMailQuery(emails: emails))
        }
    }

    /// All Their Mail.
    public func allTheirMail(_ person: PersonPageData) {
        searchMail(mail.contactsMailQuery(emails: person.actions.allMail))
    }

    /// New Message to the person, from the account Rust chose.
    public func newMessage(_ person: PersonPageData) {
        write(person.actions.writeFrom, person.actions.writeTo)
    }

    /// Asks Rust to turn remote images on or off for the person.
    public func images(_ on: Bool) async {
        await setImages(on)
    }

    /// Asks for the search field, as Command-F does.
    public func requestSearch() {
        searchRequested += 1
    }

    /// Turns contacts on for an account. Rust writes the setting and reads
    /// the book; the list then draws again.
    public func turnOn(_ account: Int64) async {
        // The writes arrive with the page's own (G15).
    }

    // What Rust says, on the main actor. A closed space hears nothing.

    func heard(sidebar: ContactsSidebarData) {
        guard !closed else { return }
        self.sidebar = sidebar
    }

    func heard(list: ContactListData) {
        guard !closed else { return }
        // The field shows what Rust searched for when it moved the list.
        if list.query != searchText { searchText = list.query }
        self.list = list
    }

    func heard(page: ContactPageData) {
        guard !closed else { return }
        self.page = page
    }

    func heard(banner: ApiOffData?) {
        guard !closed else { return }
        self.banner = banner
    }

    func heard(lane: ContactLaneData?) {
        guard !closed else { return }
        self.lane = lane
    }

    func heard(question: ContactsQuestionData) {
        guard !closed else { return }
        self.question = question
    }

    func heardChange() {
        guard !closed else { return }
        changes += 1
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class ContactsBridge: ContactsSink, @unchecked Sendable {
    @MainActor weak var model: ContactsModel?

    func sidebar(sidebar: ContactsSidebarData) {
        Task { @MainActor [weak self] in self?.model?.heard(sidebar: sidebar) }
    }

    func list(list: ContactListData) {
        Task { @MainActor [weak self] in self?.model?.heard(list: list) }
    }

    func page(page: ContactPageData) {
        Task { @MainActor [weak self] in self?.model?.heard(page: page) }
    }

    func banner(off: ApiOffData?) {
        Task { @MainActor [weak self] in self?.model?.heard(banner: off) }
    }

    func lane(lane: ContactLaneData?) {
        Task { @MainActor [weak self] in self?.model?.heard(lane: lane) }
    }

    func question(question: ContactsQuestionData) {
        Task { @MainActor [weak self] in self?.model?.heard(question: question) }
    }

    func changed() {
        Task { @MainActor [weak self] in self?.model?.heardChange() }
    }
}

/// Rust's marks on a line of text: the letters a search matched, drawn
/// bold on a tint.
public enum ContactMarks {
    /// `text` with `spans` marked. A span counts in characters, as Rust
    /// counts them (Unicode scalars); one that runs past the text is cut.
    public static func attributed(_ text: String, _ spans: [TextSpan]) -> AttributedString {
        guard !spans.isEmpty else { return AttributedString(text) }
        let scalars = Array(text.unicodeScalars)
        var out = AttributedString()
        var at = 0
        func plain(_ range: Range<Int>) -> AttributedString {
            var s = String.UnicodeScalarView()
            s.append(contentsOf: scalars[range])
            return AttributedString(String(s))
        }
        for span in spans.sorted(by: { $0.start < $1.start }) {
            let start = min(Int(span.start), scalars.count)
            let end = min(start + Int(span.len), scalars.count)
            guard start >= at, end > start else { continue }
            out += plain(at..<start)
            var marked = plain(start..<end)
            marked.inlinePresentationIntent = .stronglyEmphasized
            out += marked
            at = end
        }
        out += plain(at..<scalars.count)
        return out
    }

    /// Which runs of `text` are marked, in the order they read, for a test
    /// to look at.
    public static func marked(_ text: String, _ spans: [TextSpan]) -> [String] {
        let attributed = attributed(text, spans)
        return attributed.runs.compactMap { run in
            run.inlinePresentationIntent == .stronglyEmphasized
                ? String(attributed[run.range].characters) : nil
        }
    }
}
