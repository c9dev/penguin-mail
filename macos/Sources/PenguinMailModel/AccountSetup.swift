import Foundation
import Observation
import PenguinMailFFI

/// One Add Account sheet: what it shows and what it asks of the core. Rust
/// decides what each address and each password leads to, in its own words;
/// this holds the page, the fields and the answers for the views to draw.
/// Nothing here outlives the sheet: closing it drops the core's handle, and
/// an answer that comes after that goes nowhere.
@MainActor @Observable
public final class AccountSetup {
    /// Where the sheet opens.
    public enum Opening: Equatable, Sendable {
        /// The list of providers.
        case pick
        /// The address page, for a provider already chosen.
        case tile(TileKind)
        /// One of the by-hand rows: Server Settings, Exchange or a calendar
        /// with no mail.
        case byHand(ByHandKind)
        /// The account whose password the person types again.
        case again(account: Int64)
    }

    /// The page the sheet shows.
    public enum Page: Equatable {
        case pick(PickPage)
        case address
        case password(PasswordPageData)
        case closed(ClosedAdvice)
        case added(account: Int64)
        /// Server Settings: the servers typed by hand.
        case servers
        case exchange
        /// A calendar with no mail behind it.
        case calendar
    }

    /// What the Exchange page holds.
    public struct ExchangeForm: Equatable {
        public var email = ""
        public var server = ""
        public var user = ""
        public var password = ""
        public init() {}
    }

    /// What the calendar page holds.
    public struct CalendarForm: Equatable {
        public var server = ""
        public var user = ""
        public var password = ""
        public init(server: String = "", user: String = "", password: String = "") {
            self.server = server
            self.user = user
            self.password = password
        }
    }

    /// Why a provider's address leads nowhere, and what to do instead.
    public struct ClosedAdvice: Equatable {
        public var title: String
        public var body: String
        public var stamp: StampData
        public var link: LinkData?
    }

    /// "Did you mean …?" and the address it offers.
    public struct Suggestion: Equatable {
        public var better: String
        public var line: String
    }

    public private(set) var page: Page = .address
    /// The provider chosen on the first page, which shapes the next.
    public private(set) var tile: TileKind?
    public var address = ""
    public var password = "" { didSet { passwordChanged() } }
    /// The outgoing server's own password, when it takes one.
    public var smtpPassword = ""
    /// What to call the account.
    public var name = ""
    /// The person said yes to servers Penguin Mail guessed.
    public var confirmed = false { didSet { passwordChanged() } }
    /// A line under the address, in Rust's words.
    public private(set) var said: String?
    public private(set) var suggestion: Suggestion?
    public private(set) var failure: FailureCard?
    /// Whether Sign In can go, as Rust's rules say.
    public private(set) var canSignIn = false
    /// A lookup or a sign-in is out.
    public private(set) var isWorking = false
    /// The lookup page shows only when the answer takes a moment.
    public private(set) var lookingShown = false
    public private(set) var lookupTitle = ""
    /// The last page's words and each folder's progress.
    public private(set) var added: AddedPageData?
    /// Server Settings as typed. Rust moves the ports and the protocol's
    /// rows; the person types the rest.
    public var server = ServerForm(
        protocol: .imap,
        incoming: ServerFields(host: "", port: 993, security: .tls, user: ""),
        outgoing: ServerFields(host: "", port: 465, security: .tls, user: ""),
        smtpSecret: "", removal: .leave, days: 14)
    /// What POP3's three ways to treat mail on the server are called, the
    /// third naming `server.days`, in Rust's words.
    public private(set) var removalTitles: [String] = []
    /// The line over Server Settings when discovery found nothing.
    public private(set) var serverNote: String?
    /// What is wrong with the servers typed, in Rust's words.
    public private(set) var serverProblem: String?
    public var exchange = ExchangeForm()
    public var calendar = CalendarForm()
    /// Why an Exchange or calendar sign-in did not work.
    public private(set) var addProblem: String?
    /// Whether the Exchange or the calendar page has what a sign-in needs.
    public private(set) var canAdd = false

    /// The host closes the sheet when this is called.
    public var finished: () -> Void = {}
    /// Opens the inbox of the account just added.
    public var openInbox: (Int64) -> Void = { _ in }

    /// How long the answer takes before the lookup page shows.
    static let lookupShowsAfter = Duration.milliseconds(400)

    let mail: PenguinMail
    private var handle: SetupHandle?
    private var closed = false
    private var readyAsk = 0
    private var countingTask: Task<Void, Never>?
    /// The pages the person came through, for Back.
    private var trail: [Page] = []
    /// The Exchange server was typed over, so the address no longer
    /// suggests it.
    private var exchangeServerTyped = false

    public init(mail: PenguinMail) {
        self.mail = mail
    }

    /// Opens the core's handle and the first page.
    public func start(_ opening: Opening) async {
        prepare(opening)
        await load(opening)
    }

    /// The part of opening that needs no answer from the core: the handle,
    /// and the address page of a provider already chosen.
    public func prepare(_ opening: Opening) {
        guard handle == nil, !closed else { return }
        let bridge = SetupBridge()
        bridge.model = self
        handle = mail.openSetup(sink: bridge)
        switch opening {
        case .tile(let kind): chooseTile(kind)
        case .byHand(let kind): chooseByHand(kind)
        case .pick, .again: break
        }
    }

    /// The part that asks the core: the list of providers, or the page of
    /// the account that signs in again.
    public func load(_ opening: Opening) async {
        switch opening {
        case .pick:
            if let pick = try? await mail.pickProvider(), !closed {
                page = .pick(pick)
            }
        case .tile, .byHand:
            break
        case .again(let account):
            if let found = try? await handle?.again(account: account), !closed {
                apply(found)
            }
        }
    }

    /// A provider's tile: its address page.
    public func chooseTile(_ kind: TileKind) {
        trail = []
        tile = kind
        said = nil
        suggestion = nil
        page = .address
    }

    // MARK: The address

    /// Looks the address up and shows what Rust says comes next.
    public func look() async {
        guard let handle, !closed, !isWorking else { return }
        let typed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        said = nil
        suggestion = nil
        failure = nil
        isWorking = true
        lookingShown = false
        defer {
            isWorking = false
            lookingShown = false
        }
        lookupTitle = (try? await handle.lookupTitle(typed: typed)) ?? ""
        // A lookup that answers quickly shows no page at all.
        let showing = Task { [weak self] in
            try? await Task.sleep(for: Self.lookupShowsAfter)
            guard !Task.isCancelled else { return }
            self?.lookingShown = true
        }
        defer { showing.cancel() }
        guard let found = try? await handle.look(typed: typed), !closed else { return }
        apply(found)
    }

    /// Takes the corrected address "Did you mean …?" offered.
    public func takeSuggestion() {
        guard let suggestion else { return }
        address = suggestion.better
        self.suggestion = nil
    }

    func apply(_ found: LookedUp) {
        switch found {
        case .suggest(let better, let line):
            suggestion = Suggestion(better: better, line: line)
        case .say(let line):
            said = line.isEmpty ? nil : line
        case .password(let data):
            show(password: data)
        case .manual(_, let line):
            Task { [weak self] in await self?.showServers(note: line) }
        case .closed(let title, let body, let stamp, let link):
            go(.closed(ClosedAdvice(title: title, body: body, stamp: stamp, link: link)))
        case .browser:
            break
        }
    }

    private func show(password data: PasswordPageData) {
        password = ""
        smtpPassword = ""
        confirmed = false
        failure = nil
        go(.password(data))
    }

    /// Shows `next`, remembering the page it leaves for Back.
    private func go(_ next: Page) {
        if page != next, !isTerminal(page) { trail.append(page) }
        page = next
    }

    private func isTerminal(_ page: Page) -> Bool {
        if case .added = page { return true }
        return false
    }

    /// A by-hand row of the provider list.
    public func chooseByHand(_ kind: ByHandKind) {
        trail = []
        switch kind {
        case .servers: chooseTile(.other)
        case .exchange: page = .exchange
        case .calendar: page = .calendar
        }
    }

    /// Back to the list of providers.
    public func backToProviders() {
        Task { [weak self] in
            guard let self, let pick = try? await mail.pickProvider(), !closed else { return }
            tile = nil
            trail = []
            page = .pick(pick)
        }
    }

    /// Back to where the person came from.
    public func back() {
        failure = nil
        serverProblem = nil
        addProblem = nil
        if let last = trail.popLast() {
            page = last
            return
        }
        switch page {
        case .password, .closed, .servers:
            page = .address
        case .address, .exchange, .calendar:
            backToProviders()
        case .pick, .added:
            break
        }
    }

    // MARK: Server Settings

    /// Enter Server Settings on the address page: the servers guessed for
    /// the address typed.
    public func enterServerSettings() async {
        guard let handle, !closed, !isWorking else { return }
        said = nil
        suggestion = nil
        isWorking = true
        defer { isWorking = false }
        let typed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let entered = try? await handle.enterServerSettings(typed: typed), !closed else {
            return
        }
        switch entered {
        case .form(let form):
            server = form
            serverNote = nil
            serverProblem = nil
            await refreshRemovalTitles()
            go(.servers)
        case .say(let line):
            said = line.isEmpty ? nil : line
        }
    }

    /// Server Settings for the servers on the password page, to change.
    public func editServers() async {
        guard let handle, !closed, let form = try? await handle.serverSettings(), !closed else {
            return
        }
        server = form
        serverNote = nil
        serverProblem = nil
        await refreshRemovalTitles()
        go(.servers)
    }

    /// The removal rows' words, for the days now typed.
    public func refreshRemovalTitles() async {
        guard let handle, !closed else { return }
        if let titles = try? await handle.removalTitles(days: server.days), !closed {
            removalTitles = titles
        }
    }

    private func showServers(note: String) async {
        guard let handle, let form = try? await handle.serverSettings(), !closed else { return }
        server = form
        serverNote = note.isEmpty ? nil : note
        serverProblem = nil
        await refreshRemovalTitles()
        go(.servers)
    }

    /// The Protocol row: Rust moves the incoming port and server with it.
    public func choose(protocol kind: ProtocolKind) async {
        guard let handle, !closed else { return }
        if let moved = try? await handle.serverChanged(
            form: server, change: .protocol(now: kind)), !closed
        {
            server = moved
        }
    }

    /// A Security row: Rust moves the port of that server with it.
    public func choose(security kind: SecurityKind, outgoing: Bool) async {
        guard let handle, !closed else { return }
        if let moved = try? await handle.serverChanged(
            form: server, change: .security(outgoing: outgoing, now: kind)), !closed
        {
            server = moved
        }
    }

    /// Use These Settings: the password page for the servers typed, or the
    /// line saying what to fix.
    public func useServers() async {
        guard let handle, !closed, !isWorking else { return }
        serverProblem = nil
        isWorking = true
        defer { isWorking = false }
        let typedSmtp = server.smtpSecret
        server.smtpSecret = ""
        var asked = server
        asked.smtpSecret = typedSmtp
        guard let found = try? await handle.useServers(form: asked), !closed else { return }
        if case .say(let line) = found {
            serverProblem = line.isEmpty ? nil : line
            return
        }
        apply(found)
        // The outgoing server's own password goes with the sign-in.
        if case .password = page { smtpPassword = typedSmtp }
    }

    // MARK: Exchange and calendars

    /// The person typed the server over, so the address stops suggesting
    /// one.
    public func typedExchangeServer(_ text: String) {
        exchange.server = text
        exchangeServerTyped = !text.isEmpty
        Task { [weak self] in await self?.exchangeChanged() }
    }

    /// The Exchange page changed: the server follows the address until
    /// typed over, and Rust says whether Add can go.
    public func exchangeChanged() async {
        guard let handle, !closed else { return }
        if !exchangeServerTyped,
            let suggested = try? await handle.exchangeServerFor(email: exchange.email)
        {
            exchange.server = suggested
        }
        let ready =
            (try? await handle.exchangeReady(
                email: exchange.email, server: exchange.server, password: exchange.password))
            ?? false
        guard !closed else { return }
        canAdd = ready && !isWorking
    }

    /// Signs in to the Exchange server, handing the password over.
    public func addExchange() async {
        guard let handle, canAdd, !isWorking, !closed else { return }
        let form = exchange
        exchange.password = ""
        addProblem = nil
        isWorking = true
        canAdd = false
        defer { isWorking = false }
        guard
            let ended = try? await handle.addExchange(
                email: form.email, server: form.server, user: form.user, password: form.password),
            !closed
        else { return }
        endAdding(ended)
    }

    /// The calendar page changed: Rust says whether Add can go.
    public func calendarChanged() async {
        guard let handle, !closed else { return }
        let ready =
            (try? await handle.calendarReady(
                server: calendar.server, user: calendar.user, password: calendar.password)) ?? false
        guard !closed else { return }
        canAdd = ready && !isWorking
    }

    /// Adds the calendar, handing the password over.
    public func addCalendar() async {
        guard let handle, canAdd, !isWorking, !closed else { return }
        let form = calendar
        calendar.password = ""
        addProblem = nil
        isWorking = true
        canAdd = false
        defer { isWorking = false }
        guard
            let ended = try? await handle.addCalendar(
                server: form.server, user: form.user, password: form.password),
            !closed
        else { return }
        endAdding(ended)
    }

    private func endAdding(_ ended: AddedElsewhere) {
        switch ended {
        case .added(let account, let again):
            if again { finished() } else { showAdded(account) }
        case .problem(let line):
            addProblem = line
        case .nothing:
            break
        }
    }

    // MARK: Signing in

    /// The form as typed, for Rust to judge and to send.
    private var form: SignInForm {
        SignInForm(
            secret: password, smtpSecret: smtpPassword, davSecret: "",
            name: name.trimmingCharacters(in: .whitespacesAndNewlines), token: false,
            confirmed: confirmed)
    }

    private func passwordChanged() {
        Task { [weak self] in await self?.checkReady() }
    }

    /// Asks Rust whether Sign In can go. An older answer that arrives after
    /// a newer question is dropped.
    public func checkReady() async {
        guard let handle, !closed else { return }
        readyAsk += 1
        let mine = readyAsk
        let asked = form
        let ready = (try? await handle.ready(form: asked)) ?? false
        guard mine == readyAsk, !closed else { return }
        canSignIn = ready && !isWorking
    }

    /// Hands the password over, clears it, and shows how the sign-in ended.
    public func signIn() async {
        guard let handle, canSignIn, !isWorking, !closed else { return }
        let handedOver = form
        password = ""
        smtpPassword = ""
        failure = nil
        isWorking = true
        canSignIn = false
        defer { isWorking = false }
        guard let ended = try? await handle.signIn(form: handedOver), !closed else { return }
        switch ended {
        case .added(let account, let again):
            if again {
                finished()
            } else {
                showAdded(account)
            }
        case .failed(let card):
            failure = card
        case .confirm(let card, let next):
            failure = card
            show(password: next)
            failure = card
        case .nothing:
            break
        }
    }

    // MARK: The last page

    private func showAdded(_ account: Int64) {
        page = .added(account: account)
        countingTask?.cancel()
        countingTask = Task { [weak self] in
            while let self, !Task.isCancelled, !closed {
                if let handle = self.handle,
                    let now = try? await handle.addedPage(account: account), !closed
                {
                    added = now
                    if now.done { return }
                }
                try? await Task.sleep(for: .milliseconds(1500))
            }
        }
    }

    /// Open Inbox on the last page.
    public func openAddedInbox() {
        if case .added(let account) = page { openInbox(account) }
        finished()
    }

    /// Add Another Account on the last page.
    public func addAnother() async {
        countingTask?.cancel()
        added = nil
        address = ""
        name = ""
        failure = nil
        said = nil
        tile = nil
        trail = []
        if let pick = try? await mail.pickProvider(), !closed { page = .pick(pick) }
    }

    // MARK: Closing

    /// The sheet is gone: the core's handle drops, no answer is wanted and
    /// no field keeps what was typed.
    public func close() {
        guard !closed else { return }
        closed = true
        countingTask?.cancel()
        countingTask = nil
        handle?.close()
        handle = nil
        address = ""
        password = ""
        smtpPassword = ""
        name = ""
        confirmed = false
        failure = nil
        said = nil
        suggestion = nil
        added = nil
        serverNote = nil
        serverProblem = nil
        addProblem = nil
        server.smtpSecret = ""
        exchange = ExchangeForm()
        calendar = CalendarForm()
        trail = []
        page = .address
    }

    // MARK: What the core asks

    /// A certificate the system refused, and the question whether to
    /// accept it. Declined until the review sheet exists.
    func certificateAsked(_ ask: UInt64, _ review: CertificateReview) {
        handle?.answerCertificate(ask: ask, accept: false)
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class SetupBridge: SetupSink, @unchecked Sendable {
    @MainActor weak var model: AccountSetup?

    func certificate(ask: UInt64, review: CertificateReview) {
        Task { @MainActor [weak self] in self?.model?.certificateAsked(ask, review) }
    }

    func openUrl(url: String) {}
}
