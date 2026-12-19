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

    public init(mail: PenguinMail?) {
        self.mail = mail
        buffer.deliver = { [weak self] changes in
            MainActor.assumeIsolated { self?.receive(changes) }
        }
    }

    /// What Rust tells: handed to `PenguinMail.openAssistant`.
    public var sink: AssistantSink { buffer }

    /// Opens the assistant and draws what it holds.
    public func start() async {
        guard let mail, handle == nil, !closed else { return }
        words = mail.assistantWords()
        guard let opened = try? await mail.openAssistant(sink: buffer), !closed else {
            return
        }
        handle = opened
        if let state = try? await opened.state(), !closed { show(state) }
    }

    // MARK: Drawing what Rust says

    private func receive(_ changes: [AssistantChange]) {
        guard !closed else { return }
        for change in changes { apply(change) }
    }

    /// Draws everything a state holds, from nothing.
    func show(_ state: AssistantState) {
        entries = []
        for item in state.items { add(item) }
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

    private func add(_ item: ItemData) {
        let kind: Entry.Kind =
            switch item {
            case .you(let text):
                .you(text)
            case .turn(let turn):
                .turn(turn)
            case .note(let text, let problem):
                .note(text: text, problem: problem)
            case .card(let card):
                .card(card)
            }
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

    /// Sends what the question box holds. `true` when the box should empty.
    public func submit(_ text: String) async -> Bool {
        guard let handle, !closed else { return false }
        return (try? await handle.submit(text: text)) ?? false
    }

    /// Ends the running turn, keeping what it did.
    public func stop() {
        handle?.stop()
    }

    /// Starts over with an empty chat.
    public func newChat() {
        handle?.newChat()
    }

    /// Ticks or unticks a line of a card about leaving mailing lists.
    public func tick(card: UInt64, line: Int, _ ticked: Bool) {
        handle?.tick(card: card, index: UInt32(line), ticked: ticked)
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

/// What the Rust side calls from its own thread. It keeps the changes in
/// the order they came and hands them to the main actor together, so a
/// change never overtakes the one before it.
final class SinkBuffer: AssistantSink, @unchecked Sendable {
    private let lock = NSLock()
    private var pending: [AssistantChange] = []
    private var scheduled = false
    var deliver: (@Sendable ([AssistantChange]) -> Void)? {
        get { lock.withLock { delivery } }
        set { lock.withLock { delivery = newValue } }
    }
    private var delivery: (@Sendable ([AssistantChange]) -> Void)?

    func changed(change: AssistantChange) {
        lock.lock()
        pending.append(change)
        let schedule = !scheduled
        scheduled = true
        lock.unlock()
        guard schedule else { return }
        DispatchQueue.main.async { [self] in
            lock.lock()
            let changes = pending
            pending = []
            scheduled = false
            let delivery = delivery
            lock.unlock()
            delivery?(changes)
        }
    }

    // The windows these need (a permission question, the browser, the
    // pasteboard, the main window) are the next tasks'.
    func permission(ask: PermissionAskData) {}
    func apiOff(service: String, enableUrl: String) {}
    func openUrl(url: String) {}
    func copy(text: String) {}
    func showThread(key: ThreadKey) {}
}
