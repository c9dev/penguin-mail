import Foundation
import Observation
import PenguinMailFFI

/// What the thread list is doing, as the sink told it.
public enum ListState: Equatable, Sendable {
    case idle
    case loading
    case loaded
    case failed(String)
}

/// The conversation's document, as the thread run sent it.
public struct PageState: Equatable, Sendable {
    /// Counts the documents the model was handed, so a view loads each once.
    public var id: Int
    public var html: String
    public var baseURL: String
    /// Whether remote loads stay blocked: until the core says the person,
    /// or the settings, let pictures in.
    public var blockRemote: Bool
}

/// Articles that replace the same ones on the page with this id.
public struct PatchState: Equatable, Sendable {
    public var id: Int
    public var articles: [ArticlePatch]
}

/// What the main window shows and what it can ask of the mail core. Rust
/// decides what an action does and what comes next; this holds the answer
/// for the views to draw. It never assumes which thread the core lives on:
/// every sink hands its events to the main actor, in order, before the
/// model reads them.
@MainActor @Observable
public final class MainModel {
    public private(set) var accounts: [AccountRow] = []
    public private(set) var mailboxes: [MailboxRow] = []
    /// How many times the sidebar was read from the core.
    public private(set) var sidebarReads = 0
    public private(set) var mailbox: MailboxKey?

    public private(set) var rows: [ThreadRow] = []
    public private(set) var listTitle = ""
    public private(set) var hasMore = false
    public private(set) var listState = ListState.idle

    public private(set) var selection: ThreadKey?
    public private(set) var page: PageState?
    public private(set) var patch: PatchState?
    public private(set) var attachments: [AttachmentRow] = []
    public private(set) var imageOffer: ImageOffer?
    /// What to say at the bottom of the window, once.
    public private(set) var toast: String?
    /// The token that takes back the last action, while it can be.
    public private(set) var undoToken: UInt64?

    /// Where a draft goes once Rust has made one. The host sets it to open
    /// the composer window.
    public var compose: (DraftData) -> Void = { _ in }

    /// The senders of a conversation whose remote pictures the person is
    /// being asked about, while the question is up.
    public private(set) var imageQuestion: [String]?
    private var imageAnswer: CheckedContinuation<Bool, Never>?

    public var theme: ThemeKind = .light {
        didSet {
            if theme != oldValue, let selection { show(selection) }
        }
    }

    public let handover: Handover
    let mail: PenguinMail
    private var list: ListHandle?
    private var session: ThreadSession?
    private var listTask: Task<Void, Never>?
    private var serial = 0

    public init(mail: PenguinMail) {
        self.mail = mail
        self.handover = mail.handover()
    }

    /// Opens the list, reads the sidebar and shows the unified Inbox.
    public func start() async {
        if list == nil {
            let (events, sink) = ListBridge.make()
            list = mail.openList(sink: sink)
            listTask = Task { [weak self] in
                for await event in events {
                    guard let self else { return }
                    self.apply(event)
                }
            }
            // A thread revealed before the start chose the mailbox and the
            // conversation; the new list hears both.
            if let mailbox {
                list?.show(mailbox: mailbox)
                if let selection { list?.selected(key: selection, byReader: false) }
            }
        }
        await refreshSidebar()
        if mailbox == nil {
            select(mailbox: .unified(standard: .inbox))
        }
    }

    /// Shows the conversation `key`, as a notification asks, in the
    /// unified Inbox when no mailbox is chosen yet. A window that has not
    /// started yet shows it once it does.
    public func reveal(thread key: ThreadKey) {
        if mailbox == nil {
            select(mailbox: .unified(standard: .inbox))
        }
        select(thread: key, byReader: false)
    }

    /// Lets go of the core's handles. A window closing calls it.
    public func stop() {
        listTask?.cancel()
        listTask = nil
        session?.end()
        session = nil
        list = nil
    }

    /// What the engine says. Accounts, labels or counts changing send the
    /// sidebar back to the core; a write that failed, whether an action
    /// from this window or the engine's own, is said in Rust's words.
    public func engineChanged(_ event: EngineEvent) {
        switch event {
        case .accountsChanged, .countsStale, .labelsChanged:
            Task { await refreshSidebar() }
        case .writeFailed(let message):
            // The action did not happen, so there is nothing to take back.
            undoToken = nil
            toast = message
        default:
            break
        }
    }

    public func refreshSidebar() async {
        do {
            async let found = mail.accounts()
            async let boxes = mail.mailboxes()
            let (accounts, mailboxes) = try await (found, boxes)
            sidebarReads += 1
            apply(accounts: accounts)
            if self.mailboxes != mailboxes { self.mailboxes = mailboxes }
        } catch {
            // The core went away: the window is closing, and the sidebar
            // stays as it was.
        }
    }

    /// Takes the account list as it is now: rows of an account that left
    /// go, and so does the conversation open from one.
    func apply(accounts now: [AccountRow]) {
        if accounts != now { accounts = now }
        let known = Set(now.map(\.id))
        rows.removeAll { !known.contains($0.account) }
        if let selection, !known.contains(selection.account) {
            deselect()
        }
        if let current = mailbox, let owner = current.account, !known.contains(owner) {
            select(mailbox: .unified(standard: .inbox))
        }
    }

    // MARK: Mailboxes and rows

    public func select(mailbox key: MailboxKey) {
        guard mailbox != key || listState == .idle else { return }
        mailbox = key
        rows = []
        hasMore = false
        deselect()
        list?.show(mailbox: key)
    }

    public func loadMore() {
        if hasMore { list?.more() }
    }

    public func reload() {
        list?.reload()
    }

    private func apply(_ event: ListEvent) {
        switch event {
        case .setRows(let new, let title, let more):
            rows = new
            listTitle = title
            hasMore = more
            listState = .loaded
        case .append(let new, let more):
            let have = Set(rows.map(\.key))
            rows += new.filter { !have.contains($0.key) }
            hasMore = more
        case .replace(let new):
            rows = new
        case .dropRows(let gone, let next):
            let keys = Set(gone)
            rows.removeAll { keys.contains($0.key) }
            // The core chose where to land, from the reader's direction and
            // the settings.
            if let chosen = selection, keys.contains(chosen) {
                if let next { select(thread: next, byReader: false) } else { deselect() }
            }
        case .loading:
            listState = .loading
        case .failed(let reason):
            listState = .failed(reason)
        }
    }

    // MARK: The open conversation

    /// Opens a conversation. `byReader` is false when the window moves the
    /// selection itself, which says nothing of the way the reader is going.
    public func select(thread key: ThreadKey?, byReader: Bool = true) {
        guard let key else { return deselect() }
        guard key != selection else { return }
        list?.selected(key: key, byReader: byReader)
        show(key)
    }

    private func show(_ key: ThreadKey) {
        answerImages(false)
        selection = key
        page = nil
        patch = nil
        attachments = []
        imageOffer = nil
        session?.end()
        let (events, sink) = ThreadBridge.make()
        serial += 1
        let id = serial
        let handle = mail.openThread(sink: sink, theme: theme)
        let opened = ThreadSession(id: id, key: key, handle: handle)
        opened.task = Task { [weak self] in
            for await event in events {
                // A conversation that was left behind has nothing more to
                // say to the window.
                guard let self, self.session?.id == id else { return }
                self.apply(event)
            }
        }
        session = opened
        handle.show(key: key)
    }

    private func deselect() {
        answerImages(false)
        selection = nil
        page = nil
        patch = nil
        attachments = []
        imageOffer = nil
        list?.selected(key: nil, byReader: false)
        session?.end()
        session = nil
    }

    private func apply(_ event: ThreadEvent) {
        switch event {
        case .whole(let html, let base, let imagesAllowed):
            serial += 1
            page = PageState(id: serial, html: html, baseURL: base, blockRemote: !imagesAllowed)
            patch = nil
        case .patch(let articles):
            serial += 1
            patch = PatchState(id: serial, articles: articles)
        case .attachments(let items):
            attachments = items
        case .offerImages(let offer):
            imageOffer = offer
        case .toast(let text):
            toast = text
        case .cleared:
            page = nil
            patch = nil
            attachments = []
            imageOffer = nil
        }
    }

    public func dismissToast() {
        toast = nil
    }

    /// The page could not take a patch: ask for the whole page.
    public func redraw() {
        session?.handle.redraw()
    }

    /// Answers the page's request for a picture at a `mailrs-cid:` address.
    /// Fails when the conversation left before its pictures came.
    public func inlinePicture(at address: String) async throws -> InlinePicture {
        guard let handle = session?.handle else { throw CancellationError() }
        return try await handle.inlinePicture(address: address)
    }

    /// Lets the page load its remote pictures, after asking when the
    /// conversation has more than one sender.
    public func loadImages() async {
        guard let offer = imageOffer, let session else { return }
        if offer.senders.count > 1, await !ask(aboutImagesFrom: offer.senders) { return }
        // The answer is for the conversation that asked.
        guard self.session?.id == session.id else { return }
        session.handle.loadImages(offer: offer)
    }

    /// Puts the question up and waits for `answerImages`.
    private func ask(aboutImagesFrom senders: [String]) async -> Bool {
        answerImages(false)
        return await withCheckedContinuation { waiting in
            imageAnswer = waiting
            imageQuestion = senders
        }
    }

    /// The person's answer to the question about pictures from several
    /// senders.
    public func answerImages(_ yes: Bool) {
        imageQuestion = nil
        imageAnswer?.resume(returning: yes)
        imageAnswer = nil
    }

    /// Asks the person where to put a file, given its name, and answers
    /// the place they chose, or nil if they backed out. The host shows the
    /// panel; a view cannot name it.
    public var chooseFile: (String) async -> URL? = { _ in nil }

    /// Asks where to save an attachment, then saves it there.
    public func save(_ item: AttachmentRow) async {
        guard let url = await chooseFile(item.filename) else { return }
        await saveAttachment(item, to: url)
    }

    /// Writes an attachment to `url`, which the person chose, and marks
    /// the file as one that came by mail, so the system checks it before
    /// the first time it opens.
    public func saveAttachment(_ item: AttachmentRow, to url: URL) async {
        guard let handle = session?.handle else { return }
        let name = item.filename
        do {
            try await handle.saveAttachment(id: item.id, to: url.path)
            Self.quarantine(url)
            toast = fill(tr("Saved {file}"), ["file": name])
        } catch {
            let reason = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
            toast = fill(tr("Could not save {file}: {reason}"), ["file": name, "reason": reason])
        }
    }

    /// Marks `url` as an attachment from email, as Mail does.
    nonisolated static func quarantine(_ url: URL) {
        var values = URLResourceValues()
        values.quarantineProperties = [
            "LSQuarantineType": "LSQuarantineTypeEmailAttachment",
            "LSQuarantineAgentName": "Penguin Mail",
        ]
        var file = url
        try? file.setResourceValues(values)
    }

    // MARK: Actions

    /// Runs a mail command on the conversation shown and steps on when Rust
    /// says the mail left the mailbox.
    public func perform(_ command: MailCommand) async {
        guard let key = selection, let from = mailbox else { return }
        do {
            let outcome = try await mail.act(command: command, threads: [key], from: from)
            if let text = outcome.toast { toast = text }
            undoToken = outcome.undo
            // Rust says where to land. The reader may have moved on while it
            // worked, and then there is nothing to step past.
            if outcome.moveOn, selection == key {
                if let next = outcome.next { select(thread: next, byReader: false) } else { deselect() }
            }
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

    /// The row of the conversation shown.
    public var selectedRow: ThreadRow? {
        selection.flatMap { chosen in rows.first { $0.key == chosen } }
    }

    public func respond(_ kind: ReplyKindData) async {
        guard let key = selection else { return }
        do {
            // The core answers the newest message unless the row names one.
            compose(try await mail.respond(kind: kind, to: key, messageId: key.messageId))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// A `mailto:` link in a message: a new message filled in from it.
    public func mailto(_ uri: String) async {
        do {
            compose(try await mail.mailto(account: selection?.account, uri: uri))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// Opens or closes a message of the conversation, as its header does.
    public func toggle(message id: String) {
        session?.handle.toggle(messageId: id)
    }

    public func newMessage() async {
        do {
            compose(try await mail.blank(account: selection?.account))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }
}

extension ThreadRow {
    /// The key that names the row to the core.
    public var key: ThreadKey {
        ThreadKey(account: account, threadId: threadId, messageId: messageId)
    }
}

extension MailboxKey {
    /// The account the mailbox belongs to, none for one that spans them.
    public var account: Int64? {
        switch self {
        case .unified: nil
        case .standard(let account, _): account
        case .label(let account, _): account
        case .folder(let account, _): account
        }
    }
}

extension FfiError {
    /// The sentence to show, for a failure that has one.
    var reason: String? {
        switch self {
        case .Failed(let reason): reason
        default: nil
        }
    }
}

/// The open conversation: its handle, and the task that reads what it says.
@MainActor
final class ThreadSession {
    let id: Int
    let key: ThreadKey
    let handle: ThreadHandle
    var task: Task<Void, Never>?

    init(id: Int, key: ThreadKey, handle: ThreadHandle) {
        self.id = id
        self.key = key
        self.handle = handle
    }

    func end() {
        task?.cancel()
        task = nil
        handle.clear()
    }
}

/// Fills `{name}` placeholders in a translated sentence.
func fill(_ text: String, _ values: [String: String]) -> String {
    PenguinMailFFI.fill(text: text, pairs: values.map { Pair(name: $0.key, value: $0.value) })
}

// MARK: Sinks

/// What the list sink heard, in the order the core said it.
enum ListEvent: Sendable {
    case setRows([ThreadRow], title: String, more: Bool)
    case append([ThreadRow], more: Bool)
    case replace([ThreadRow])
    case dropRows([ThreadKey], next: ThreadKey?)
    case loading
    case failed(String)
}

/// Hands the core's calls to the main actor through a stream, which keeps
/// them in order whichever thread the core calls from.
final class ListBridge: ListSink {
    private let events: AsyncStream<ListEvent>.Continuation

    private init(_ events: AsyncStream<ListEvent>.Continuation) {
        self.events = events
    }

    static func make() -> (AsyncStream<ListEvent>, ListBridge) {
        let (stream, continuation) = AsyncStream.makeStream(of: ListEvent.self)
        return (stream, ListBridge(continuation))
    }

    func setRows(rows: [ThreadRow], title: String, more: Bool) {
        events.yield(.setRows(rows, title: title, more: more))
    }
    func append(rows: [ThreadRow], more: Bool) { events.yield(.append(rows, more: more)) }
    func replace(rows: [ThreadRow]) { events.yield(.replace(rows)) }
    func dropRows(gone: [ThreadKey], next: ThreadKey?) { events.yield(.dropRows(gone, next: next)) }
    func loading() { events.yield(.loading) }
    func failed(reason: String) { events.yield(.failed(reason)) }
}

/// What the conversation sink heard.
enum ThreadEvent: Sendable {
    case whole(html: String, base: String, imagesAllowed: Bool)
    case patch([ArticlePatch])
    case attachments([AttachmentRow])
    case offerImages(ImageOffer?)
    case toast(String)
    case cleared
}

/// One conversation's sink. The model opens a new one for each thread it
/// shows, so a page that comes late reaches a stream nobody reads.
final class ThreadBridge: ThreadSink {
    private let events: AsyncStream<ThreadEvent>.Continuation

    private init(_ events: AsyncStream<ThreadEvent>.Continuation) {
        self.events = events
    }

    static func make() -> (AsyncStream<ThreadEvent>, ThreadBridge) {
        let (stream, continuation) = AsyncStream.makeStream(of: ThreadEvent.self)
        return (stream, ThreadBridge(continuation))
    }

    func whole(html: String, baseUrl: String, imagesAllowed: Bool) {
        events.yield(.whole(html: html, base: baseUrl, imagesAllowed: imagesAllowed))
    }
    func patch(articles: [ArticlePatch]) { events.yield(.patch(articles)) }
    func attachments(items: [AttachmentRow]) { events.yield(.attachments(items)) }
    func offerImages(offer: ImageOffer?) { events.yield(.offerImages(offer)) }
    func toast(text: String) { events.yield(.toast(text)) }
    func cleared() { events.yield(.cleared) }
}
