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
        if case .tile(let kind) = opening { chooseTile(kind) }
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
            said = line.isEmpty ? nil : line
        case .closed(let title, let body, let stamp, let link):
            page = .closed(ClosedAdvice(title: title, body: body, stamp: stamp, link: link))
        case .browser:
            break
        }
    }

    private func show(password data: PasswordPageData) {
        password = ""
        smtpPassword = ""
        confirmed = false
        failure = nil
        page = .password(data)
    }

    /// Back to the list of providers.
    public func backToProviders() {
        Task { [weak self] in
            guard let self, let pick = try? await mail.pickProvider(), !closed else { return }
            tile = nil
            page = .pick(pick)
        }
    }

    /// Back to where the person came from.
    public func back() {
        failure = nil
        switch page {
        case .password, .closed:
            page = .address
        case .address:
            Task { [weak self] in
                guard let self, let pick = try? await mail.pickProvider(), !closed else { return }
                page = .pick(pick)
            }
        case .pick, .added:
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
