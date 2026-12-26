import Foundation
import Observation
import PenguinMailFFI

/// The assistant's chat as a window draws it. Rust owns the conversation
/// (`mailrs_client::assistant::pane`): what was asked, what the model
/// did, what waits on the person. This holds what Rust last told it, in
/// the order it was told, and passes the person's clicks back.
@MainActor @Observable
public final class AssistantModel {
    /// One entry of the transcript, with a number of its own so a view
    /// keeps its place when an entry above it changes.
    public struct Entry: Identifiable, Equatable {
        public enum Kind: Equatable {
            case you(String)
            case turn(TurnData)
            case note(text: String, problem: Bool)
            case card(CardData)
        }
        public let id: Int
        public var kind: Kind
    }

    public private(set) var entries: [Entry] = []
    public private(set) var running = false
    /// The set-up page shows instead of the chat until a connection exists.
    public private(set) var setup = false
    /// The model's name for the header.
    public private(set) var model = ""
    public private(set) var starters = true
    public private(set) var chips: [AttachmentChipData] = []
    public private(set) var mcp = false
    public private(set) var skills = false
    public private(set) var words: AssistantWords?
    /// Counts up whenever a question is asked, so a view that follows the
    /// end knows to jump to it however far the reader had scrolled.
    public private(set) var questions = 0
    /// Whether the handle was closed: nothing Rust says after that draws.
    public private(set) var closed = false

    /// Where the assistant shows: nowhere, as the main window's trailing
    /// inspector, or in a window of its own. One place at a time, so the
    /// same chat is never drawn twice.
    public enum Place: Equatable, Sendable {
        case hidden, docked, detached
    }

    public private(set) var place = Place.hidden
    /// The model menu's list, while it is open or was read.
    public private(set) var modelMenu: ModelMenuData?
    /// A link in a reply the person clicked, waiting on their yes.
    public private(set) var pendingLink: URL?

    /// What the "What it did" rows the reader opened or shut by hand say,
    /// over what Rust started them as.
    private var opened: [UInt64: Bool] = [:]
    private var next = 0
    @ObservationIgnored private var handle: AssistantHandle?
    @ObservationIgnored private let mail: PenguinMail?
    @ObservationIgnored private let buffer = SinkBuffer()
    /// Says an error aloud; the view that shows the chat sets it, because
    /// speaking is AppKit's.
    @ObservationIgnored public var announce: (@MainActor (String) -> Void)?
    /// Where an answer to a card goes; tests hold it to count them.
    @ObservationIgnored var answerer: (@MainActor (UInt64, VerdictData) -> Void)?
    @ObservationIgnored private var answered: Set<UInt64> = []
    @ObservationIgnored private var starting = false
    @ObservationIgnored private var lastReported: OnScreenData?
    /// Opens and closes the window the assistant detaches into; the app
    /// holds the way to do either.
    @ObservationIgnored public var openDetached: (@MainActor () -> Void)?
    @ObservationIgnored public var closeDetached: (@MainActor () -> Void)?
    /// Opens Settings > AI, for the set-up page and the model menu.
    @ObservationIgnored public var openSettings: (@MainActor () -> Void)?
    /// Starts Summarize or Explain on the conversation the main window
    /// shows; the app holds the way to reach it.
    @ObservationIgnored public var analyzing: (@MainActor (AnalysisKind) -> Void)?
    /// The conversation the main window has open, for Summarize and
    /// Explain to read.
    @ObservationIgnored public var thread: (@MainActor () -> ThreadHandle?)?
    /// Where an analysis goes; tests hold the answer here.
    @ObservationIgnored var analyzer: (@MainActor (AnalysisKind, ThreadHandle) async -> Bool)?
    /// A tool found an account lacking a Google permission: the question
    /// Grant Access puts.
    @ObservationIgnored public var askedPermission: (@MainActor (PermissionAskData) -> Void)?
    /// The Google Cloud project has a service switched off.
    @ObservationIgnored public var apiWasOff: (@MainActor (_ service: String, _ enableUrl: String) -> Void)?
    /// What to say in the chat's own window when it is detached, since the
    /// main window is not where the person is looking then.
    public private(set) var toast: String? { didSet { toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0
    public private(set) var toastButton: MainModel.ToastButton?

    public func say(_ text: String, button: MainModel.ToastButton? = nil) {
        toast = text
        toastButton = button
    }

    public func dismissToast() {
        toast = nil
        toastButton = nil
    }

    /// Puts text on the pasteboard.
    @ObservationIgnored public var copied: (@MainActor (String) -> Void)?
    /// Selects a conversation in the main window.
    @ObservationIgnored public var showThread: (@MainActor (ThreadKey) -> Void)?
    /// Where a tick on a mailing-list card goes; tests listen here.
    @ObservationIgnored var ticker: (@MainActor (UInt64, Int, Bool) -> Void)?
    /// Opens an address the person agreed to open.
    @ObservationIgnored public var openLink: (@MainActor (URL) -> Void)?
    /// Where a question goes; tests hold the answer here.
    @ObservationIgnored var submitter: (@MainActor (String) async -> Bool)?
    /// Where the model list is asked for; tests hold the answer here.
    @ObservationIgnored private var menuTicket = 0
    @ObservationIgnored var menuLoader: (@MainActor (String) async -> ModelMenuData?)?
    /// Where what the main window shows goes; tests listen here.
    @ObservationIgnored var reporter: (@MainActor (OnScreenData) -> Void)?

    public init(mail: PenguinMail?) {
        self.mail = mail
        words = mail?.assistantWords()
        buffer.deliver = { [weak self] events in
            MainActor.assumeIsolated { self?.receive(events) }
        }
    }

    /// What Rust tells: handed to `PenguinMail.openAssistant`.
    public var sink: AssistantSink { buffer }

    /// Opens the assistant and draws what it holds.
    public func start() async {
        guard let mail, handle == nil, !starting, !closed else { return }
        starting = true
        defer { starting = false }
        guard let opened = try? await mail.openAssistant(sink: buffer), !closed else {
            return
        }
        handle = opened
        if let state = try? await opened.state(), !closed { show(state) }
        if let lastReported { opened.reportOnScreen(shown: lastReported) }
    }

    /// Reads everything again from Rust, as after a setting changed.
    public func reload() async {
        guard let handle, !closed else { return }
        handle.refresh()
        if let state = try? await handle.state(), !closed { show(state) }
    }

    // MARK: Drawing what Rust says

    private func receive(_ events: [SinkBuffer.Event]) {
        guard !closed else { return }
        for event in events {
            switch event {
            case .change(let change): apply(change)
            case .permission(let ask): askedPermission?(ask)
            case .apiOff(let service, let url): apiWasOff?(service, url)
            case .openUrl(let url): open(address: url)
            case .copy(let text): copied?(text)
            case .showThread(let key): showThread?(key)
            }
        }
    }

    /// Opens an address a tool chose, after the person approved the tool:
    /// only web and mail addresses, whatever the tool says.
    private func open(address: String) {
        guard let url = URL(string: address), let scheme = url.scheme?.lowercased(),
            ["http", "https", "mailto"].contains(scheme)
        else { return }
        openLink?(url)
    }

    /// Draws everything a state holds. An item that is already on screen
    /// keeps its entry, so a view keeps its place and a question or a
    /// problem already shown does not count or sound a second time; an
    /// item after the last one that matches is new.
    func show(_ state: AssistantState) {
        var kept: [Entry] = []
        var fresh = state.items[...]
        for (at, item) in state.items.enumerated() {
            let kind = Self.kind(of: item)
            if at < entries.count, Self.same(entries[at].kind, kind) {
                kept.append(Entry(id: entries[at].id, kind: kind))
                fresh = state.items[(at + 1)...]
            } else {
                break
            }
        }
        entries = kept
        for item in fresh { add(item) }
        running = state.running
        setup = state.setup
        model = state.model
        starters = state.starters
        chips = state.chips
        mcp = state.mcp
        skills = state.skills
    }

    func apply(_ change: AssistantChange) {
        guard !closed else { return }
        switch change {
        case .cleared:
            entries = []
            opened = [:]
            answered = []
        case .added(let item):
            add(item)
        case .row(let turn, let index, let row, let added):
            changeTurn(turn) { data in
                let at = Int(index)
                if added, at <= data.rows.count {
                    data.rows.insert(row, at: at)
                } else if at < data.rows.count {
                    data.rows[at] = row
                } else {
                    data.rows.append(row)
                }
            }
        case .loose(let card):
            replace(card)
        case .turn(let turn, let status, let summary, let mark):
            changeTurn(turn) { data in
                data.status = status
                data.summary = summary
                data.mark = mark
            }
        case .running(let now):
            running = now
        case .mode(let setup, let model):
            self.setup = setup
            self.model = model
        case .starters(let show):
            starters = show
        case .chips(let now):
            chips = now
        }
    }

    private static func kind(of item: ItemData) -> Entry.Kind {
        switch item {
        case .you(let text): .you(text)
        case .turn(let turn): .turn(turn)
        case .note(let text, let problem): .note(text: text, problem: problem)
        case .card(let card): .card(card)
        }
    }

    /// Whether `now` is the item `shown` already draws: equal, or the same
    /// turn or card with what Rust has changed in it since.
    private static func same(_ shown: Entry.Kind, _ now: Entry.Kind) -> Bool {
        switch (shown, now) {
        case (.turn(let a), .turn(let b)): a.id == b.id
        case (.card(let a), .card(let b)): a.id == b.id
        default: shown == now
        }
    }

    private func add(_ item: ItemData) {
        let kind = Self.kind(of: item)
        next += 1
        entries.append(Entry(id: next, kind: kind))
        switch kind {
        case .you: questions += 1
        case .note(let text, true): announce?(text)
        default: break
        }
    }

    private func changeTurn(_ id: UInt64, _ body: (inout TurnData) -> Void) {
        guard let at = entries.firstIndex(where: { if case .turn(let t) = $0.kind { t.id == id } else { false } })
        else { return }
        guard case .turn(var data) = entries[at].kind else { return }
        body(&data)
        entries[at].kind = .turn(data)
    }

    /// A card that was answered comes back with its answer, wherever it
    /// sits: among the entries, or among a turn's rows.
    private func replace(_ card: CardData) {
        for at in entries.indices {
            switch entries[at].kind {
            case .card(let old) where old.id == card.id:
                entries[at].kind = .card(card)
            case .turn(var data):
                var changed = false
                for row in data.rows.indices {
                    if case .card(let old) = data.rows[row], old.id == card.id {
                        data.rows[row] = .card(card: card)
                        changed = true
                    }
                }
                if changed { entries[at].kind = .turn(data) }
            default:
                break
            }
        }
    }

    // MARK: The person's side

    /// Whether a turn's "What it did" is open: as the person left it, or
    /// as Show Details Expanded starts it.
    public func isOpen(_ turn: TurnData) -> Bool {
        opened[turn.id] ?? turn.expanded
    }

    public func setOpen(_ turn: TurnData, _ open: Bool) {
        opened[turn.id] = open
    }

    /// Answers a card, once: a second click on a card already answered,
    /// before Rust's word replaces its buttons, says nothing.
    public func decide(card: UInt64, _ verdict: VerdictData) {
        guard !closed, answered.insert(card).inserted else { return }
        if let answerer {
            answerer(card, verdict)
        } else {
            handle?.decide(card: card, verdict: verdict)
        }
    }

    /// Sends what the question box holds. `true` when the box should
    /// empty. While a turn runs, or with nothing typed, the box keeps what
    /// it holds.
    public func send(_ text: String) async -> Bool {
        guard !closed, !running, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return false }
        if let submitter { return await submitter(text) }
        guard let handle else { return false }
        return (try? await handle.submit(text: text)) ?? false
    }

    /// The question being typed. It lives here, not in the view, so that
    /// Detach and Dock, which draw the pane again in another place, keep it.
    public var draft = ""

    /// Whether a conversation is open for Summarize and Explain to read.
    public var canAnalyze: Bool { !closed && thread?() != nil }

    /// The words of the Summarize or Explain suggestion, which name the
    /// two commands too.
    public func title(of kind: AnalysisKind) -> String? {
        let wanted: StarterKind = kind == .summarize ? .summarize : .explain
        return words?.starters.first { $0.kind == wanted }?.text
    }

    /// Starts a fresh chat about the open conversation. The pane opens
    /// first, so what Rust says (a note when the conversation is still
    /// loading, when text was left out, or when no model is set up) is seen.
    public func analyze(_ kind: AnalysisKind) async {
        await analyze(kind, of: thread?())
    }

    /// The same for the conversation `found` shows, as a message window's
    /// buttons ask: that window's conversation, not the main window's.
    public func analyze(_ kind: AnalysisKind, of found: ThreadHandle?) async {
        guard !closed, let found else { return }
        if place == .hidden { place = .docked }
        if let analyzer {
            _ = await analyzer(kind, found)
            return
        }
        await start()
        guard let handle, !closed else { return }
        _ = try? await handle.analyze(kind: kind, thread: found)
    }

    /// What a starting suggestion does when picked.
    public func pick(_ starter: StarterData) {
        switch starter.kind {
        case .ask: Task { await ask(starter.text) }
        case .summarize: analyzing?(.summarize)
        case .explain: analyzing?(.explain)
        }
    }

    /// Asks something as if it were typed, as a starting suggestion does.
    public func ask(_ text: String) async {
        guard let handle, !closed, !running else { return }
        _ = try? await handle.ask(text: text)
    }

    /// What Return does in the question box: it sends, unless the text is
    /// being composed (the input method's Return picks a candidate), and
    /// Shift-Return starts another line.
    public enum ReturnKey: Equatable, Sendable {
        case send, newline, passThrough
    }

    public static func returnKey(shift: Bool, composing: Bool) -> ReturnKey {
        if composing { return .passThrough }
        return shift ? .newline : .send
    }

    /// The button beside the box: Stop while a turn runs, Send otherwise.
    public enum Primary: Equatable, Sendable {
        case send, stop
    }

    public var primary: Primary { running ? .stop : .send }

    /// Attaches files to the next question; one already attached stays one.
    public func attach(_ paths: [String]) {
        guard !closed else { return }
        handle?.attach(paths: paths)
    }

    public func unattach(_ index: Int) {
        guard !closed else { return }
        handle?.unattach(index: UInt32(index))
    }

    /// The Tools switches, which apply to the next question.
    public func setTools(mcp: Bool, skills: Bool) {
        guard !closed else { return }
        self.mcp = mcp
        self.skills = skills
        handle?.setTools(mcp: mcp, skills: skills)
    }

    // MARK: The model menu

    /// Reads the model menu for what was typed in its search field. An
    /// answer that arrives after the window closed is dropped.
    public func loadModels(query: String = "") async {
        guard !closed else { return }
        menuTicket += 1
        let mine = menuTicket
        let found: ModelMenuData?
        if let menuLoader {
            found = await menuLoader(query)
        } else if let handle {
            found = try? await handle.models(query: query)
        } else {
            found = nil
        }
        // Typing fires a search per key: the answer to the latest is the one
        // that stays, whatever order they come back in.
        guard !closed, mine == menuTicket else { return }
        modelMenu = found
    }

    public func chooseModel(_ id: String) {
        guard !closed else { return }
        handle?.chooseModel(id: id)
    }

    // MARK: Where it shows

    /// The View menu's command and the toolbar's button: shows the
    /// assistant docked, or hides it wherever it is.
    public func toggle() {
        switch place {
        case .hidden: place = .docked
        case .docked: place = .hidden
        case .detached:
            place = .hidden
            closeDetached?()
        }
    }

    /// Moves the chat out of the main window into a window of its own.
    public func detach() {
        guard place != .detached else { return }
        place = .detached
        openDetached?()
    }

    /// Brings the chat back into the main window.
    public func dock() {
        guard place != .docked else { return }
        let was = place
        place = .docked
        if was == .detached { closeDetached?() }
    }

    /// Hides the assistant, wherever it is.
    public func hide() {
        let was = place
        place = .hidden
        if was == .detached { closeDetached?() }
    }

    /// The window the chat detached into went away, however it went. The
    /// chat is not ended: it docks, still holding what was said, and Close
    /// hides it from there.
    public func detachedWindowClosed() {
        if place == .detached { place = .docked }
    }

    // MARK: What the main window shows

    /// Tells Rust what the main window shows, which the tools read as "on
    /// screen". Saying the same thing again says nothing.
    public func report(_ shown: OnScreenData) {
        guard !closed, shown != lastReported else { return }
        lastReported = shown
        if let reporter { reporter(shown) } else { handle?.reportOnScreen(shown: shown) }
    }

    // MARK: Links

    /// A link in a reply was clicked. The model wrote the link, so the
    /// person sees where it goes and says yes before anything opens.
    public func link(clicked url: URL) {
        guard !closed else { return }
        pendingLink = url
    }

    public func confirmLink() {
        guard let url = pendingLink else { return }
        pendingLink = nil
        openLink?(url)
    }

    public func cancelLink() {
        pendingLink = nil
    }

    /// Ends the running turn, keeping what it did.
    public func stop() {
        handle?.stop()
    }

    /// Starts over with an empty chat.
    public func newChat() {
        handle?.newChat()
    }

    /// Ticks or unticks a line of a card about leaving mailing lists. A
    /// line whose page is still being read, or on a card already answered,
    /// stays as it is.
    public func tick(card: UInt64, line: Int, _ ticked: Bool) {
        guard !closed, let found = self.card(card), found.answer == nil,
            found.lines.indices.contains(line), found.lines[line].ready
        else { return }
        if let ticker { ticker(card, line, ticked) } else {
            handle?.tick(card: card, index: UInt32(line), ticked: ticked)
        }
    }

    /// The card with this number, wherever it sits.
    func card(_ id: UInt64) -> CardData? {
        for entry in entries {
            switch entry.kind {
            case .card(let card) where card.id == id: return card
            case .turn(let turn):
                for row in turn.rows {
                    if case .card(let card) = row, card.id == id { return card }
                }
            default: break
            }
        }
        return nil
    }

    /// Closes the assistant: nothing Rust says afterward draws.
    public func close() {
        guard !closed else { return }
        closed = true
        buffer.deliver = nil
        handle?.close()
        handle = nil
    }
}

/// What the Rust side calls from its own thread. It keeps what it is told
/// in the order it came and hands it to the main actor together, so a
/// change never overtakes the one before it.
final class SinkBuffer: AssistantSink, @unchecked Sendable {
    enum Event: Sendable {
        case change(AssistantChange)
        case permission(PermissionAskData)
        case apiOff(service: String, enableUrl: String)
        case openUrl(String)
        case copy(String)
        case showThread(ThreadKey)
    }

    private let lock = NSLock()
    private var pending: [Event] = []
    private var scheduled = false
    private var delivery: (@Sendable ([Event]) -> Void)?
    var deliver: (@Sendable ([Event]) -> Void)? {
        get { lock.withLock { delivery } }
        set { lock.withLock { delivery = newValue } }
    }

    private func add(_ event: Event) {
        lock.lock()
        pending.append(event)
        let schedule = !scheduled
        scheduled = true
        lock.unlock()
        guard schedule else { return }
        DispatchQueue.main.async { [self] in
            lock.lock()
            let events = pending
            pending = []
            scheduled = false
            let delivery = delivery
            lock.unlock()
            delivery?(events)
        }
    }

    func changed(change: AssistantChange) { add(.change(change)) }
    func permission(ask: PermissionAskData) { add(.permission(ask)) }
    func apiOff(service: String, enableUrl: String) { add(.apiOff(service: service, enableUrl: enableUrl)) }
    func openUrl(url: String) { add(.openUrl(url)) }
    func copy(text: String) { add(.copy(text)) }
    func showThread(key: ThreadKey) { add(.showThread(key)) }
}
