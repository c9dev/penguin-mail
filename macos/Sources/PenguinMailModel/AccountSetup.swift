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
        /// A sign-in through the provider's own page, for the address
        /// given when there is one. `again` names the account that signs
        /// in again this way, which is then no new account.
        case browser(BrowserKind, address: String?, again: Int64? = nil)
        /// The own Google project setup, for the address given, and the
        /// account that signs in again through it.
        case ownProject(address: String?, again: Int64? = nil)
        /// Connects the calendar of an account already signed in.
        case consent(account: Int64)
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
        /// The ways to sign in to Gmail.
        case routes(RoutesPage)
        /// Waiting for the person to finish in the browser.
        case browser(BrowserPageData)
        case appPassword
        /// One page of the own Google project setup.
        case own(OwnStepPage)
        /// Offers an account its calendar and contacts.
        case consent(CalendarChoicePage)
    }

    /// Why a browser sign-in through the person's own project failed, and
    /// the way back into the setup.
    public struct ProjectProblem: Equatable {
        public var words: String
        public var links: [LinkData]
        public var back: OwnBackData?
    }

    /// Why an app password did not work, and what to press.
    public struct AppPasswordProblem: Equatable {
        public var words: String
        public var actions: [AppPasswordButton]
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
    /// The calendar's app password a JMAP token sign-in may ask for.
    public var davPassword = ""
    /// The line under Sign In With Browser, when the JMAP server on the
    /// password page takes a sign-in on its own page.
    public private(set) var browserOffer: String?
    /// Whether the token field shows while Sign In With Browser leads the
    /// page. The browser is the easier way in, so the field folds away
    /// behind "Use an API Token Instead" until the person opens it.
    public private(set) var tokenOpen = true
    /// Whether Sign In With Browser can go, as Rust's rules say.
    public private(set) var canSignInWithBrowser = false
    /// A JMAP browser sign-in is out.
    public private(set) var jmapBrowserRunning = false
    /// Cancel was pressed while the JMAP browser sign-in runs: it ends once
    /// the account the browser may have given is kept.
    public private(set) var canceling = false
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
    /// Back's word to Rust about the page it returned to.
    private var holding: Task<Void, Never>?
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
    /// A certificate the sign-in waits on the person's answer for.
    public private(set) var certificate: CertificateQuestion?
    /// The line over Server Settings when discovery found nothing.
    public private(set) var serverNote: String?
    /// Opens a page in the browser. The host sets it; the core asks for it
    /// when a sign-in sends the person to the provider.
    public var openURL: (URL) -> Void = { _ in }
    /// The page the browser was last sent to, for Open Page Again.
    public private(set) var pageURL: String?
    /// Seconds the browser wait has left, while it runs.
    public private(set) var secondsLeft: Int?
    /// What Google's page left unticked for the account just added.
    public private(set) var withheld: [GrantFeature] = []
    /// The own project's failure on the waiting page.
    public private(set) var projectProblem: ProjectProblem?
    public var appPasswordAddress = "" { didSet { appPasswordChanged() } }
    public var appPassword = "" { didSet { appPasswordChanged() } }
    public private(set) var appPasswordNote: String?
    public private(set) var canSignInWithAppPassword = false
    public private(set) var appPasswordFailure: AppPasswordProblem?
    /// Client ID and secret pasted in the own project's file page.
    public var ownId = ""
    public var ownSecret = ""
    /// What is wrong with the key file or the pasted pair.
    public private(set) var ownProblem: String?
    /// A key is held for the sign-in.
    public private(set) var ownReady = false
    public private(set) var ownFileName: String?
    /// The setup was left at a step and comes back to it, so it offers
    /// Start Over.
    public private(set) var ownResumed = false
    /// What is wrong with the servers typed, in Rust's words.
    public private(set) var serverProblem: String?
    public var exchange = ExchangeForm()
    public var calendar = CalendarForm()
    /// Why an Exchange or calendar sign-in did not work.
    public private(set) var addProblem: String?
    /// The sheet signs an account in again: its address, server and user
    /// name are not to be changed.
    public private(set) var signingAgain = false
    /// Whether the Exchange or the calendar page has what a sign-in needs.
    public private(set) var canAdd = false

    /// The host closes the sheet when this is called.
    public var finished: () -> Void = {}
    /// Says an account signed in again, in a line for the window's toast.
    public var signedInAgain: (String) -> Void = { _ in }
    /// Opens the inbox of the account just added.
    public var openInbox: (Int64) -> Void = { _ in }

    /// Asks whether the JMAP server on show takes the browser sign-in.
    /// Tests stand in for the demo, which asks no server.
    var browserOfferAsk: (SetupHandle) async -> String? = { try? await $0.jmapBrowserOffer() }
    /// The JMAP browser run. Tests hold it to see the page while it waits.
    var jmapBrowserRun: (SetupHandle, SignInForm) async -> BrowserResult? = {
        try? await $0.signInJmapBrowser(form: $1)
    }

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
    private var countdown: Task<Void, Never>?
    /// The key came from the pasted pair, so editing the pair can take it
    /// back.
    private var ownFromPaste = false
    /// The address the own project signs in for.
    private var ownAddress: String?
    /// The provider the last browser sign-in used, for Grant Access.
    private var lastBrowser = BrowserKind.google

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
        case .tile(let kind) where kind != .google && kind != .microsoft: chooseTile(kind)
        case .tile: break
        case .byHand(let kind): chooseByHand(kind)
        case .pick, .again, .browser, .ownProject, .consent: break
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
        case .tile(let kind):
            if kind == .google || kind == .microsoft { await chooseProvider(kind) }
        case .byHand:
            break
        case .browser(let kind, let address, let again):
            if let again { await markSigningAgain(again) }
            await startBrowser(kind, expected: address)
        case .ownProject(let address, let again):
            if let again { await markSigningAgain(again) }
            ownAddress = address
            await openOwnProject()
        case .consent(let account):
            await startConsent(account: account)
        case .again(let account):
            if let found = try? await handle?.again(account: account), !closed {
                signingAgain = true
                apply(found)
            }
        }
    }

    /// The sheet signs `account` in again through a browser page: the run
    /// that follows keeps the account's name and says it signed in again.
    private func markSigningAgain(_ account: Int64) async {
        try? await handle?.signInAgainInBrowser(account: account)
        guard !closed else { return }
        signingAgain = true
    }

    /// A provider's tile: its address page.
    public func chooseTile(_ kind: TileKind) {
        trail = []
        tile = kind
        said = nil
        suggestion = nil
        page = .address
    }

    /// A provider's tile. Google offers its routes, Microsoft signs in at
    /// once in the browser, and the rest ask for an address.
    public func chooseProvider(_ kind: TileKind) async {
        switch kind {
        case .google:
            tile = kind
            guard let handle, let found = try? await handle.routes(address: nil), !closed else {
                return
            }
            go(.routes(found))
        case .microsoft:
            tile = kind
            await startBrowser(.microsoft, expected: nil)
        default:
            chooseTile(kind)
        }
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

    public func apply(_ found: LookedUp) {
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
        case .browser(let tile):
            // The address names a provider with a page of its own.
            ownAddress = typedAddress
            Task { [weak self] in await self?.followBrowser(tile) }
        case .exchange(let email, let server, let user):
            exchange = ExchangeForm()
            exchange.email = email
            exchange.server = server
            exchange.user = user
            exchangeServerTyped = true
            trail = []
            page = .exchange
        case .calendar(let server, let user):
            calendar = CalendarForm(server: server, user: user)
            trail = []
            page = .calendar
        case .appPassword(let email):
            appPasswordAddress = email
            appPasswordFailure = nil
            trail = []
            page = .appPassword
        }
    }

    /// The address typed on the address page, trimmed.
    private var typedAddress: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Where an address that names Google or Microsoft leads: Google
    /// offers its routes, Microsoft signs in at once.
    private func followBrowser(_ tile: TileKind) async {
        switch tile {
        case .google:
            guard let handle, let found = try? await handle.routes(address: ownAddress), !closed
            else { return }
            go(.routes(found))
        default:
            await startBrowser(.microsoft, expected: ownAddress)
        }
    }

    private func show(password data: PasswordPageData) {
        password = ""
        smtpPassword = ""
        davPassword = ""
        confirmed = false
        failure = nil
        go(.password(data))
        askBrowserOffer()
    }

    /// The password page on show, when the sheet shows one.
    private var passwordPage: PasswordPageData? {
        if case .password(let data) = page { return data }
        return nil
    }

    // MARK: JMAP

    /// Asks Rust whether the JMAP server on show takes a sign-in on its own
    /// page, and offers Sign In With Browser when it does and the page
    /// still shows that server.
    private func askBrowserOffer() {
        browserOffer = nil
        tokenOpen = true
        // Rust answers None for a page that shows no JMAP session.
        guard let shown = passwordPage, let handle else { return }
        let ask = browserOfferAsk
        Task { [weak self] in
            let offer = await ask(handle)
            guard let self, !closed, let offer, passwordPage == shown else { return }
            browserOffer = offer
            // A token already typed keeps its field open.
            tokenOpen = !password.isEmpty
            await checkReady()
        }
    }

    /// "Use an API Token Instead": the token field under Sign In With
    /// Browser.
    public func openToken() {
        tokenOpen = true
    }

    /// The Sign In With a Token switch: Rust words the page for a token or
    /// a password.
    public func useToken(_ on: Bool) async {
        guard let handle, !closed, let next = try? await handle.jmapPage(token: on), !closed
        else { return }
        if case .password = page { page = .password(next) }
        if !next.asksDavPassword { davPassword = "" }
        await checkReady()
    }

    /// Use IMAP Instead: the IMAP servers discovery found beside the JMAP
    /// session. Back returns to the session.
    public func useImapInstead() async {
        guard let handle, !closed, let imap = try? await handle.useImapInstead(), !closed
        else { return }
        show(password: imap)
    }

    /// The POP3 offer: Server Settings with POP3 picked, for the POP3
    /// server the provider offers beside IMAP.
    public func usePop3() async {
        guard let handle, !closed, let form = try? await handle.pop3Settings(), !closed
        else { return }
        server = form
        serverNote = nil
        serverProblem = nil
        await refreshRemovalTitles()
        go(.servers)
    }

    /// Sign In With Browser on a JMAP server: the page that waits, then the
    /// server's own page through the host. A failure shows on the password
    /// page under the button, which is how the person tries again.
    public func signInWithBrowser() async {
        guard let handle, canSignInWithBrowser, !isWorking, !closed,
            case .password(let from) = page,
            let waiting = try? await handle.jmapBrowserPage(), !closed
        else { return }
        // The browser takes no secret; a token typed and left is not sent.
        var handedOver = form
        handedOver.secret = ""
        davPassword = ""
        failure = nil
        isWorking = true
        jmapBrowserRunning = true
        canceling = false
        canSignIn = false
        canSignInWithBrowser = false
        go(.browser(waiting))
        startCountdown(seconds: Int(waiting.waitSeconds))
        let ended = await jmapBrowserRun(handle, handedOver)
        isWorking = false
        jmapBrowserRunning = false
        stopCountdown()
        pageURL = nil
        let canceled = canceling
        canceling = false
        guard !closed, let ended else { return }
        switch ended {
        case .failed(let card):
            backTo(from)
            failure = card
        case .nothing where canceled:
            if case .browser = page { backTo(from) }
        default:
            await endBrowser(ended)
        }
        await checkReady()
    }

    /// Back to the password page `from`, dropping the pages after it.
    private func backTo(_ from: PasswordPageData) {
        while let last = trail.popLast() {
            if last == .password(from) { break }
        }
        page = .password(from)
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

    /// Shows `last`, a page Back returns to. A password page has Rust hold
    /// its servers again, since a later page held others; until then Rust
    /// refuses a form from it. A yes given to other servers is not a yes to
    /// these, so it goes.
    private func leave(to last: Page) {
        page = last
        // Secrets typed for other servers stay with them.
        smtpPassword = ""
        davPassword = ""
        guard case .password(let shown) = last else { return }
        confirmed = false
        password = ""
        canSignIn = false
        canSignInWithBrowser = false
        guard let handle else { return }
        let before = holding
        holding = Task { [weak self] in
            // Two quick Backs start two of these. Rust has to hear them in
            // order, or it ends up holding the page already left.
            await before?.value
            _ = try? await handle.holdPage(page: shown.page)
            guard let self, !closed, page == .password(shown) else { return }
            askBrowserOffer()
            await checkReady()
        }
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
            consenting = nil
            page = .pick(pick)
        }
    }

    /// Back to where the person came from. Back from the page that waits
    /// for a JMAP sign-in ends the wait, as Cancel does.
    public func back() {
        if jmapBrowserRunning { return cancelBrowser() }
        failure = nil
        serverProblem = nil
        addProblem = nil
        if let last = trail.popLast() {
            leave(to: last)
            return
        }
        switch page {
        case .password, .closed, .servers:
            page = .address
        case .address, .exchange, .calendar, .routes, .appPassword:
            backToProviders()
        case .browser, .own, .consent:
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
        // Back may still be handing Rust the page's own servers.
        await holding?.value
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
        await endAdding(ended)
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
        await endAdding(ended)
    }

    private func endAdding(_ ended: AddedElsewhere) async {
        switch ended {
        case .added(let account, let again):
            if again { await signedInAgain(account: account) } else { showAdded(account) }
        case .problem(let line):
            addProblem = line
        case .nothing:
            break
        }
    }

    // MARK: Signing in

    /// The form as typed, for Rust to judge and to send.
    private var form: SignInForm {
        let shown = passwordPage
        return SignInForm(
            page: shown?.page ?? 0, secret: password, smtpSecret: smtpPassword,
            davSecret: shown?.asksDavPassword == true ? davPassword : "",
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            token: shown?.token ?? false, confirmed: confirmed)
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
        var browser = false
        if browserOffer != nil {
            browser = (try? await handle.jmapBrowserReady(confirmed: asked.confirmed)) ?? false
        }
        guard mine == readyAsk, !closed else { return }
        canSignIn = ready && !isWorking
        canSignInWithBrowser = browser && !isWorking
    }

    /// Hands the password over, clears it, and shows how the sign-in ended.
    public func signIn() async {
        guard let handle, canSignIn, !isWorking, !closed else { return }
        let handedOver = form
        password = ""
        smtpPassword = ""
        davPassword = ""
        failure = nil
        isWorking = true
        canSignIn = false
        defer { isWorking = false }
        guard let ended = try? await handle.signIn(form: handedOver), !closed else { return }
        switch ended {
        case .added(let account, let again):
            if again {
                await signedInAgain(account: account)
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

    /// An account signed in again: the window says so and the sheet goes.
    func signedInAgain(account: Int64) async {
        guard !closed else { return }
        let email = (try? await mail.accounts())?.first { $0.id == account }?.email ?? ""
        // The sheet went while the accounts were read: a newer sheet is not ours to close.
        guard !closed else { return }
        signedInAgain(fill(tr("{account} is signed in again."), ["account": email]))
        finished()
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
        consenting = nil
        added = nil
        address = ""
        name = ""
        failure = nil
        said = nil
        tile = nil
        trail = []
        if let pick = try? await mail.pickProvider(), !closed { page = .pick(pick) }
    }

    // MARK: Google's routes and the browser

    /// A row of the routes page: where it leads is Rust's to say.
    public func choose(route: RouteKind) async {
        guard let handle, !closed, 
            let next = try? await handle.chooseRoute(
                route: route, calendar: consenting != nil), !closed
        else { return }
        switch next {
        case .setup:
            await openOwnProject()
        case .savedProject:
            if (try? await handle.ownUseSaved()) == true, !closed {
                ownReady = true
                await ownGo(.file)
            } else {
                await openOwnProject()
            }
        case .browser:
            if consenting != nil {
                await connectCalendar(ownProject: false)
            } else {
                await startBrowser(.google, expected: ownAddress)
            }
        case .appPassword:
            appPasswordFailure = nil
            if let ownAddress { appPasswordAddress = ownAddress }
            go(.appPassword)
        case .onlineAccounts:
            break
        }
    }

    /// Signs in in the browser. The page that waits shows first, and the
    /// provider's page opens through the host.
    public func startBrowser(_ browser: BrowserKind, expected: String?) async {
        guard let handle, !closed, !isWorking else { return }
        lastBrowser = browser
        failure = nil
        projectProblem = nil
        isWorking = true
        defer {
            isWorking = false
            stopCountdown()
        }
        guard let route = try? await handle.browserRoute(browser: browser, address: expected),
            !closed
        else { return }
        switch route {
        case .ownProject(let address):
            ownAddress = address
            isWorking = false
            await openOwnProject()
            return
        case .refused(let page, let card):
            go(.browser(page))
            failure = card
            return
        case .go(let page):
            go(.browser(page))
            startCountdown(seconds: Int(page.waitSeconds))
        }
        guard let ended = try? await handle.signInBrowser(browser: browser, expected: expected),
            !closed
        else { return }
        await endBrowser(ended)
    }

    /// The account the sheet offers its calendar and contacts to. The
    /// project setup then connects those instead of adding an account.
    public private(set) var consenting: Int64?
    /// Whether the last try to connect the calendar went through the
    /// person's own project, for Try Again.
    private var consentsThroughOwn = false

    /// Offers an account its calendar and contacts.
    public func startConsent(account: Int64) async {
        guard let handle, !closed, !isWorking else { return }
        failure = nil
        projectProblem = nil
        guard let choice = try? await handle.calendarChoice(account: account), !closed else {
            return
        }
        consenting = account
        go(.consent(choice))
    }

    /// Asks Google for the calendar and contacts of the account the sheet
    /// offers them to, through the person's own project or without one.
    public func connectCalendar(ownProject: Bool) async {
        guard let handle, let account = consenting, !closed, !isWorking else { return }
        consentsThroughOwn = ownProject
        failure = nil
        projectProblem = nil
        isWorking = true
        defer {
            isWorking = false
            stopCountdown()
        }
        guard let route = try? await handle.browserRoute(browser: lastBrowser, address: nil),
            !closed
        else { return }
        switch route {
        case .go(let page):
            go(.browser(page))
            startCountdown(seconds: Int(page.waitSeconds))
        case .refused(let page, let card):
            go(.browser(page))
            failure = card
            return
        case .ownProject:
            return
        }
        guard
            let ended = try? await handle.consentBrowser(
                account: account, ownProject: ownProject), !closed
        else { return }
        await endBrowser(ended)
    }

    private func endBrowser(_ ended: BrowserResult) async {
        switch ended {
        case .added(let account, let again, let features):
            withheld = features
            if again { finished() } else { showAdded(account) }
        case .connected:
            finished()
        case .ownProblem(let words, let links, let back):
            projectProblem = ProjectProblem(words: words, links: links, back: back)
        case .failed(let card):
            failure = card
        case .nothing:
            break
        }
    }

    /// Cancel on the waiting page: the wait ends without a failure and the
    /// sheet goes back. A JMAP sign-in whose browser came back keeps the
    /// account before it stops, so its page says Canceling… and goes when
    /// the run ends.
    public func cancelBrowser() {
        if jmapBrowserRunning {
            guard !canceling else { return }
            canceling = true
            handle?.cancelBrowser()
            stopCountdown()
            return
        }
        handle?.cancelBrowser()
        stopCountdown()
        failure = nil
        projectProblem = nil
        back()
    }

    /// Whether Copy Link just copied the link, for its line.
    public private(set) var linkWasCopied = false

    /// Copy Link put the page's address on the clipboard.
    public func copiedLink() {
        linkWasCopied = true
    }

    /// Try Again on the waiting page after a failure.
    public func tryBrowserAgain() async {
        linkWasCopied = false
        if consenting != nil { return await connectCalendar(ownProject: consentsThroughOwn) }
        await startBrowser(lastBrowser, expected: ownAddress ?? nil)
    }

    /// Open Page Again on the waiting page.
    public func openPageAgain() {
        if let pageURL, let url = URL(string: pageURL) { openURL(url) }
    }

    /// The core asks the host to open a sign-in page.
    func pageToOpen(_ url: String) {
        guard !closed else { return }
        pageURL = url
        if let url = URL(string: url) { openURL(url) }
    }

    private func startCountdown(seconds: Int) {
        countdown?.cancel()
        let total = seconds > 0 ? seconds : Int(browserWaitSeconds())
        let end = ContinuousClock.now + .seconds(total)
        secondsLeft = total
        countdown = Task { [weak self] in
            while !Task.isCancelled {
                let left = max(0, Int((end - .now) / .seconds(1)))
                self?.secondsLeft = left
                if left == 0 { return }
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    private func stopCountdown() {
        countdown?.cancel()
        countdown = nil
        secondsLeft = nil
    }

    /// "4:59 left", in Rust's words.
    public var timeLeft: String? {
        secondsLeft.map { PenguinMailFFI.timeLeft(seconds: UInt32($0)) }
    }

    /// The links the app password page and its failures open.
    public var appPasswordLinks: AppPasswordLinks { PenguinMailFFI.appPasswordLinks() }

    private func appPasswordChanged() {
        Task { [weak self] in await self?.checkAppPassword() }
    }

    /// Asks Rust whether Sign In can go and what to say under the entry.
    public func checkAppPassword() async {
        guard let handle, !closed else { return }
        let address = appPasswordAddress
        let pasted = appPassword
        let ready = (try? await handle.appPasswordReady(address: address, pasted: pasted)) ?? false
        let note = (try? await handle.appPasswordNote(pasted: pasted)) ?? nil
        guard address == appPasswordAddress, pasted == appPassword, !closed else { return }
        canSignInWithAppPassword = ready && !isWorking
        appPasswordNote = note
    }

    /// Signs in to Gmail with an app password, handing it over.
    public func signInWithAppPassword() async {
        guard let handle, canSignInWithAppPassword, !isWorking, !closed else { return }
        let address = appPasswordAddress
        let pasted = appPassword
        appPassword = ""
        appPasswordFailure = nil
        isWorking = true
        canSignInWithAppPassword = false
        defer { isWorking = false }
        guard
            let ended = try? await handle.signInAppPassword(address: address, pasted: pasted),
            !closed
        else { return }
        switch ended {
        case .added(let account, let again):
            if again { await signedInAgain(account: account) } else { showAdded(account) }
        case .failed(let words, let actions):
            appPasswordFailure = AppPasswordProblem(words: words, actions: actions)
        case .nothing:
            break
        }
    }

    /// A button under an app password failure.
    public func press(_ action: AppPasswordAction) async {
        let links = appPasswordLinks
        switch action {
        case .openAppPasswords:
            if let url = URL(string: links.appPasswords) { openURL(url) }
        case .openGmailLabels:
            if let url = URL(string: links.labels) { openURL(url) }
        case .signInAnotherWay, .back:
            appPasswordFailure = nil
            back()
        case .tryAgain:
            appPasswordFailure = nil
        }
    }

    // MARK: The own Google project

    /// Opens the setup where the person left it.
    public func openOwnProject() async {
        guard let handle, !closed, let step = try? await handle.ownResume(), !closed else {
            return
        }
        ownResumed = step != .intro
        await ownGo(step)
    }

    /// Shows one step of the setup, remembering the person reached it.
    public func ownGo(_ step: OwnStepKind) async {
        guard let handle, !closed, 
            let shown = try? await handle.ownPage(step: step, calendar: consenting != nil), !closed
        else { return }
        if step != .intro, step != .file, step != .warning {
            try? await handle.ownReached(step: step)
        }
        go(.own(shown))
    }

    /// Forgets the step reached and goes back to the intro.
    public func ownStartOver() async {
        try? await handle?.ownReached(step: nil)
        ownResumed = false
        // The calendar page stays under the setup it opened.
        let under = trail.filter { if case .consent = $0 { true } else { false } }
        await ownGo(.intro)
        trail = under
    }

    /// The next step of the setup, or the one after the last.
    public func ownNext(from step: OwnStepKind) async {
        let order: [OwnStepKind] = [.intro, .project, .apis, .screen, .publish, .key, .file, .warning]
        guard let at = order.firstIndex(of: step), at + 1 < order.count else { return }
        await ownGo(order[at + 1])
    }

    /// The pasted Client ID and secret changed. A pair edited away from a
    /// valid one takes back the key it gave; half a pair says nothing.
    public func ownPasted() async {
        guard let handle, !closed else { return }
        let id = ownId.trimmingCharacters(in: .whitespacesAndNewlines)
        let secret = ownSecret.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !id.isEmpty, !secret.isEmpty else {
            if ownFromPaste {
                handle.ownForgetKey()
                ownReady = false
                ownFromPaste = false
            }
            ownProblem = nil
            return
        }
        guard let read = try? await handle.ownKey(id: id, secret: secret), !closed else { return }
        applyOwnKey(read, fromPaste: true)
    }

    /// The key file the person chose or dropped.
    public func ownChoose(file: URL) async {
        guard let handle, !closed,
            let read = try? await handle.ownFile(path: file.path(percentEncoded: false)), !closed
        else { return }
        applyOwnKey(read, fromPaste: false)
        ownFileName = ownReady ? file.lastPathComponent : nil
    }

    private func applyOwnKey(_ read: OwnKeyResult, fromPaste: Bool) {
        switch read {
        case .ready:
            ownReady = true
            ownProblem = nil
            ownFromPaste = fromPaste
        case .problem(let line):
            ownReady = false
            ownProblem = line
            ownFromPaste = false
        }
    }

    /// Sign in on the file page: a key held goes on to the warning page.
    public func ownSignInPressed() async {
        if ownReady {
            await ownGo(.warning)
        } else if ownId.isEmpty && ownSecret.isEmpty {
            return
        } else {
            await ownPasted()
            if ownReady { await ownGo(.warning) }
        }
    }

    /// Sign in with Google on the warning page: the browser, through the key.
    public func ownSignIn() async {
        if consenting != nil { return await connectCalendar(ownProject: true) }
        await startBrowser(.google, expected: ownAddress)
    }

    /// Leaves the setup for the app password.
    public func ownUseAppPassword() async {
        appPasswordFailure = nil
        appPasswordAddress = ownAddress ?? appPasswordAddress
        go(.appPassword)
    }

    /// Back into the setup from a failure of the own project.
    public func ownBack(_ back: OwnBackData) async {
        projectProblem = nil
        failure = nil
        if let step = back.step {
            await ownGo(step)
        } else {
            if (try? await handle?.ownUseSaved()) == true { ownReady = true }
            await ownGo(.file)
        }
    }

    // MARK: Closing

    /// The sheet is gone: the core's handle drops, no answer is wanted and
    /// no field keeps what was typed.
    public func close() {
        guard !closed else { return }
        // A question nobody answered is a Cancel.
        certificate?.cancel()
        certificate = nil
        closed = true
        countingTask?.cancel()
        countingTask = nil
        handle?.close()
        handle = nil
        address = ""
        password = ""
        smtpPassword = ""
        davPassword = ""
        browserOffer = nil
        canceling = false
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
        signingAgain = false
        appPasswordAddress = ""
        appPassword = ""
        appPasswordFailure = nil
        ownId = ""
        ownSecret = ""
        ownProblem = nil
        ownReady = false
        ownFileName = nil
        projectProblem = nil
        consenting = nil
        withheld = []
        pageURL = nil
        stopCountdown()
        trail = []
        page = .address
    }

    // MARK: What the core asks

    /// A certificate the system refused, and the question whether to
    /// accept it: the review sheet shows over this one.
    func certificateAsked(_ ask: UInt64, _ review: CertificateReview) {
        // A sheet that went cannot be asked; the core's own wait ends with its handle.
        guard !closed else { return }
        certificate = CertificateQuestion(review: review) { [weak self] accept in
            self?.handle?.answerCertificate(ask: ask, accept: accept)
            self?.certificate = nil
        }
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor.
final class SetupBridge: SetupSink, @unchecked Sendable {
    @MainActor weak var model: AccountSetup?

    func certificate(ask: UInt64, review: CertificateReview) {
        Task { @MainActor [weak self] in self?.model?.certificateAsked(ask, review) }
    }

    func openUrl(url: String) {
        Task { @MainActor [weak self] in self?.model?.pageToOpen(url) }
    }
}
