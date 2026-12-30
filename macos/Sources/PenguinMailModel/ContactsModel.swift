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
    /// Counts the lists Rust drew, so a redraw it started shows.
    public private(set) var listDraws = 0
    /// Times a switch to this space. The host sets it.
    @ObservationIgnored public var trace: SwitchTrace?
    /// Whether the banner's first button was pressed: the second asks
    /// Google again.
    public private(set) var bannerOpened = false
    /// The words in the search field.
    public private(set) var searchText = ""

    /// The person's large photo, while View Photo shows it.
    public var viewingPhoto: ContactFaceData?
    /// The rows Command-click or Shift-click picked together, when there are
    /// several: the page column then offers to delete them all.
    public private(set) var marked: Set<String> = []
    /// The form the page column shows, while Rust shows one. It keeps the
    /// typing when Rust draws the same form again.
    public private(set) var form: ContactFormModel?
    /// Rust's question before contacts are turned off for an account, while
    /// it is up.
    public private(set) var turnOffAsk: TurnOffAsk?

    /// The question and the account it is about.
    public struct TurnOffAsk: Equatable, Identifiable {
        public let account: Int64
        public let ask: ContactAskData
        public var id: Int64 { account }
    }

    /// How long a lane's seconds last. A test shortens it.
    @ObservationIgnored var laneClock: (UInt32) -> Duration = { .seconds($0) }
    @ObservationIgnored private var laneTimer: Task<Void, Never>?

    /// Opens an address in the browser. The host sets it.
    @ObservationIgnored public var openURL: (String) -> Void = { _ in }
    /// Phone links are separate from websites supplied by a contact.
    @ObservationIgnored public var canOpenPhone: (URL) -> Bool = { _ in false }
    @ObservationIgnored public var openPhone: (URL, String) -> Void = { _, _ in }
    /// Shows the conversation a Mail line names. The host sets it.
    @ObservationIgnored public var openMail: (ThreadKey) -> Void = { _ in }
    /// Searches mail for the words Rust built from a person's addresses.
    /// The host sets it.
    @ObservationIgnored public var searchMail: (String) -> Void = { _ in }
    /// Starts a message to an address from an account. The host sets it.
    @ObservationIgnored public var write: (Int64, String) -> Void = { _, _ in }
    /// Where the remote images switch goes instead of Rust, for a test.
    @ObservationIgnored public var setImages: (@MainActor (Bool) async -> Void)?

    let mail: PenguinMail
    @ObservationIgnored var handle: ContactsHandle?
    @ObservationIgnored private var bridge: ContactsBridge?
    @ObservationIgnored private(set) var closed = true
    @ObservationIgnored private var opening = false
    /// The last call to Rust still on its way: the next one waits for it,
    /// so presses reach Rust in the order they were made.
    @ObservationIgnored private var chain: Task<Void, Never>?
    @ObservationIgnored private var selectTicket = 0
    @ObservationIgnored private var searchTicket = 0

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

    /// Sends one call to Rust after every earlier one. Each call used to go
    /// out as a task of its own, and two quick presses reached Rust in
    /// either order: the older select could land last.
    @discardableResult
    private func send(_ call: @escaping @MainActor (ContactsHandle) async -> Void) -> Task<Void, Never> {
        let previous = chain
        let next = Task { @MainActor [weak self] in
            await previous?.value
            guard let self, !self.closed, let handle = self.handle else { return }
            await call(handle)
        }
        chain = next
        return next
    }

    /// [`send`], and waits until Rust has answered.
    private func perform(_ call: @escaping @MainActor (ContactsHandle) async -> Void) async {
        await send(call).value
    }

    /// Closes the space: no answer is wanted any more.
    public func close() {
        closed = true
        laneTimer?.cancel()
        laneTimer = nil
        chain?.cancel()
        chain = nil
        marked = []
        turnOffAsk = nil
        letGo(true)
        handle?.close()
        handle = nil
        bridge = nil
        sidebar = nil
        list = nil
        page = nil
        banner = nil
        lane = nil
        question = nil
        form = nil
        viewingPhoto = nil
        searchText = ""
    }

    /// Shows the list `id` names, such as `all` or `group:Family`. The
    /// search field empties with it, as Rust does.
    public func show(list id: String) async {
        searchText = ""
        await perform { _ = try? await $0.showList(id: id) }
    }

    /// The search field changed.
    public func search(_ text: String) {
        searchText = text
        // Only the newest words matter: one queued behind another goes.
        searchTicket += 1
        let mine = searchTicket
        send { [weak self] handle in
            guard self?.searchTicket == mine else { return }
            _ = try? await handle.search(query: text)
        }
    }

    /// Selects a row of the list, or none.
    public func select(_ id: String?) {
        selectTicket += 1
        let mine = selectTicket
        send { [weak self] handle in
            guard self?.selectTicket == mine else { return }
            _ = try? await handle.select(id: id)
        }
    }

    /// Reads the book again.
    public func reload() async {
        await perform { _ = try? await $0.reload() }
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

    public struct PhoneAction: Identifiable {
        public let url: URL
        public let menuItem: String?
        public let label: String
        public let failure: String
        public var id: URL { url }
    }

    /// Ask about the scheme alone. Only the chosen app gets the number.
    public func phoneActions(for line: ContactLineData) -> [PhoneAction] {
        line.phoneActions.compactMap { action in
            guard let url = URL(string: action.uri),
                  let scheme = url.scheme, ["sms", "tg", "whatsapp", "tel"].contains(scheme),
                  let probe = URL(string: "\(scheme):"), canOpenPhone(probe) else { return nil }
            return PhoneAction(url: url, menuItem: action.menuItem, label: action.label, failure: action.failure)
        }
    }

    /// Searches mail for the addresses of a correspondent.
    public func searchMail(for emails: [String]) {
        searchMail(mail.contactsMailQuery(emails: emails))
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
        if let setImages {
            await setImages(on)
        } else if let row = shownRow {
            await perform { _ = try? await $0.setImages(row: row, on: on) }
        }
    }

    /// Asks for the search field, as Command-F does.
    public func requestSearch() {
        searchRequested += 1
    }

    /// The banner's words, which Rust words.
    public var bannerWords: ContactsBannerData { mail.contactsBannerWords() }

    /// The banner's button. The first press opens the page that turns the
    /// API on, and the next asks Google again.
    public func pressBanner() async {
        guard let off = banner else { return }
        if !bannerOpened {
            bannerOpened = true
            openURL(off.enableUrl)
            return
        }
        bannerOpened = false
        banner = nil
        await mail.refreshContacts(ask: true)
    }

    /// Hands a key press to Rust, which says whether it is one of Contacts':
    /// the slash and Command-F focus the search, C writes to the person on
    /// the page, Escape lets go of the rows picked together. True when it
    /// was, and the press is not to go on. A letter gives way while a field
    /// has the focus, and Rust leaves C alone on a form.
    public func letter(_ press: KeyPressData, typing: Bool) -> Bool {
        guard !closed, let key = mail.contactsKey(press: press, typing: typing, marked: UInt32(marked.count)) else {
            return false
        }
        switch key {
        case .focusSearch: requestSearch()
        case .newMessage:
            if case .person(let person) = page { newMessage(person) }
        case .clearSelection: choose([])
        }
        return true
    }

    /// The Contacts items of the menus as Rust has them now: the page on
    /// screen and the rows picked together decide which are on.
    public func commands() -> [ContactsCommandData] {
        // Read, so a menu built from it follows the page and the picks.
        _ = (page, marked)
        return mail.contactsCommands(marked: UInt32(marked.count))
    }

    /// Carries out a menu command.
    public func run(_ kind: ContactsCommandKind) async {
        guard commands().first(where: { $0.kind == kind })?.enabled == true else { return }
        switch kind {
        case .newContact: beginNew()
        case .editCard: edit(nil)
        case .toggleVip: await toggleVIP()
        case .newMessage:
            if case .person(let person) = page { newMessage(person) }
        case .allMail:
            if case .person(let person) = page { allTheirMail(person) }
        case .delete:
            if marked.count > 1 { deleteSelection() } else if let row = list?.selected { delete(row: row) }
        case .find: requestSearch()
        }
    }

    /// The row the page column shows, which Rust keeps.
    private var shownRow: String? { list?.selected }

    /// The list's selection changed to `ids`. One row is Rust's selection;
    /// several are kept here for Delete.
    public func choose(_ ids: Set<String>) {
        if ids.count > 1 {
            marked = ids
            return
        }
        marked = []
        select(ids.first)
    }

    /// Deletes the picked rows, or the one shown: the Delete key, the
    /// context menu and the button all end here. Rust says what went in the
    /// lane.
    public func deleteSelection() {
        let ids = marked.isEmpty ? shownRow.map { [$0] } ?? [] : Array(marked)
        guard !ids.isEmpty else { return }
        marked = []
        send { _ = try? await $0.delete(ids: ids) }
    }

    /// Delete from one row's context menu: the picked rows when the row is
    /// one of them, else that row alone.
    public func delete(row id: String) {
        let ids = marked.contains(id) ? Array(marked) : [id]
        marked = []
        send { _ = try? await $0.delete(ids: ids) }
    }

    /// Takes back what the lane offers.
    public func undo() async {
        await perform { _ = try? await $0.undo() }
    }

    /// Whether Edit > Undo has a contact change to take back.
    public var canUndo: Bool { lane?.undo == true }

    /// What the page says while several rows are picked, in Rust's words.
    public func manyWords() -> ContactManyData {
        mail.contactsManyWords(count: UInt32(marked.count))
    }

    /// Turns contacts on for an account.
    public func turnOn(_ account: Int64) async {
        await perform { _ = try? await $0.turnOn(account: account) }
    }

    /// Asks Rust to word the question before contacts go off for an
    /// account, and puts it up.
    public func askTurnOff(_ account: Int64) async {
        let answer = Answer<ContactAskData>()
        await perform { answer.value = (try? await $0.turnOffQuestion(account: account)) ?? nil }
        guard let ask = answer.value, !closed else { return }
        turnOffAsk = TurnOffAsk(account: account, ask: ask)
    }

    /// The person said yes.
    public func confirmTurnOff() async {
        guard let asked = turnOffAsk else { return }
        turnOffAsk = nil
        await perform { _ = try? await $0.turnOff(account: asked.account) }
    }

    public func cancelTurnOff() { turnOffAsk = nil }

    /// The face of the person on the page, for the form's photo.
    public var facePhoto: ContactFaceData? {
        if case .person(let page) = page { return page.face }
        return nil
    }

    /// An account's short name, as the chips draw it.
    public func accountName(_ account: Int64) -> String {
        sidebar?.accounts.first { $0.account == account }?.chip.full ?? "\(account)"
    }

    // The form

    /// New Contact.
    public func beginNew() {
        send { _ = try? await $0.beginNew() }
    }

    /// Edit on a person's page, or choosing another of their contacts in
    /// the form. A form that holds typing asks first.
    public func edit(_ key: ContactKeyData?) {
        send { _ = try? await $0.edit(key: key) }
    }

    /// Cancel on the form.
    public func cancelForm() {
        send { _ = try? await $0.cancelForm() }
    }

    /// The answer to Rust's "Discard Contact Changes?".
    public func answer(discard: Bool) async {
        question = nil
        await perform { _ = try? await $0.left(discard: discard) }
        letGo(discard)
    }

    /// Who waits to hear whether the person lets go of the form.
    @ObservationIgnored private var leaving: CheckedContinuation<Bool, Never>?

    private func letGo(_ gone: Bool) {
        leaving?.resume(returning: gone)
        leaving = nil
    }

    /// Whether the form holds typing that closing the window or quitting
    /// would lose, a save still on its way included.
    public var holdsTyping: Bool { form.map { $0.dirty || $0.saving } ?? false }

    /// Whether the person lets go of the open form: true at once when it
    /// holds nothing unsaved, else after Rust's question. A save on its way
    /// is waited for first.
    public func mayLeaveForm() async -> Bool {
        while form?.saving == true, !closed { try? await Task.sleep(for: .milliseconds(10)) }
        guard !closed, holdsTyping else { return true }
        // Another quit or close asks already.
        guard leaving == nil else { return false }
        await perform { _ = try? await $0.cancelForm() }
        // Rust's question, or its page without the form, comes on its own.
        while question == nil, form != nil, !closed { try? await Task.sleep(for: .milliseconds(10)) }
        guard question != nil, !closed, leaving == nil else { return form == nil }
        return await withCheckedContinuation { leaving = $0 }
    }

    /// Save. Rust writes what changed and draws the person; if it refuses,
    /// its words stay in the form.
    public func saveForm() async {
        guard let form, let account = form.account else { return }
        form.saveStarted()
        let answer = Answer<SaveOutcome>()
        let (values, photo) = (form.values, form.photoChange)
        await perform { answer.value = try? await $0.save(values: values, target: account, photo: photo) }
        guard !closed else { return }
        if case .said(let words) = answer.value { form.saveEnded(words) } else { form.saveEnded(nil) }
    }

    /// The form's Delete line: deletes the contact it edits.
    public func deleteFormContact() {
        guard let key = form?.data.editing else { return }
        send { _ = try? await $0.deleteContact(key: key) }
    }

    /// Show in Contacts: opens the person who holds `email`. False when
    /// nobody does.
    @discardableResult
    public func showContact(_ email: String) async -> Bool {
        let answer = Answer<Bool>()
        await perform { answer.value = (try? await $0.showContact(email: email)) ?? false }
        return answer.value ?? false
    }

    /// Which of a merge row's two contacts is kept.
    public func keepContact(_ index: UInt32) async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.keepContact(row: row, index: index) }
    }

    /// The merge button: deletes the contact that is not kept.
    public func merge() async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.merge(row: row) }
    }

    /// Whose name a link shows: the first contact's or the second's.
    public func showNameOf(first: Bool) async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.showNameOf(row: row, first: first) }
    }

    /// The link button: one person from two contacts.
    public func link() async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.link(row: row) }
    }

    /// Saves the correspondent of a From mail row to `account`.
    public func saveFromMail(to account: Int64) async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.saveFromMail(row: row, account: account) }
    }

    /// The VIP button of the person on the page.
    public func toggleVIP() async {
        guard let row = shownRow else { return }
        await perform { _ = try? await $0.toggleVip(row: row) }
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
        // A picked row that left the list is no longer picked.
        if !marked.isEmpty { marked.formIntersection(list.rows.map(\.id)) }
        trace?.note("contacts list arrived (\(list.rows.count) rows)")
        self.list = list
        listDraws += 1
    }

    func heard(page: ContactPageData) {
        guard !closed else { return }
        if case .form(let data) = page {
            // The same form drawn again (a reload under it) keeps the typing.
            if form?.data.editing != data.editing || form?.data.new != data.new || form == nil {
                let opened = ContactFormModel(data: data, mail: mail)
                opened.dirtyChanged = { [weak self] dirty in
                    self?.send { _ = try? await $0.formChanged(dirty: dirty) }
                }
                form = opened
            }
        } else {
            form = nil
        }
        self.page = page
    }

    func heard(banner: ApiOffData?) {
        guard !closed else { return }
        self.banner = banner
        if banner == nil { bannerOpened = false }
    }

    func heard(lane: ContactLaneData?) {
        guard !closed else { return }
        self.lane = lane
        startLaneTimer(lane)
    }

    /// The lane goes when its time is up: the host keeps the clock and
    /// Rust decides whether this lane is still the newest.
    private func startLaneTimer(_ lane: ContactLaneData?) {
        laneTimer?.cancel()
        laneTimer = nil
        guard let lane else { return }
        let wait = laneClock(lane.seconds)
        laneTimer = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled, let self, !self.closed else { return }
            await self.perform { _ = try? await $0.laneEnded(token: lane.token) }
        }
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

/// Where a call's answer waits for the model to read it.
@MainActor final class Answer<T> {
    var value: T?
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
