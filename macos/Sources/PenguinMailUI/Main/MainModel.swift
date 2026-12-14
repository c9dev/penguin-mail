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
    /// Whether remote loads stay blocked: the page says in its own policy
    /// when the person has let pictures in.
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
    /// The message a reply answers: the newest of the conversation shown.
    public private(set) var newestMessage: String?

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
    /// The thread an action is moving on from, so the row leaving the list
    /// does not also decide where the selection goes.
    private var moving: ThreadKey?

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
        }
        await refreshSidebar()
        if mailbox == nil {
            select(mailbox: .unified(standard: .inbox))
        }
    }

    /// Lets go of the core's handles. A window closing calls it.
    public func stop() {
        listTask?.cancel()
        listTask = nil
        session?.end()
        session = nil
        list = nil
    }

    /// What the engine says. Accounts changing, or counts going stale,
    /// send the sidebar back to the core.
    public func engineChanged(_ event: EngineEvent) {
        switch event {
        case .accountsChanged, .countsStale:
            Task { await refreshSidebar() }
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
        case .dropRows(let gone):
            let keys = Set(gone)
            let next = selection.flatMap { chosen in
                keys.contains(chosen) && moving != chosen ? neighbor(of: chosen, leaving: keys) : nil
            }
            rows.removeAll { keys.contains($0.key) }
            if let chosen = selection, keys.contains(chosen), moving != chosen {
                if let next { select(thread: next) } else { deselect() }
            }
        case .loading:
            listState = .loading
        case .failed(let reason):
            listState = .failed(reason)
        }
    }

    /// The row to land on when `key` leaves: the one below it, else the
    /// one above, skipping others that are leaving too.
    private func neighbor(of key: ThreadKey, leaving: Set<ThreadKey> = []) -> ThreadKey? {
        guard let at = rows.firstIndex(where: { $0.key == key }) else { return nil }
        let after = rows[(at + 1)...].first { !leaving.contains($0.key) }
        let before = rows[..<at].last { !leaving.contains($0.key) }
        return (after ?? before)?.key
    }

    // MARK: The open conversation

    public func select(thread key: ThreadKey?) {
        guard let key else { return deselect() }
        guard key != selection else { return }
        show(key)
    }

    private func show(_ key: ThreadKey) {
        answerImages(false)
        selection = key
        page = nil
        patch = nil
        attachments = []
        imageOffer = nil
        newestMessage = key.messageId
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
        newestMessage = nil
        session?.end()
        session = nil
    }

    private func apply(_ event: ThreadEvent) {
        switch event {
        case .whole(let html, let base):
            serial += 1
            page = PageState(
                id: serial, html: html, baseURL: base,
                blockRemote: !html.contains(Reading.remoteAllowed))
            patch = nil
            newestMessage = Reading.newestMessage(in: html) ?? newestMessage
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

    /// Writes an attachment to the Downloads folder, under a name no file
    /// there has.
    public func saveAttachment(_ item: AttachmentRow) async {
        let manager = FileManager.default
        guard let folder = manager.urls(for: .downloadsDirectory, in: .userDomainMask).first else { return }
        let name = URL(fileURLWithPath: item.filename).lastPathComponent
        let base = URL(fileURLWithPath: name.isEmpty ? "attachment" : name)
        var target = folder.appendingPathComponent(base.lastPathComponent)
        var copy = 1
        while manager.fileExists(atPath: target.path) {
            copy += 1
            let stem = base.deletingPathExtension().lastPathComponent
            let tail = base.pathExtension.isEmpty ? "" : "." + base.pathExtension
            target = folder.appendingPathComponent("\(stem) \(copy)\(tail)")
        }
        await saveAttachment(item.id, to: target)
    }

    /// Writes an attachment to `url`.
    public func saveAttachment(_ id: String, to url: URL) async {
        guard let handle = session?.handle else { return }
        do {
            try await handle.saveAttachment(id: id, to: url.path)
            toast = fill(tr("Saved to {folder}"), ["folder": url.deletingLastPathComponent().lastPathComponent])
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    // MARK: Actions

    /// Runs a mail command on the conversation shown and steps on when Rust
    /// says the mail left the mailbox.
    public func perform(_ command: MailCommand) async {
        guard let key = selection, let from = mailbox else { return }
        let next = neighbor(of: key)
        moving = key
        defer { if moving == key { moving = nil } }
        do {
            let outcome = try await mail.act(command: command, threads: [key], from: from)
            if let text = outcome.toast { toast = text }
            undoToken = outcome.undo
            if outcome.moveOn, selection == key {
                if let next, rows.contains(where: { $0.key == next }) {
                    select(thread: next)
                } else {
                    deselect()
                }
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
        guard let key = selection, let message = newestMessage else { return }
        do {
            compose(try await mail.respond(kind: kind, to: key, messageId: message))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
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

/// Reads what the page itself says.
enum Reading {
    /// The policy the page carries once pictures are let in.
    static let remoteAllowed = "img-src data: mailrs-cid: https: http:"

    /// The id of the last message on the page: each one is an
    /// `<article class="message ..." id="m-{id}">` of the app's own making.
    static func newestMessage(in html: String) -> String? {
        let pattern = #"<article class="message[^"]*" id="m-([^"]*)">"#
        guard let regex = try? NSRegularExpression(pattern: pattern),
            let last = regex.matches(in: html, range: NSRange(html.startIndex..., in: html)).last,
            let range = Range(last.range(at: 1), in: html)
        else { return nil }
        return String(html[range])
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&#x27;", with: "'")
            .replacingOccurrences(of: "&#39;", with: "'")
            .replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&amp;", with: "&")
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
    case dropRows([ThreadKey])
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
    func dropRows(gone: [ThreadKey]) { events.yield(.dropRows(gone)) }
    func loading() { events.yield(.loading) }
    func failed(reason: String) { events.yield(.failed(reason)) }
}

/// What the conversation sink heard.
enum ThreadEvent: Sendable {
    case whole(html: String, base: String)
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

    func whole(html: String, baseUrl: String) { events.yield(.whole(html: html, base: baseUrl)) }
    func patch(articles: [ArticlePatch]) { events.yield(.patch(articles)) }
    func attachments(items: [AttachmentRow]) { events.yield(.attachments(items)) }
    func offerImages(offer: ImageOffer?) { events.yield(.offerImages(offer)) }
    func toast(text: String) { events.yield(.toast(text)) }
    func cleared() { events.yield(.cleared) }
}
