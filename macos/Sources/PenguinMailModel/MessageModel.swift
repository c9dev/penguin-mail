import Foundation
import Observation
import PenguinMailFFI

/// A conversation in a window of its own, opened from the main window's
/// list. It keeps the mailbox it was opened from, so what its buttons
/// do stays put when the main window moves on.
/// Rust decides what an action does; after one that takes the mail out of
/// that mailbox the window closes, since a conversation of its own has
/// nowhere to step to.
@MainActor @Observable
public final class MessageModel {
    public internal(set) var taskMenu: MenuModel?
    public let key: ThreadKey
    /// The mailbox the conversation was opened from.
    public let mailbox: MailboxKey
    public let conversation: Conversation
    /// The window's title: the subject, as the list gave it.
    public let title: String
    /// What to say at the bottom of the window, once. A new line, or none,
    /// drops the Undo of the line before; an action sets its token after.
    public private(set) var toast: String? { didSet { undoToken = nil; toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0
    /// The token that takes back the last action, while it can be.
    public private(set) var undoToken: UInt64?
    /// The question Rust put before the action went on, such as whether
    /// a trash from a smart mailbox takes its Sent messages too.
    public private(set) var question: QuestionData?
    /// Whether the person ticked the question's check box.
    public var rememberAnswer = false

    /// Where a draft goes once Rust has made one.
    public var compose: (DraftData) -> Void = { _ in }
    /// Opens a draft that is the only copy of its message, with changes to
    /// save, as the main window's `reopen` does.
    @ObservationIgnored var reopen: (DraftData) -> Void = { _ in }
    /// The words of Summarize and Explain, which the assistant knows, and
    /// the way to ask it about this window's conversation.
    @ObservationIgnored public var analysisTitle: (AnalysisKind) -> String? = { _ in nil }
    @ObservationIgnored public var analyze: ((AnalysisKind) -> Void)?
    /// Whether there is an assistant to ask.
    public var canAnalyze: Bool { analyze != nil }
    /// Closes the window. The host sets it.
    public var closeWindow: () -> Void = {}
    /// The main window's row for the conversation now, while its list
    /// holds one.
    @ObservationIgnored var current: () -> ThreadRow? = { nil }
    /// Takes what an action said, and its Undo, once this window has
    /// closed after it, for the main window to show.
    @ObservationIgnored var handOff: (String?, UInt64?) -> Void = { _, _ in }

    /// Whether the conversation carries a flag, as last known here, for
    /// when the main window's list no longer holds its row.
    private var flaggedHere: Bool
    let mail: PenguinMail

    init(mail: PenguinMail, key: ThreadKey, mailbox: MailboxKey, row: ThreadRow?) {
        self.mail = mail
        self.key = key
        self.mailbox = mailbox
        conversation = Conversation(mail: mail)
        let subject = row?.subject ?? ""
        title = subject.isEmpty ? tr("Conversation") : subject
        flaggedHere = row?.flagged == true
        conversation.say = { [weak self] text in self?.toast = text }
        conversation.mailbox = { [weak self] in self?.mailbox ?? mailbox }
        conversation.acted = { [weak self] outcome in
            guard let self else { return }
            if outcome.moveOn {
                handOff(outcome.toast, outcome.undo)
                closeWindow()
                return
            }
            if let text = outcome.toast { toast = text }
            undoToken = outcome.undo
        }
        conversation.permissionAsked = { [weak self] ask in self?.toast = ask.heading }
        // A message window writes, but has no mail list or Contacts of its
        // own to search or show, so the card leaves those two out.
        conversation.writeTo = { [weak self] address in
            guard let self else { return }
            Task { await self.mailto(mailtoURI(for: address)) }
        }
    }

    public var theme: ThemeKind {
        get { conversation.theme }
        set { conversation.theme = newValue }
    }

    /// Asks the person where to put a file; see `Conversation.chooseFile`.
    public var chooseFile: (String) async -> URL? {
        get { conversation.chooseFile }
        set { conversation.chooseFile = newValue }
    }

    /// Whether the conversation carries a flag: the main window's row
    /// while there is one, else what this window last knew.
    public var flagged: Bool {
        current()?.flagged ?? flaggedHere
    }

    /// Shows the conversation. The host calls it as the window opens.
    public func start() {
        if conversation.key != key { conversation.show(key) }
    }

    /// Lets go of the core's handle. The window closing calls it.
    public func stop() {
        conversation.leave()
    }

    /// Runs a mail command on the conversation. When Rust says the mail
    /// left the mailbox, the window closes and the main window says what
    /// happened, with its Undo.
    public func perform(_ command: MailCommand) async {
        let wasFlagged = flagged
        do {
            let outcome = try await mail.act(command: command, threads: [key], from: mailbox)
            if let asked = outcome.question {
                rememberAnswer = false
                question = asked
                return
            }
            if let kind = outcome.callOff { return try await callOff(kind) }
            settle(outcome)
            // One conversation's flag only turns over.
            if command == .toggleFlag { flaggedHere = !wasFlagged }
            if case .flagColor = command { flaggedHere = true }
            if command == .clearFlag { flaggedHere = false }
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// Delete on a message still to go out: it is called off, and the window
    /// closes on it.
    private func callOff(_ kind: CallOffKind) async throws {
        let line: String?
        switch kind {
        case .queued: line = try await mail.dropQueued(keys: [key])
        case .scheduled:
            let done = try await mail.cancelScheduled(keys: [key])
            // One the server could not take is in `reopen` and nowhere else.
            for draft in done.reopen { reopen(draft) }
            line = done.lines.last
        }
        handOff(line, nil)
        closeWindow()
    }

    /// What an action came to: the window closes after one that took the
    /// mail out of the mailbox, and otherwise says it here.
    func settle(_ outcome: ActOutcome) {
        if outcome.moveOn {
            handOff(outcome.toast, outcome.undo)
            closeWindow()
            return
        }
        if let text = outcome.toast { toast = text }
        undoToken = outcome.undo
    }

    /// The person's answer to Rust's question, with the check box if it
    /// had one. A yes goes on with the action.
    public func answer(_ yes: Bool) async {
        guard let asked = question else { return }
        question = nil
        let remember = rememberAnswer
        rememberAnswer = false
        do {
            settle(try await mail.answerRemembering(token: asked.token, yes: yes, remember: remember))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    public func undo() async {
        guard let token = undoToken else { return }
        undoToken = nil
        do {
            toast = try await mail.undo(token: token)
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    public func dismissToast() {
        toast = nil
    }

    /// Says a line that nothing takes back.
    func say(_ line: String) {
        toast = line
    }

    @ObservationIgnored private(set) lazy var replying = Replying(mail: mail)

    public func respond(_ kind: ReplyKindData) async {
        do {
            guard let draft = try await replying.respond(kind, to: key, say: { [weak self] in self?.toast = $0 })
            else { return }
            compose(draft)
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// A `mailto:` link in a message: a new message filled in from it.
    public func mailto(_ uri: String) async {
        do {
            compose(try await mail.mailto(account: key.account, uri: uri))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }
}

/// The message windows that are open, one per conversation. Opening a
/// conversation that already has one hands that one back, for the host to
/// bring forward.
@MainActor
public final class MessageWindows {
    private var models: [ThreadKey: MessageModel] = [:]

    public init() {}

    /// How many are open.
    public var count: Int { models.count }

    /// The window model for `key`: the open one, or one `make` builds,
    /// with whether it is new.
    public func open(_ key: ThreadKey, make: (ThreadKey) -> MessageModel) -> (model: MessageModel, isNew: Bool) {
        if let open = models[key] { return (open, false) }
        let model = make(key)
        models[key] = model
        return (model, true)
    }

    /// A task changed: each window reads its strips again.
    public func tasksChanged() {
        for model in models.values { Task { await model.conversation.readTasks() } }
    }

    /// Forgets the window of `model`, which closed.
    public func closed(_ model: MessageModel) {
        if models[model.key] === model { models[model.key] = nil }
    }
}
