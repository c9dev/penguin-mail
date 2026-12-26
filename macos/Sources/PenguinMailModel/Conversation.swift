import Foundation
import Observation
import PenguinMailFFI
import UniformTypeIdentifiers

/// One conversation on screen: the main window's reading pane, or a
/// message window. It holds the core's handle for the thread shown, the
/// page the thread run sent and what sits around it. Each thread shown
/// gets a handle and a sink of its own, so a late answer for a thread that
/// left reaches a stream nobody reads.
@MainActor @Observable
public final class Conversation {
    /// The thread shown, or nil with nothing on screen.
    public private(set) var key: ThreadKey?
    public private(set) var page: PageState?
    public private(set) var patch: PatchState?
    public private(set) var attachments: [AttachmentRow] = []
    public private(set) var imageOffer: ImageOffer?
    /// The offer to remember the newest sender's pictures, made once the
    /// thread's were loaded for this once.
    public internal(set) var remember: RememberData?
    /// The invitation card above the page, while the message holds one.
    public internal(set) var invitation: InvitationCardData?
    /// What the engine said about the message being read: signed, sealed, or
    /// neither, for the card above the page.
    public internal(set) var seal: SealData?
    /// Whether the band above the message offers to leave its mailing list.
    public internal(set) var listBand = false
    /// The translation card above the page, while Rust offers one.
    public internal(set) var translation: TranslationCardData?
    /// What Never Translate said, while its Undo is on offer.
    public internal(set) var neverNote: NeverTranslated?
    /// One strip for each open task made from the conversation.
    public internal(set) var taskStrips: [TaskStripData] = []
    /// New Task, while its popover is up.
    public var newTask: NewTaskForm?
    @ObservationIgnored var taskTicket = 0
    /// Shows a task on the Tasks page. The host sets it.
    public var showTask: (Int64) -> Void = { _ in }
    /// The find bar over the page.
    public let find: FindModel
    /// Times an open, from the pick in the list to the page loaded, when
    /// the switch trace is on (`SwitchTrace`).
    @ObservationIgnored public let trace = SwitchTrace()
    /// How much larger or smaller than normal the page draws its text.
    public internal(set) var zoom: Double = 1
    /// Prints the page, once the web view is there to do it.
    public let printer = PagePrinter()
    /// The card above a queued message, while the conversation is one.
    public private(set) var queued: QueuedCardData?
    /// How the card is read; tests put their own here to hold an answer.
    @ObservationIgnored var cardReader: (@MainActor () async -> QueuedCardData?)?

    /// Reads the card again and keeps what Rust says, unless the thread
    /// changed meanwhile.
    public func refreshQueued() async {
        let card = await readQueuedCard()
        queued = card
    }

    /// The message of the conversation `thread` left the outbox, so its card
    /// goes. The card of a conversation opened meanwhile stays.
    func queuedLeft(_ thread: ThreadKey?) {
        if key == thread { queued = nil }
    }

    /// The senders of a conversation whose remote pictures the person is
    /// being asked about, while the question is up.
    public private(set) var imageQuestion: [String]?
    /// The sender's popover, while one is open.
    public private(set) var card: SenderCard?

    /// Opens the popover for the sender at `address`.
    public func openCard(_ address: String) async {
        closeCard()
        let ticket = cardTicket
        guard !address.isEmpty, let opened = await SenderCard.open(mail: mail, address: address) else { return }
        // The conversation moved on, or the popover was closed, while the
        // card opened: it belongs to nobody now.
        guard ticket == cardTicket else {
            opened.stop()
            return
        }
        opened.say = { [weak self] text in self?.say(text) }
        opened.write = { [weak self] address in
            self?.closeCard()
            self?.writeTo?(address)
        }
        opened.searchMail = searchMail.map { search in
            { [weak self] query in
                self?.closeCard()
                search(query)
            }
        }
        opened.showContact = showContact.map { show in
            { [weak self] address in
                self?.closeCard()
                show(address)
            }
        }
        card = opened
    }

    public func closeCard() {
        cardTicket += 1
        card?.stop()
        card = nil
    }
    @ObservationIgnored private var cardTicket = 0
    private var imageAnswer: CheckedContinuation<Bool, Never>?

    public var theme: ThemeKind = .light {
        didSet {
            guard theme != oldValue else { return }
            // A loose message is held by its handle alone, so the page is
            // drawn again in place rather than opened again.
            if isLoose {
                session?.handle.setTheme(theme: theme)
            } else if let key {
                show(key)
            }
        }
    }

    /// Where the conversation's words go: the toast of the window it is in.
    var say: (String) -> Void = { _ in }
    /// Says a line with Open Page for a page the person may finish on. A
    /// window with no button for its toast says the line alone.
    public var sayOpening: ((String, URL) -> Void)?

    /// Asks the person where to put a file, given its name, and answers
    /// the place they chose, or nil if they backed out. The host shows the
    /// panel; a view cannot name it.
    public var chooseFile: (String) async -> URL? = { _ in nil }

    /// Asks the person which folder Save All writes into, or nil when
    /// they back out. The host shows the panel.
    public var chooseFolder: () async -> URL? = { nil }

    /// Shows a file in Quick Look. The host calls `closed` once the panel
    /// is gone, which gives the scratch copy back to Rust.
    public var quickLook: (URL, @escaping @MainActor () -> Void) -> Void = { _, _ in }

    /// Opens a link or a file with the desktop. The host sets it.
    public var openLink: (URL) -> Void = { _ in }
    public var openFile: (URL) -> Void = { _ in }
    /// Opens a message attached to this one in a window of its own. The
    /// host sets it; Rust holds the message under the file's id until the
    /// window shows it.
    public var openMessage: (LooseFileData) -> Void = { _ in }
    /// Puts text on the clipboard. The host sets it.
    public var copyText: (String) -> Void = { _ in }

    /// What the sender's card does for the window it is in. A window that
    /// cannot do one leaves it nil and the card does not offer it.
    public var writeTo: ((String) -> Void)?
    public var searchMail: ((String) -> Void)?
    public var showContact: ((String) -> Void)?

    /// The question Unsubscribe put, while its sheet is up.
    public var unsubscribing: UnsubscribeQuestion?
    /// True from a yes to the sheet until Rust has answered it.
    public internal(set) var unsubscribeWorking = false
    /// The question before a No to a whole series goes out, while it is up.
    public var declining: DeclineAsk?
    /// The question about blocking the sender, while it is up.
    public var blocking: QuestionData?
    /// The mailbox the conversation was picked from, which blocking moves
    /// the mail out of. The host sets it.
    public var mailbox: () -> MailboxKey = { .unified(standard: .inbox) }
    /// What a mail action on the conversation came to: the host shows its
    /// words with the Undo, and steps past a conversation that left.
    public var acted: (ActOutcome) -> Void = { _ in }
    /// Gmail wants a permission before it goes on: the host asks.
    public var permissionAsked: (PermissionAskData) -> Void = { _ in }
    /// Rust put the Calendar on the event a card named: the host raises the
    /// main window and reads the switch again.
    public var calendarShown: () -> Void = {}

    /// The Undo a report offers, until it goes unused for a while.
    public internal(set) var cardUndo: CardUndo?
    /// The boarding pass sheet, while it is up.
    public var pass: PassSheetData?
    /// The calendars a booking can go on, while the person chooses.
    public var calendarChoice: CalendarChoice?

    /// How an answer to an invitation and a card's button are asked for;
    /// tests put their own here to hold an answer.
    @ObservationIgnored var answerer: (@MainActor (ThreadHandle, InvitationAnswerKind, Bool, String?) async throws -> InvitationAnswerOutcome)?
    @ObservationIgnored var leaver: (@MainActor (ThreadHandle, Bool) async throws -> UnsubscribeStep)?
    @ObservationIgnored var blocker: (@MainActor (ThreadHandle, MailboxKey) async throws -> BlockOutcome)?
    @ObservationIgnored var carder: (@MainActor (ThreadHandle, String) async throws -> CardAnswer)?
    @ObservationIgnored var shower: (@MainActor (ThreadHandle) async throws -> Bool)?
    @ObservationIgnored var accessor: (@MainActor (ThreadHandle) async throws -> PermissionAskData?)?

    /// Shows a message's source in a window of its own. The host sets it.
    public var showSource: (SourceData) -> Void = { _ in }

    /// How the source is asked for; tests put their own here to hold an
    /// answer.
    @ObservationIgnored var sourcer: (@MainActor (ThreadHandle, String?) async throws -> SourceData)?

    /// How a preview is asked for; tests put their own here to hold an
    /// answer.
    /// Asks Rust to stop offering a language. A test stands in to hold the
    /// answer.
    @ObservationIgnored var neverTranslator: (@MainActor (ThreadHandle, String) async throws -> NeverTranslated)?
    @ObservationIgnored var previewer: (@MainActor (ThreadHandle, String) async throws -> PreviewData)?

    let mail: PenguinMail
    private(set) var session: ThreadSession?
    private var serial = 0

    init(mail: PenguinMail) {
        self.mail = mail
        find = FindModel(mail: mail)
    }

    /// Whether the person is looking at this conversation: it is on screen
    /// in the window that has the keyboard. Rust posts no notification for
    /// mail in one being looked at.
    public var isViewed = false {
        didSet {
            guard isViewed != oldValue, let handle = session?.handle else { return }
            tellViewed(handle, isViewed)
        }
    }

    /// How Rust is told; tests put their own here to hear it.
    @ObservationIgnored var tellViewed: @MainActor (ThreadHandle, Bool) -> Void = {
        $0.setViewed(viewed: $1)
    }

    /// Shows the thread `key` names, in place of whatever was there.
    var currentHandle: ThreadHandle? { session?.handle }

    func show(_ key: ThreadKey) {
        let handle = begin(key)
        handle.show(key: key)
        Task { [weak self] in await self?.readTextSize() }
        Task { [weak self] in await self?.readTasks() }
    }

    /// The thread a loose message stands in as until Rust says its own: it
    /// names no stored thread, so nothing asks the store about it.
    static let looseKey = ThreadKey(account: 0, threadId: "loose:", messageId: nil)

    /// Whether what is shown is a loose message: a mail file or a message
    /// attached to another.
    public private(set) var isLoose = false
    /// The loose message's title and the line under it, once it is on
    /// screen.
    public private(set) var looseTitle: TitleData?
    private var awaitingLooseKey = false

    /// Shows the loose message `file` names, in place of whatever was
    /// there. Rust holds it under the id until this takes it; a second
    /// show of the same file finds nothing.
    func showLoose(_ file: LooseFileData) {
        let handle = begin(Self.looseKey)
        isLoose = true
        awaitingLooseKey = true
        let id = session?.id
        Task { [weak self] in
            do {
                try await handle.showLoose(id: file.id)
            } catch {
                // The conversation left, or the message was taken already.
                guard let self, self.session?.id == id else { return }
                self.say((error as? FfiError)?.reason ?? error.localizedDescription)
                return
            }
            await self?.readTextSize()
        }
    }

    /// Resets what the last thread left and opens a handle for `key`.
    private func begin(_ key: ThreadKey) -> ThreadHandle {
        closeCard()
        answerImages(false)
        self.key = key
        isLoose = false
        looseTitle = nil
        awaitingLooseKey = false
        page = nil
        patch = nil
        attachments = []
        imageOffer = nil
        remember = nil
        translation = nil
        cardUndo = nil
        unsubscribing = nil
        unsubscribeWorking = false
        blocking = nil
        declining = nil
        pass = nil
        calendarChoice = nil
        seal = nil
        listBand = false
        invitation = nil
        neverNote = nil
        taskStrips = []
        newTask = nil
        find.close()
        session?.end()
        let (events, sink) = ThreadBridge.make()
        serial += 1
        let id = serial
        let handle = mail.openThread(sink: sink, theme: theme)
        if isViewed { tellViewed(handle, true) }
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
        return handle
    }

    /// Takes the loose message's own key and title once its page is up:
    /// Reply and Forward name the thread by it.
    private func readLooseTitle() {
        guard awaitingLooseKey, let asked = session else { return }
        awaitingLooseKey = false
        let (id, handle) = (asked.id, asked.handle)
        Task { [weak self] in
            guard let titled = try? await handle.title(), let self, self.session?.id == id else {
                return
            }
            self.key = titled.key
            self.looseTitle = titled
        }
    }

    /// Shows nothing, and lets go of the thread's handle.
    func leave() {
        closeCard()
        answerImages(false)
        key = nil
        isLoose = false
        looseTitle = nil
        awaitingLooseKey = false
        page = nil
        patch = nil
        attachments = []
        imageOffer = nil
        remember = nil
        translation = nil
        cardUndo = nil
        unsubscribing = nil
        unsubscribeWorking = false
        pass = nil
        calendarChoice = nil
        seal = nil
        listBand = false
        invitation = nil
        neverNote = nil
        taskStrips = []
        newTask = nil
        find.close()
        session?.end()
        session = nil
    }

    func apply(_ event: ThreadEvent) {
        switch event {
        case .whole(let html, let base, let imagesAllowed):
            trace.note("Rust sent the whole page, \(html.utf8.count / 1024) KB")
            serial += 1
            page = PageState(id: serial, html: html, baseURL: base, blockRemote: !imagesAllowed)
            patch = nil
            readLooseTitle()
        case .patch(let articles):
            trace.note("Rust sent a patch of \(articles.count) articles")
            serial += 1
            patch = PatchState(id: serial, articles: articles)
        case .attachments(let items):
            attachments = items
        case .offerImages(let offer):
            imageOffer = offer
        case .remember(let offer):
            remember = offer
        case .translation(let card):
            translation = card
        case .listBand(let offered):
            listBand = offered
        case .seal(let said):
            seal = said
        case .invitation(let card):
            invitation = card
        case .toast(let text):
            say(text)
        case .cleared:
            page = nil
            patch = nil
            attachments = []
            imageOffer = nil
            remember = nil
        }
    }

    /// The web view finished loading the page Rust sent.
    public func pageLoaded() {
        trace.note("the web view loaded the page")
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

    /// Asks where to save an attachment, then saves it there.
    public func save(_ item: AttachmentRow) async {
        guard let url = await chooseFile(offeredFileName(name: item.filename)) else { return }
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
            say(fill(tr("Saved {file}"), ["file": name]))
        } catch {
            let reason = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
            say(fill(tr("Could not save {file}: {reason}"), ["file": name, "reason": reason]))
        }
    }

    /// Marks `url` as an attachment from email, as Mail does, and says
    /// whether the mark was kept.
    @discardableResult
    nonisolated public static func quarantine(_ url: URL) -> Bool {
        var values = URLResourceValues()
        values.quarantineProperties = [
            "LSQuarantineType": "LSQuarantineTypeEmailAttachment",
            "LSQuarantineAgentName": "Penguin Mail",
        ]
        var file = url
        return (try? file.setResourceValues(values)) != nil
    }

    /// Whether Quick Look may show the copy at `url`, which this marks as
    /// one that came by mail. Quick Look loads the page a link file such as
    /// a .webloc names, which would tell the sender the file was looked at.
    /// It loads the pictures an SVG file or a web archive names too, unless
    /// the copy carries the mark.
    nonisolated public static func mayQuickLook(_ url: URL) -> Bool {
        guard quarantine(url) else { return false }
        let type = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType
        guard let type, let link = UTType("public.stored-url") else { return true }
        return !type.conforms(to: link)
    }

    /// Opens or closes a message of the conversation, as its header does.
    public func toggle(message id: String) {
        session?.handle.toggle(messageId: id)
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

/// What the conversation sink heard.
enum ThreadEvent: Sendable {
    case whole(html: String, base: String, imagesAllowed: Bool)
    case patch([ArticlePatch])
    case attachments([AttachmentRow])
    case remember(RememberData?)
    case translation(TranslationCardData?)
    case seal(SealData?)
    case listBand(Bool)
    case invitation(InvitationCardData?)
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
    func offerRemember(offer: RememberData?) { events.yield(.remember(offer)) }
    func translation(card: TranslationCardData?) { events.yield(.translation(card)) }
    func seal(seal: SealData?) { events.yield(.seal(seal)) }
    func listBand(offered: Bool) { events.yield(.listBand(offered)) }
    func invitation(card: InvitationCardData?) { events.yield(.invitation(card)) }
    func toast(text: String) { events.yield(.toast(text)) }
    func cleared() { events.yield(.cleared) }
}
