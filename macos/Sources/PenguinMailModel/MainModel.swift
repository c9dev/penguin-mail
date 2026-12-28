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
    /// The menu bar's commands, which Rust words and keys.
    public let menu: MenuModel
    /// The assistant, which the toolbar, the View menu and Command-J show
    /// docked here or in a window of its own.
    public let assistant: AssistantModel
    /// Whether the search field has the focus: a letter key (Rust's Search)
    /// puts it there, and the window follows.
    public var searching = false
    /// Says how many unread messages All Inboxes holds, for the Dock badge.
    /// The host sets it.
    public var badge: (UInt32) -> Void = { _ in }
    /// Says the next event's card changed, for the menu bar icon. The host
    /// sets it.
    @ObservationIgnored public var nextEventChanged: () -> Void = {}
    /// Says the check for a newer release went on. The host sets it.
    @ObservationIgnored public var updateChanged: () -> Void = {}
    /// Tells the person of a release the daily check found, with a title and
    /// a line. The host sets it.
    @ObservationIgnored public var updateFound: (String, String) -> Void = { _, _ in }
    /// What the sidebar shows, as Rust words it: sections, rows, counts.
    public private(set) var sidebar: SidebarData?
    /// Accounts the person opened or closed in the sidebar; the others
    /// follow what Rust says.
    public var expanded: [Int64: Bool] = [:]
    @ObservationIgnored private var sidebarReading = false
    @ObservationIgnored private var sidebarAgain = false
    /// What asks the person to act over the mail list: an account that
    /// must sign in again or review a certificate.
    public private(set) var banners: [BannerRow] = []
    /// Whether the person has no account of any kind yet, so the window
    /// shows the welcome. Rust says; false until the sidebar was read once,
    /// so a start in progress never flashes it.
    public private(set) var needsWelcome = false
    /// A certificate an account waits on the person's review of, while the
    /// sheet shows.
    public var certificate: CertificateQuestion?
    /// Opens the Add Account sheet. The host sets it; the sidebar's button
    /// calls it.
    public var addAccount: () -> Void = {}
    /// How many times the sidebar was read from the core.
    public private(set) var sidebarReads = 0
    public private(set) var mailbox: MailboxKey?

    public private(set) var rows: [ThreadRow] = []
    public private(set) var listTitle = ""
    public private(set) var hasMore = false
    public private(set) var listState = ListState.idle
    /// What stands over the rows on screen: the subtitle, what an empty
    /// list says, whether the sort applies. Rust words it.
    public private(set) var header: ListHeader?

    /// The words in the toolbar's search field. Each change goes to the
    /// list, which searches as the app's other window does: after a pause
    /// in typing, as far as the servers from three letters on. Empty
    /// text puts the mailbox back.
    public var searchText = "" {
        didSet {
            guard searchText != oldValue else { return }
            // A search Rust ended itself has nothing to hear of the field
            // emptying: that would put the mailbox it started from back.
            if !endingSearch { list?.typed(text: searchText) }
            askForSuggestions()
        }
    }
    @ObservationIgnored private var endingSearch = false
    @ObservationIgnored private var suggestionTicket = 0

    /// What the search field offers under the words typed, from Rust.
    public private(set) var suggestions: [SuggestionData] = []
    /// How suggestions are asked for; tests put their own here to hold an
    /// answer.
    @ObservationIgnored var suggester: (@MainActor (String) async -> [SuggestionData])?

    public private(set) var selection: ThreadKey?
    /// Every row selected: the one shown, or several, whose page Rust words.
    public private(set) var selected: Set<ThreadKey> = []
    /// What the page for several selected rows says and its buttons do.
    public private(set) var selectionFacts: SelectionData?
    /// The quick conditions on the list, kept across mailboxes.
    public private(set) var filter = ListFilterData(unread: false, flagged: false, attachments: false)
    /// The conversation in the reading pane.
    public let conversation: Conversation
    /// What to say at the bottom of the window, once. A new line, or none,
    /// drops the Undo of the line before: an action that offers Undo sets
    /// its token after its line, and an older one left in place put its
    /// Undo beside a line from elsewhere.
    public private(set) var toast: String? { didSet { undoToken = nil; toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0
    /// The token that takes back the last action, while it can be.
    public internal(set) var undoToken: UInt64? { didSet { taskToken = nil } }
    /// The change of tasks the toast can take back, made by the assistant, a
    /// reply that went out or a ring in the calendar.
    public private(set) var taskToken: UInt64?
    /// Whether the toast carries Undo.
    public var toastCanUndo: Bool { undoToken != nil || taskToken != nil }

    /// Where a draft goes once Rust has made one. The host sets it to open
    /// the composer window.
    public var compose: (DraftData) -> Void = { _ in }
    /// Opens a draft that is the only copy of a message Rust took out of
    /// the outbox or the server: its composer starts unsaved, so closing it
    /// asks and quitting keeps it, as the GTK window's `open_unsent` does.
    public var reopen: (DraftData) -> Void = { _ in }

    /// Opens the conversation a key names in a window of its own, or
    /// brings forward the one it is already in. The host sets it.
    public var openWindow: (ThreadKey) -> Void = { _ in }

    public var page: PageState? { conversation.page }
    public var patch: PatchState? { conversation.patch }

    public var theme: ThemeKind {
        get { conversation.theme }
        set { conversation.theme = newValue }
    }

    /// Asks the person where to put a file; see `Conversation.chooseFile`.
    public var chooseFile: (String) async -> URL? {
        get { conversation.chooseFile }
        set { conversation.chooseFile = newValue }
    }

    let mail: PenguinMail
    /// How the list looks, as the person set it. Read at the start and when
    /// the list's settings change.
    public var listLook: ListLookData?
    /// The pull past the top of the list that checks for mail.
    @ObservationIgnored public private(set) lazy var pull = ListPull { [mail] in
        mail.checkMail(account: nil)
    }
    /// The pictures beside the rows.
    public var faces: Faces
    /// What each command says and whether it is on for the selection.
    public let commands: CommandStates
    /// The switch between Mail and the Calendar.
    public let spaces: Spaces
    /// The calendar page, opened with the window.
    public let calendar: CalendarModel
    /// The Contacts space, opened when it first shows.
    public let contacts: ContactsModel
    /// The Tasks page.
    public let tasks: TasksModel
    /// The conversations with a task still open, whose rows carry the mark.
    public internal(set) var taskThreads: Set<TaskThreadData> = []
    /// A task changed. The host sets it, for the message windows.
    @ObservationIgnored public var tasksChanged: () -> Void = {}
    /// The next event, under the mailboxes.
    public let next: NextEventModel
    /// The holiday dressing the window.
    public let season: SeasonModel
    /// What Rust tells the window of changes to events: the question, the
    /// Undo offer, a change the provider turned down.
    public let eventChanges: CalendarChanges
    /// The menus of the sidebar's rows and account headings.
    public let menus: SidebarMenus
    /// Making, renaming and deleting labels and folders.
    public let organize: Organize
    /// Customize Mailboxes, while its sheet is open.
    public private(set) var customizing: Customize?
    /// The smart mailbox editor, while its sheet is open.
    public private(set) var smartEditor: SmartEditor?
    /// Manage Folders, while its sheet is open.
    public private(set) var folders: ManageFolders?
    /// The question Rust put before a step nothing brings back, which the
    /// window shows until the person answers.
    public private(set) var question: QuestionData?
    /// Whether the person ticked the question's check box, such as Don't
    /// Ask Again for This Smart Mailbox.
    public var rememberAnswer = false
    /// Remind Me's sheet, while it is open, and the conversation it is for.
    public var reminding: RemindAsk?

    public struct RemindAsk: Identifiable {
        public let id = UUID()
        /// The row the menu was opened on; none for the selection.
        public let key: ThreadKey?

        public init(key: ThreadKey? = nil) {
            self.key = key
        }
    }

    /// The label or folder picker, while one is open.
    public private(set) var filing: LabelPickerModel?
    /// The picker open is the Tags one, which shows under the Tags button.
    public private(set) var filingTags = false
    /// A ticket for each opening, so a picker that comes after the person
    /// asked for another, or closed the window, is let go.
    @ObservationIgnored private var filingTicket = 0

    /// Opens the picker for `key`, or the selection: of labels or folders,
    /// or of an Outlook account's tags when `tags`. With `moving`, as Move
    /// to opens it, a label also takes the mail out of the mailbox shown.
    public func beginFiling(on key: ThreadKey? = nil, tags: Bool = false, moving: Bool = false) async {
        endFiling()
        filingTicket += 1
        let mine = filingTicket
        guard let from = mailbox else { return }
        let keys = targets(for: key)
        guard let opened = await LabelPickerModel.open(
            mail: mail, keys: keys, from: from, tags: tags, moving: moving) else { return }
        guard !closed, filingTicket == mine else {
            opened.stop()
            return
        }
        opened.report = { [weak self] outcome in
            guard let self else { return }
            if let text = outcome.toast { self.toast = text }
            self.undoToken = outcome.undo
            self.refreshCommands()
            // Rust says where to land when the mail left the list.
            if outcome.moveOn {
                if let next = outcome.next { self.select(thread: next, byReader: false) } else { self.deselect() }
            }
        }
        opened.finished = { [weak self] in self?.endFiling() }
        filingTags = tags
        filing = opened
        await opened.load()
    }

    /// Opens the Customize Mailboxes sheet.
    public func beginCustomize() async {
        customizing?.stop()
        let sheet = Customize(mail: mail)
        sheet.changed = { [weak self] in Task { await self?.refreshSidebar() } }
        customizing = sheet
        await sheet.load()
    }

    public func endCustomize() {
        customizing?.stop()
        customizing = nil
    }

    /// Opens the smart mailbox editor for `id`, or a new one.
    public func beginSmartEditor(id: String? = nil) async {
        smartEditor?.stop()
        smartEditor = nil
        guard let opened = await SmartEditor.open(mail: mail, id: id) else { return }
        guard !closed else {
            opened.stop()
            return
        }
        opened.saved = { [weak self] id in
            guard let self else { return }
            self.endSmartEditor()
            Task {
                await self.refreshSidebar()
                self.select(mailbox: .smart(id: id))
            }
        }
        smartEditor = opened
        await opened.load()
    }

    public func endSmartEditor() {
        smartEditor?.stop()
        smartEditor = nil
    }

    /// Opens Manage Folders for an IMAP account.
    public func beginManageFolders(account: Int64) async {
        folders?.stop()
        folders = nil
        let email = sidebar?.accounts.first { $0.heading.account == account }?.heading.title ?? ""
        guard let opened = await ManageFolders.open(mail: mail, account: account, email: email) else { return }
        guard !closed else {
            opened.stop()
            return
        }
        folders = opened
        await opened.load()
    }

    public func endManageFolders() {
        folders?.stop()
        folders = nil
    }

    /// Closes the picker.
    public func endFiling() {
        filingTicket += 1
        filing?.stop()
        filing = nil
    }

    /// Drops `keys`, dragged onto the sidebar row `target`, into that
    /// mailbox.
    public func drop(_ keys: [ThreadKey], on target: MailboxKey) async {
        guard !keys.isEmpty, let from = mailbox else { return }
        do {
            let outcome = try await mail.act(command: .moveTo(to: target), threads: keys, from: from)
            guard !closed else { return }
            if let text = outcome.toast { toast = text }
            undoToken = outcome.undo
            question = outcome.question
            refreshCommands()
            if outcome.moveOn, let selected = selection, keys.contains(selected) {
                if let next = outcome.next { select(thread: next, byReader: false) } else { deselect() }
            }
        } catch {
            guard !closed else { return }
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// The threads a drag of `key` carries: the selection when `key` is in
    /// it, else `key` alone.
    public func dragged(_ key: ThreadKey) -> [ThreadKey] {
        targets(for: key)
    }

    /// Opens Remind Me's sheet for `key`, or the selection.
    public func beginRemind(on key: ThreadKey? = nil) {
        reminding = RemindAsk(key: key)
    }

    /// Set once the window closes: an answer Rust gives after that changes
    /// nothing on screen.
    @ObservationIgnored private var closed = false
    @ObservationIgnored private var dayTask: Task<Void, Never>?
    @ObservationIgnored private var greetTask: Task<Void, Never>?
    /// The sidebar's naming and removal sheets.
    public let accountSheets: AccountSheets
    private var list: ListHandle?
    var categoryList: ListHandle? { list }
    var isClosed: Bool { closed }
    /// How Edit and Cancel Send reach Rust; tests put their own here to hold
    /// an answer.
    @ObservationIgnored var queuedEdit: (@MainActor (ThreadKey) async throws -> DraftData)?
    @ObservationIgnored var barTicket = 0
    /// How the bar is read; tests put their own here to hold an answer.
    @ObservationIgnored var barReader: (@MainActor () async -> CategoryBarData?)?
    /// The tabs over the inbox, or none where Rust shows no bar.
    public internal(set) var categoryBar: CategoryBarData?
    /// The warnings for accounts whose server is nearly full that show over
    /// the open mailbox. Rust chooses them, words them and remembers which
    /// the person closed.
    public internal(set) var storageBands: [StorageBandData] = []
    @ObservationIgnored var bandTicket = 0
    /// The line over All Inboxes while sent mail waits on a reply, as Rust
    /// words it; nil where it does not show.
    public internal(set) var followUpBanner: String?
    @ObservationIgnored var followUpTicket = 0
    /// How the bands are read; tests put their own here to hold an answer.
    @ObservationIgnored var bandReader: (@MainActor (MailboxKey) async -> [StorageBandData])?
    /// Gmail's wish for the settings permission, while the question shows.
    public internal(set) var permission: PermissionAsk?
    private var listTask: Task<Void, Never>?
    /// The mailboxes asked of the list that it has not taken up. While one
    /// is out, what the list says is still about a mailbox left behind.
    @ObservationIgnored private var mailboxesAsked = 0

    public init(mail: PenguinMail) {
        self.mail = mail
        menu = MenuModel(
            source: { mail.menuCommands() }, calendar: { mail.calendarCommands() },
            assistant: { mail.assistantMenu() }, textSize: { mail.textSizeCommands() },
            flagColors: { mail.flagColorCommands() }, mailboxKeys: { mail.mailboxKeys() })
        assistant = AssistantModel(mail: mail)
        accountSheets = AccountSheets(mail: mail)
        faces = Faces(mail: mail)
        commands = CommandStates(mail: mail)
        spaces = Spaces(mail: mail)
        calendar = CalendarModel(mail: mail)
        contacts = ContactsModel(mail: mail)
        tasks = TasksModel(mail: mail)
        eventChanges = CalendarChanges(mail: mail)
        next = NextEventModel(mail: mail)
        season = SeasonModel(mail: mail)
        menus = SidebarMenus(mail: mail)
        organize = Organize(mail: mail)
        conversation = Conversation(mail: mail)
        // Summarize and Explain read the conversation shown here.
        assistant.thread = { [weak self] in self?.conversation.currentHandle }
        assistant.analyzing = { [weak self] kind in
            guard let self else { return }
            Task { await self.assistant.analyze(kind) }
        }
        assistant.askedPermission = { [weak self] ask in
            self?.permission = PermissionAsk(
                account: ask.account, heading: ask.heading, body: ask.body, browser: ask.browser)
        }
        assistant.apiWasOff = { [weak self] service, url in
            guard let self else { return }
            let button = ToastButton(title: tr("Open Google Cloud")) { [weak self] in
                self?.calendar.openURL(url)
            }
            // Where the person is looking: the chat's own window when it is
            // detached, else the main window.
            if assistant.place == .detached {
                assistant.say(mail.apiOffLine(service: service), button: button)
            } else {
                say(mail.apiOffLine(service: service), button: button)
            }
        }
        assistant.showThread = { [weak self] key in
            guard let self else { return }
            Task {
                await self.spaces.show(.mail)
                self.reveal(thread: key)
            }
        }
        next.show = { [weak self] spot in await self?.showEvent(spot) }
        conversation.say = { [weak self] text in self?.toast = text }
        conversation.sayOpening = { [weak self] text, url in
            guard let self else { return }
            say(text, button: ToastButton(title: tr("Open Page")) { [weak self] in self?.conversation.openLink(url) })
        }
        conversation.mailbox = { [weak self] in self?.mailbox ?? .unified(standard: .inbox) }
        conversation.acted = { [weak self] outcome in
            guard let self else { return }
            if let text = outcome.toast { self.toast = text }
            self.undoToken = outcome.undo
            self.refreshCommands()
            if outcome.moveOn {
                if let next = outcome.next { self.select(thread: next, byReader: false) } else { self.deselect() }
            }
        }
        conversation.permissionAsked = { [weak self] ask in
            self?.permission = PermissionAsk(
                account: ask.account, heading: ask.heading, body: ask.body, browser: ask.browser)
        }
        calendar.say = { [weak self] text in self?.say(text) }
        calendar.openTask = { [weak self] id in Task { await self?.showTask(id) } }
        calendar.tickTask = { [mail] id in Task { _ = try? await mail.tickTask(id: id) } }
        conversation.writeTo = { [weak self] address in
            guard let self else { return }
            Task { await self.write(to: address, from: self.selection?.account) }
        }
        conversation.searchMail = { [weak self] query in
            guard let self else { return }
            Task {
                await self.spaces.show(.mail)
                self.searchText = query
                self.submitSearch()
            }
        }
        conversation.showContact = { [weak self] address in
            guard let self else { return }
            Task { await self.showContact(address) }
        }
        calendar.trace = spaces.trace
        contacts.trace = spaces.trace
        spaces.trace.context = { [weak self] in
            guard let self else { return "" }
            let blocks = calendar.page.map { $0.timed.count + $0.strip.count } ?? 0
            return "mail rows \(rows.count), calendar blocks \(blocks), contacts rows \(contacts.list?.rows.count ?? 0)"
        }
        contacts.openMail = { [weak self] key in
            guard let self else { return }
            Task {
                await self.spaces.show(.mail)
                self.reveal(thread: key)
            }
        }
        conversation.showTask = { [weak self] id in
            Task { await self?.showTask(id) }
        }
        tasks.openMail = { [weak self] key, reply in
            guard let self else { return }
            Task { await self.showMessage(of: key, reply: reply) }
        }
        contacts.searchMail = { [weak self] query in
            guard let self else { return }
            Task {
                await self.spaces.show(.mail)
                self.searchText = query
                self.submitSearch()
            }
        }
        contacts.write = { [weak self] account, address in
            guard let self else { return }
            Task { await self.write(to: address, from: account) }
        }
        // Command-Z on the calendar is the toast's Undo: Rust names the key,
        // the change it takes back is the one the offer holds.
        calendar.requested = { [weak self] key in
            if key == .undo { Task { await self?.eventChanges.undo() } }
        }
        eventChanges.say = { [weak self] text in self?.say(text) }
        // An Undo offer is the toast with its button, for the seconds Rust
        // gave it; the toast goes when the offer does.
        eventChanges.offered = { [weak self] offer in
            guard let self else { return }
            say(
                offer.line,
                button: ToastButton(title: tr("Undo")) { [weak self] in
                    Task { await self?.eventChanges.undo(offer.token) }
                })
        }
        eventChanges.ended = { [weak self] offer in
            guard let self, toast == offer.line else { return }
            dismissToast()
        }
        eventChanges.needsPermission = { [weak self] ask in
            self?.permission = PermissionAsk(
                account: ask.account, heading: ask.heading, body: ask.body, browser: ask.browser)
        }
        eventChanges.turnedDown = { [weak self] line, spot in
            guard let self else { return }
            guard let spot else { return say(line) }
            say(
                line,
                button: ToastButton(title: tr("Show Event")) { [weak self] in
                    Task { await self?.showEvent(spot) }
                })
        }
        eventChanges.apiOff = { [weak self] off in
            guard let self else { return }
            say(
                mail.apiOffLine(service: off.service),
                button: ToastButton(title: tr("Open Google Cloud")) { [weak self] in
                    self?.calendar.openURL(off.enableUrl)
                })
        }
        accountSheets.say = { [weak self] text in self?.say(text) }
        menus.say = { [weak self] text in self?.say(text) }
        organize.say = { [weak self] text in self?.say(text) }
        organize.changed = { [weak self] in Task { await self?.refreshSidebar() } }
        menus.organize = organize
        menus.sidebarTitle = { [weak self] key in self?.sidebarRow(key)?.title }
        menus.editSmart = { [weak self] id in Task { await self?.beginSmartEditor(id: id) } }
        menus.manageFolders = { [weak self] account in Task { await self?.beginManageFolders(account: account) } }
        menus.refresh = { [weak self] in Task { await self?.refreshSidebar() } }
        menus.report = { [weak self] outcome in
            guard let self else { return }
            if let text = outcome.toast { self.say(text) }
            self.undoToken = outcome.undo
        }
    }

    /// Opens the list, reads the sidebar and shows the unified Inbox.
    public func start() async {
        // A window opened again after it closed hears Rust again.
        closed = false
        eventChanges.start()
        next.start()
        Task { await next.refresh() }
        season.start()
        Task { await season.refresh() }
        menus.reopen()
        organize.reopen()
        if list == nil {
            let (events, sink) = ListBridge.make()
            list = mail.openList(sink: sink)
            mailboxesAsked = 0
            listTask = Task { [weak self] in
                for await event in events {
                    guard let self else { return }
                    self.apply(event)
                }
            }
            // A thread revealed before the start chose the mailbox and the
            // conversation; the new list hears both.
            if let mailbox {
                ask(for: mailbox)
                if let selection {
                    list?.selected(key: selection, byReader: false)
                    // A window opened again keeps its selection, and clicking
                    // the selected row opens nothing, so the pane shows it.
                    conversation.show(selection)
                }
            }
        }
        await readLook()
        await calendar.open()
        // Contacts opens with the window too: opening it on the first switch
        // put its read in the middle of the switch, as a second stall.
        await contacts.open()
        await tasks.open()
        await readTaskMarks()
        await readMessageActions()
        await spaces.refresh()
        if dayTask == nil {
            // "Yesterday" goes stale at midnight: Rust words the dates again.
            dayTask = Task { [weak self] in
                for await _ in NotificationCenter.default.notifications(named: .NSCalendarDayChanged) {
                    self?.list?.dayChanged()
                    self?.calendar.dayChanged()
                    await self?.season.refresh()
                    self?.greetSeason()
                }
            }
        }
        await refreshSidebar()
        if mailbox == nil {
            select(mailbox: .unified(standard: .inbox))
        }
        await sayBrokenSettings()
        greetSeason()
    }

    /// Says the greeting a holiday still owes, once the window has settled
    /// and nothing else is being said. Turn Off switches Seasonal Touches
    /// off. Rust counts the greeting as shown when it is asked for.
    func greetSeason(after wait: Duration = .milliseconds(900)) {
        greetTask?.cancel()
        greetTask = Task { [weak self] in
            repeat {
                try? await Task.sleep(for: wait)
                guard !Task.isCancelled, let self, !self.closed else { return }
            } while self?.toast != nil
            // Asking counts as saying it, and the welcome hides the toast.
            guard let self, !needsWelcome, let greeting = await season.greeting(), !closed else { return }
            say(
                greeting.line,
                button: ToastButton(title: greeting.button, holiday: greeting.holiday) { [weak self] in
                    self?.season.turnOff()
                })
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

    /// Shows the conversation a task came from, and starts a reply to it
    /// when asked.
    func showMessage(of key: ThreadKey, reply: Bool) async {
        await spaces.show(.mail)
        reveal(thread: key)
        if reply { await respond(.reply, to: key) }
    }

    /// Lets go of the core's handles. A window closing calls it.
    public func stop() {
        closed = true
        // Nobody is left to read how a message action went.
        mail.stopMessageActions()
        endFiling()
        organize.close()
        customizing?.stop()
        customizing = nil
        smartEditor?.stop()
        smartEditor = nil
        folders?.stop()
        folders = nil
        menus.close()
        eventChanges.stop()
        next.stop()
        season.stop()
        greetTask?.cancel()
        greetTask = nil
        calendar.close()
        contacts.close()
        tasks.close()
        listTask?.cancel()
        listTask = nil
        dayTask?.cancel()
        dayTask = nil
        conversation.leave()
        commands.close()
        list = nil
    }

    /// What the engine says. Accounts, their state, labels or counts changing send the
    /// sidebar back to the core; a write that failed, whether an action
    /// from this window or the engine's own, is said in Rust's words.
    public func engineChanged(_ event: EngineEvent) {
        switch event {
        case .accountsChanged:
            accountsChanged()
            Task { await refreshSidebar() }
            Task { await spaces.refresh() }
        case .spacesChanged:
            Task { await spaces.refresh() }
        case .countsStale, .labelsChanged:
            Task { await refreshSidebar() }
            Task { await refreshCategoryBar() }
        case .accountState:
            Task { await refreshSidebar() }
            Task { await refreshCategoryBar() }
            // The Calendar toggle waits for an account that has started and
            // offers a calendar. At first launch none has when the switch is
            // first read, so it is read again as each one comes up.
            Task { await spaces.refresh() }
        case .unreadChanged(let allInboxes):
            badge(allInboxes)
            Task { await spaces.refresh() }
        case .settingsChanged(let effects):
            apply(effects)
            settingsChanged(effects)
        case .tasksChanged:
            tasksMoved()
        case .tasksSaid(let line, let token):
            say(line)
            undoToken = nil
            taskToken = token
        case .storageChanged:
            storageChanged()
            Task { await refreshStorageBands() }
        case .contactsNeedPermission(let account):
            // Google withheld the permission to read this account's
            // contacts: Rust words the question, the window puts it.
            Task { await askForContactsPermission(account) }
        case .nextEventChanged:
            nextEventChanged()
            Task { await next.refresh() }
        case .writeFailed(let message):
            // The action did not happen, so there is nothing to take back.
            undoToken = nil
            toast = message
        case .updateChanged:
            updateChanged()
        case .updateFound(let title, let body):
            updateFound(title, body)
        case .notice(let line):
            // Nobody pressed anything, so there is nothing to take back.
            undoToken = nil
            say(line)
        case .rulesWouldReplace(let account, let heading, let body):
            // A second account's question waits behind the one on screen.
            replaceAsks.append(ReplaceAsk(account: account, heading: heading, body: body))
        case .toastChanged(let token, let line):
            // Quick actions of one kind share a toast, and an action that
            // changed fewer rows than it counted rewords it. Only the toast
            // now on screen is ours to change.
            guard token == undoToken else { break }
            toast = line
            // The same action's toast, reworded, keeps its Undo.
            if line != nil { undoToken = token }
        default:
            break
        }
    }

    /// Puts the question that grants an account the permission to read its
    /// contacts. Rust words it.
    func askForContactsPermission(_ account: Int64) async {
        guard let ask = try? await mail.contactsPermissionAsk(account: account), !isClosed else { return }
        permission = PermissionAsk(account: ask.account, heading: ask.heading, body: ask.body, browser: ask.browser)
    }

    /// A settings change brought in these effects, as the core carried
    /// them out. The host sets it, to restyle the app on a new theme.
    public var settingsChanged: ([EffectKind]) -> Void = { _ in }

    /// Reads how the list looks from the core.
    func readLook() async {
        if let look = try? await mail.listLook() { listLook = look }
    }

    /// Whether the rows have a column for faces: Show Avatars is on and
    /// some row has a picture to put in it.
    public var showsAvatarColumn: Bool {
        listLook?.showAvatars == true && faces.anyFound
    }

    /// The accounts, or how they are named or colored, changed. The host sets
    /// it, to bring an open Settings window up to date.
    public var accountsChanged: () -> Void = {}

    /// The server space of an account changed. The host sets it.
    public var storageChanged: () -> Void = {}

    /// The button on an account's banner: the way to sign in again, or the
    /// certificate to review.
    public func press(_ banner: BannerRow) {
        switch banner.fix {
        case .signInAgain: signInAgain(banner.account)
        case .reviewCertificate: Task { await reviewCertificate(account: banner.account) }
        }
    }

    /// Opens Add Shared Mailbox for a Microsoft 365 account. The host sets
    /// it.
    public var addSharedMailbox: (Int64) -> Void = { _ in }

    /// Opens Hide My Email, with an account chosen for new addresses when
    /// given. The host sets it.
    public var hideMyEmail: (Int64?) -> Void = { _ in }

    /// Opens Switch to JMAP for an account. The host sets it.
    public var switchToJmap: (Int64) -> Void = { _ in }

    /// Opens the way an account signs in again. The host sets it.
    public var signInAgain: (Int64) -> Void = { _ in }

    @ObservationIgnored private var reviewingCertificate = false

    /// Review Certificate on an account that waits on one. With none noted
    /// the account connects again, and its banner comes back if the server
    /// still shows a certificate.
    public func reviewCertificate(account: Int64) async {
        guard certificate == nil, !reviewingCertificate else { return }
        reviewingCertificate = true
        defer { reviewingCertificate = false }
        guard let review = try? await mail.certificateReview(account: account) else { return }
        certificate = CertificateQuestion(review: review) { [weak self] accept in
            self?.certificate = nil
            guard accept else { return }
            Task { [weak self] in
                guard let self else { return }
                do { try await mail.acceptCertificate(account: account, pin: review.pin) } catch {
                    toast = tr("Could not keep the certificate")
                }
            }
        }
    }

    /// Reads the sidebar. One read runs at a time: a call that comes while
    /// one is out asks for one more after it, however many come.
    public func refreshSidebar() async {
        if sidebarReading {
            sidebarAgain = true
            return
        }
        sidebarReading = true
        defer { sidebarReading = false }
        repeat {
            sidebarAgain = false
            do {
                async let found = mail.accounts()
                async let built = mail.sidebar(selected: mailbox)
                async let asked = mail.banners()
                async let welcome = mail.showsWelcome()
                let (accounts, sidebar, banners, shows) = try await (found, built, asked, welcome)
                guard !closed else { return }
                sidebarReads += 1
                if needsWelcome != shows { needsWelcome = shows }
                apply(accounts: accounts)
                if self.banners != banners { self.banners = banners }
                if self.sidebar != sidebar { self.sidebar = sidebar }
            } catch {
                // The core went away: the window is closing, and the sidebar
                // stays as it was.
                return
            }
        } while sidebarAgain
        // The banner counts Follow Up as the sidebar does, so it follows
        // the same reads. It goes on its own, so a caller that acts on the
        // new sidebar, such as a saved smart mailbox, does not wait on it.
        Task { await refreshFollowUpBanner() }
    }

    /// The sidebar's row for `key`, while it lists one.
    public func sidebarRow(_ key: MailboxKey) -> SidebarRowData? {
        let all = (sidebar?.sections.flatMap(\.rows) ?? []) + (sidebar?.accounts.flatMap(\.rows) ?? [])
        return all.first { $0.key == key }
    }

    /// The unread count Rust shows at the end of `key`'s row.
    public func unread(_ key: MailboxKey) -> Int {
        sidebarRow(key)?.count.flatMap { Int($0.shown) } ?? 0
    }

    /// Opens the mailbox a sidebar row names. A group of folders holds no
    /// mail, so choosing it opens nothing.
    public func select(row: SidebarRowData) {
        guard row.selectable else { return }
        select(mailbox: row.key)
    }

    /// Whether an account's rows show: what the person chose, else Rust's
    /// default.
    public func isExpanded(_ heading: AccountHeadingData) -> Bool {
        expanded[heading.account] ?? heading.expandedByDefault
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
        categoryBar = nil
        storageBands = []
        followUpBanner = nil
        // A mailbox chosen in the sidebar replaces the search: Rust ends
        // it before it shows the mailbox, and the field empties without
        // telling Rust again, which would put the old mailbox back.
        if mailbox?.isSearch == true || !searchText.isEmpty { list?.endSearch() }
        ask(for: key)
        Task { await refreshCategoryBar() }
        Task { await refreshStorageBands() }
        Task { await refreshFollowUpBanner() }
        endingSearch = true
        searchText = ""
        endingSearch = false
    }

    private func ask(for key: MailboxKey) {
        guard let list else { return }
        mailboxesAsked += 1
        list.show(mailbox: key)
    }

    /// Asks Rust what to offer under `searchText`. An answer for words
    /// since changed, or for a field emptied by a mailbox pick, is dropped.
    private func askForSuggestions() {
        suggestionTicket += 1
        let (mine, text) = (suggestionTicket, searchText)
        guard !text.isEmpty else {
            suggestions = []
            return
        }
        Task { [weak self] in
            guard let self else { return }
            let found: [SuggestionData]
            if let suggester {
                found = await suggester(text)
            } else {
                found = (try? await list?.suggestions(text: text)) ?? []
            }
            guard !isClosed, mine == suggestionTicket else { return }
            suggestions = found
        }
    }

    /// Return in the search field: searches for its words at once.
    public func submitSearch() {
        list?.search(text: searchText)
    }

    public func loadMore() {
        if hasMore { list?.more() }
    }

    public func reload() {
        list?.reload()
    }

    func apply(_ event: ListEvent) {
        if case .opening = event {
            mailboxesAsked -= 1
            return
        }
        guard mailboxesAsked == 0 else { return }
        switch event {
        case .opening:
            break
        case .setRows(let new, let title, let more):
            rows = new
            selected = selected.intersection(new.map(\.key))
            listTitle = title
            hasMore = more
            listState = .loaded
        case .append(let new, let more):
            let have = Set(rows.map(\.key))
            rows += new.filter { !have.contains($0.key) }
            hasMore = more
        case .replace(let new):
            conversation.trace.note("the list replaced its \(new.count) rows")
            rows = new
            selected = selected.intersection(new.map(\.key))
        case .dropRows(let gone, let next):
            let keys = Set(gone)
            rows.removeAll { keys.contains($0.key) }
            selected.subtract(keys)
            // The core chose where to land, from the reader's direction and
            // the settings.
            if let chosen = selection, keys.contains(chosen) {
                if let next { select(thread: next, byReader: false) } else { deselect() }
            }
        case .header(let next):
            header = next
            // The rows of a new list, or changed ones, may mark the selection
            // otherwise.
            refreshCommands()
        case .loading:
            listState = .loading
        case .emptied:
            season.emptied()
        case .failed(let reason):
            listState = .failed(reason)
        case .showing(let key):
            // A search started or ended. It leaves the conversation, as
            // the app's other window does, and actions name it as their
            // mailbox.
            // A mailbox the sidebar chose is already in place, and word of
            // one chosen before it comes too late to count.
            if key != mailbox, key.isSearch || mailbox?.isSearch == true {
                mailbox = key
                deselect()
            }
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
        conversation.trace.begin(
            from: selection?.threadId ?? "nothing", to: "\(key.threadId), list of \(rows.count) rows")
        selection = key
        selected = [key]
        selectionFacts = nil
        conversation.show(key)
        refreshCommands()
    }

    /// Lands on the row Rust chose after mail left the list, or on none.
    func step(to next: ThreadKey?) {
        if let next { select(thread: next, byReader: false) } else { deselect() }
    }

    private func deselect() {
        selection = nil
        selected = []
        selectionFacts = nil
        list?.selected(key: nil, byReader: false)
        conversation.leave()
        refreshCommands()
    }

    /// The rows the list has selected. One opens its conversation; several
    /// leave the reading pane to say how many, in Rust's words.
    public func select(many keys: Set<ThreadKey>) {
        switch keys.count {
        case 0: deselect()
        case 1: select(thread: keys.first)
        default:
            selection = nil
            selected = keys
            list?.selected(key: nil, byReader: false)
            conversation.leave()
            refreshCommands()
            let asked = keys
            Task { [weak self] in
                guard let handle = self?.list,
                    let facts = try? await handle.selection(keys: Array(asked))
                else { return }
                guard let self, self.selected == asked else { return }
                self.selectionFacts = facts
            }
        }
    }

    /// Asks Rust again what each command says for what is selected.
    func refreshCommands() {
        commands.refresh(keys: targets(for: nil), from: mailbox)
    }

    /// The rows an action on `key` reaches: the whole selection when `key`
    /// is among it, else `key` alone, as Mail's menus do.
    public func targets(for key: ThreadKey?) -> [ThreadKey] {
        guard let key = key ?? selection else { return rows.map(\.key).filter(selected.contains) }
        if selected.count > 1, selected.contains(key) {
            return rows.map(\.key).filter(selected.contains)
        }
        return [key]
    }

    /// Whether the rows an action on `key` reaches are flagged, and whether
    /// any is unread, which is what the flag and read entries say.
    public func flags(for key: ThreadKey?) -> (flagged: Bool, unread: Bool) {
        if let key, selected.count > 1, selected.contains(key), let facts = selectionFacts {
            return (facts.allFlagged, facts.anyUnread)
        }
        let row = (key ?? selection).flatMap(row)
        return (row?.flagged == true, row?.unread == true)
    }

    /// Whether any row is selected, so an action has something to act on.
    public var hasTarget: Bool { selection != nil || !selected.isEmpty }

    /// The quick conditions changed: the mailbox lists again with them.
    public func setFilter(_ next: ListFilterData) {
        filter = next
        list?.setFilter(filter: next)
    }

    /// The order changed: Rust saves it and lists the mailbox again in it.
    public func setSort(_ next: SortData) {
        listLook?.sort = next
        list?.setSort(sort: next)
    }

    /// Opens a conversation in a window of its own: `key`, or the one
    /// shown when there is no key. With neither, nothing opens.
    public func openInWindow(_ key: ThreadKey? = nil) {
        guard let key = key ?? selection else { return }
        openWindow(key)
    }

    /// The model of a window of its own for the conversation `key` names,
    /// opened from the mailbox shown. Its flag follows this window's row
    /// while the list holds one, its drafts go where this window's do even
    /// after it closes, and
    /// what it has to say once it closed comes here.
    public func messageModel(for key: ThreadKey) -> MessageModel {
        let row = rows.first { $0.key == key }
        let window = MessageModel(
            mail: mail, key: key, mailbox: mailbox ?? .unified(standard: .inbox), row: row)
        window.taskMenu = menu
        window.theme = theme
        // The closure itself, not this model: a message window outlives
        // the main window, and its replies still need somewhere to go.
        window.compose = compose
        window.reopen = reopen
        window.current = { [weak self] in self?.rows.first { $0.key == key } }
        // Summarize and Explain ask about this window's conversation, in
        // the chat the person has, which comes forward.
        window.analysisTitle = { [weak self] in self?.assistant.title(of: $0) }
        window.analyze = { [weak self, weak window] kind in
            guard let self, let window else { return }
            Task {
                await self.assistant.analyze(kind, of: window.conversation.currentHandle)
                self.assistantWanted()
            }
        }
        window.handOff = { [weak self] toast, undo in
            guard let self, let toast else { return }
            self.toast = toast
            self.undoToken = undo
        }
        return window
    }

    /// Brings the chat into view after a message window asked it something:
    /// the app raises its own window, or the main one.
    @ObservationIgnored public var assistantWanted: () -> Void = {}

    public func dismissToast() {
        toast = nil
        toastButton = nil
    }

    /// A button beside the toast's line, such as Show Rules.
    public private(set) var toastButton: ToastButton?

    public struct ToastButton {
        public let title: String
        /// The toast stays until it is pressed or closed, for news that
        /// holds until the person acts, such as a restart a new language
        /// waits for.
        public let lasting: Bool
        /// The holiday whose hatted mark stands before the line of a
        /// season's greeting.
        public let holiday: HolidayKind?
        public let action: () -> Void

        public init(
            title: String, lasting: Bool = false, holiday: HolidayKind? = nil,
            action: @escaping () -> Void
        ) {
            self.title = title
            self.lasting = lasting
            self.holiday = holiday
            self.action = action
        }
    }

    /// Quits and starts the app again. The host sets it.
    @ObservationIgnored public var restart: () -> Void = {}

    /// The questions before a rule change that waited takes the place of
    /// the person's own script, in Rust's words, one account each.
    public internal(set) var replaceAsks: [ReplaceAsk] = []

    /// The question on screen, the oldest asked.
    public var replaceAsk: ReplaceAsk? { replaceAsks.first }

    /// Answers `ask`, the question the person saw: Replace sends that
    /// account's waiting changes now, and a refusal comes back as a toast.
    /// The next question, if any, shows after.
    public func answerReplace(_ ask: ReplaceAsk, _ yes: Bool) async {
        guard let index = replaceAsks.firstIndex(where: { $0.id == ask.id }) else { return }
        replaceAsks.remove(at: index)
        guard yes, let refused = try? await mail.replaceWaitingRules(account: ask.account) else { return }
        if let line = refused.first { say(line) }
    }

    /// Says the preferences file could not be read, once, as the first
    /// window opens.
    func sayBrokenSettings() async {
        if let line = try? await mail.settingsNotice() { say(line) }
    }

    /// Says `text` with a button, which goes with the line.
    public func say(_ text: String, button: ToastButton) {
        toast = text
        toastButton = button
    }

    /// Whether Edit > Undo takes the last action back: Mail shows, or the
    /// toast that offers Undo is up. Over another space with no toast it
    /// would bring back mail the person cannot see.
    public var actionCanUndo: Bool { showsMail || (toast != nil && toastCanUndo) }

    /// Whether Edit > Undo takes a change of an event back: the calendar
    /// shows and an Undo offer is up.
    public var calendarCanUndo: Bool { spaces.shown == .calendar && eventChanges.canUndo }

    /// Whether Edit > Undo takes a contact change back: Contacts shows and
    /// its lane offers Undo.
    public var contactsCanUndo: Bool { spaces.shown == .contacts && contacts.canUndo }

    /// Whether Edit > Undo takes a change of a task back: Tasks shows and
    /// its lane offers Undo.
    public var tasksCanUndo: Bool { spaces.shown == .tasks && tasks.canUndo }

    /// Shows the calendar and opens the event `spot` names.
    public func showEvent(_ spot: EventSpotData) async {
        await spaces.show(.calendar)
        calendar.reveal(spot)
    }

    /// Opens the Rules of an account. The host sets it.
    public var showRules: (Int64) -> Void = { _ in }

    /// Opens the Rules of an account on a new rule based on a message. The
    /// host sets it.
    @ObservationIgnored var ruleFinder: (@MainActor ([ThreadKey]) async throws -> RuleFromData)?
    public var showRuleFrom: (Int64, ThreadKey) -> Void = { _, _ in }

    /// Opens Settings on an account's own section, where its signature and
    /// its other settings are. The host sets it.
    public var showAccount: (Int64) -> Void = { _ in }

    /// Opens Automatic Reply of an account. The host sets it.
    public var showAutoReply: (Int64) -> Void = { _ in }

    /// Says `text` at the bottom of the window, as an action's answer does.
    public func say(_ text: String) {
        toastButton = nil
        toast = text
    }

    /// Opens or closes a message of the conversation, as its header does.
    public func toggle(message id: String) {
        conversation.toggle(message: id)
    }

    // MARK: Actions

    /// Runs a mail command on the conversation `key` names, or the one
    /// shown, and steps on when Rust says the mail left the mailbox. A row
    /// other than the one shown, from its menu, leaves the reading pane as
    /// it is.
    public func perform(_ command: MailCommand, on key: ThreadKey? = nil) async {
        let targets = targets(for: key)
        guard let key = key ?? selection ?? targets.first, !targets.isEmpty, let from = mailbox else { return }
        do {
            let outcome = try await mail.act(command: command, threads: targets, from: from)
            // The window closed while Rust worked: the action stands, and
            // there is no screen left to tell.
            guard !closed else { return }
            if let kind = outcome.callOff { return await callOff(kind, targets) }
            if let text = outcome.toast { toast = text }
            undoToken = outcome.undo
            rememberAnswer = false
            question = outcome.question
            refreshCommands()
            // Rust says where to land. The reader may have moved on while it
            // worked, and then there is nothing to step past.
            if outcome.moveOn, selection == key {
                if let next = outcome.next { select(thread: next, byReader: false) } else { deselect() }
            }
        } catch {
            guard !closed else { return }
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// When a row's own button was last pressed. The second click of a
    /// double-click lands on the row that moved up into the pointer's
    /// place, so it counts for nothing.
    @ObservationIgnored private var lastRowPress: ContinuousClock.Instant?
    /// How close two clicks come to make a double-click. The window sets
    /// the system's.
    @ObservationIgnored public var doubleClickGap: Duration = .milliseconds(500)

    /// Presses the button the row `key` shows under the pointer: it acts on
    /// that row alone, whatever is selected, and leaves the selection as it
    /// is. Rust says whether the row offers the button here. Only the
    /// conversation open leaving the list moves the window on.
    public func pressRow(_ key: ThreadKey, _ button: RowButtonKind) async {
        let now = ContinuousClock.now
        if let last = lastRowPress, now - last < doubleClickGap { return }
        lastRowPress = now
        guard let from = mailbox else { return }
        // Several selected rows reach more than this one, so losing one of
        // them moves nothing on.
        let open = targets(for: nil) == [key]
        do {
            let outcome = try await mail.pressRow(key: key, button: button, open: open, from: from)
            guard !closed else { return }
            if let text = outcome.toast { toast = text }
            if outcome.undo != nil || outcome.toast != nil { undoToken = outcome.undo }
            rememberAnswer = false
            if let asked = outcome.question { question = asked }
            refreshCommands()
            if outcome.moveOn, selection == key {
                if let next = outcome.next { select(thread: next, byReader: false) } else { deselect() }
            }
        } catch {
            guard !closed else { return }
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// The person's answer to Rust's question. A yes goes on with the
    /// command, and the answer says how it came out.
    public func answer(_ yes: Bool) async {
        guard let asked = question else { return }
        question = nil
        let remember = rememberAnswer
        rememberAnswer = false
        let shown = selection
        do {
            let outcome = try await mail.answerRemembering(token: asked.token, yes: yes, remember: remember)
            guard !closed else { return }
            if let text = outcome.toast { toast = text }
            // A trash that waited on the question has its Undo, and steps
            // past the conversation, as any other.
            if let undo = outcome.undo { undoToken = undo }
            if outcome.moveOn, let shown, selection == shown {
                if let next = outcome.next { select(thread: next, byReader: false) } else { deselect() }
            }
        } catch {
            guard !closed else { return }
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// The times Remind Me offers, in Rust's words.
    public func remindPresets() -> [PresetData] {
        mail.remindPresets()
    }

    /// Sets the conversations aside until `date`.
    public func remind(at date: Date, on key: ThreadKey? = nil) async {
        let millis = Int64(date.timeIntervalSince1970 * 1000)
        await perform(.remind(at: millis), on: key)
    }

    public func undo() async {
        if let token = taskToken {
            taskToken = nil
            toast = nil
            _ = try? await mail.undoTasks(token: token)
            return
        }
        guard let token = undoToken else { return }
        undoToken = nil
        do {
            let said = try await mail.undo(token: token)
            guard !closed else { return }
            toast = said
        } catch {
            guard !closed else { return }
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// Edit > Undo and its key: takes back the newest change, whether a
    /// button here or the assistant made it, and then the ones before it.
    /// A toast's own button is `undo`.
    public func undoLast() async {
        if taskToken != nil { return await undo() }
        undoToken = nil
        do {
            let said = try await mail.undoNewest()
            guard !closed else { return }
            say(said)
        } catch {
            guard !closed else { return }
            say((error as? FfiError).flatMap(\.reason) ?? error.localizedDescription)
        }
    }

    /// The row of the conversation shown.
    public var selectedRow: ThreadRow? {
        selection.flatMap(row)
    }

    /// The row `key` names, while the list holds it.
    public func row(_ key: ThreadKey) -> ThreadRow? {
        rows.first { $0.key == key }
    }

    @ObservationIgnored private(set) lazy var replying = Replying(mail: mail)

    /// Answers the conversation `key` names, or the one shown.
    public func respond(_ kind: ReplyKindData, to key: ThreadKey? = nil) async {
        guard let key = key ?? selection else { return }
        do {
            guard let draft = try await replying.respond(kind, to: key, say: { [weak self] in self?.toast = $0 })
            else { return }
            compose(draft)
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// Whether the mailbox shown is a Drafts folder, where Return and the
    /// toolbar's Edit open the draft in its composer.
    public var showsDrafts: Bool {
        switch mailbox {
        case .unified(let standard)?, .standard(_, let standard)?: standard == .drafts
        default: false
        }
    }

    /// How a draft reaches Rust. A test holds an answer here.
    @ObservationIgnored var drafter: (@MainActor (ThreadKey) async throws -> EditedDraft)?

    /// Brings the composer window of this number forward. The host sets it.
    public var showComposer: (UInt64) -> Void = { _ in }

    /// How a draft that opened in a window that was gone is given back. A
    /// test watches it.
    @ObservationIgnored var giveBack: ((DraftData) async -> Void)?

    /// Opens the draft of the conversation `key` names, or the one shown, in
    /// its composer, as it was written, Bcc and all. A draft a composer has
    /// already brings that window forward.
    public func editDraft(_ key: ThreadKey? = nil) async {
        guard let key = key ?? selection else { return }
        do {
            let edited: EditedDraft
            if let drafter {
                edited = try await drafter(key)
            } else {
                edited = try await mail.editDraft(key: key)
            }
            let draft: DraftData
            switch edited {
            case .opened(let opened): draft = opened
            case .open(let composer):
                if !isClosed { showComposer(composer) }
                return
            case .loading: return
            }
            // A closed window opens nothing. Rust has already called a
            // server-held draft back, so it is handed back unchanged:
            // otherwise it would wait on this computer, closed, and no longer
            // go out on time.
            guard !isClosed else {
                if let giveBack {
                    await giveBack(draft)
                } else {
                    _ = try? await mail.holdUnchanged(draft: draft)
                    try? await mail.closeComposer(draft: draft)
                }
                return
            }
            compose(draft)
        } catch {
            guard !isClosed else { return }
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

    /// Shows Contacts on the person who holds `address`.
    public func showContact(_ address: String) async {
        await spaces.show(.contacts)
        await contacts.open()
        _ = await contacts.showContact(address)
    }

    /// A new message to `address`, from `account`, or from the one Rust
    /// chooses when none is given.
    public func write(to address: String, from account: Int64?) async {
        do {
            compose(try await mail.writeTo(account: account, address: address))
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
        case .unified, .vips, .vip, .flagColor, .outbox, .scheduled, .reminders, .followUp, .smart: nil
        case .standard(let account, _): account
        case .label(let account, _): account
        case .folder(let account, _): account
        case .search(_, let account): account
        }
    }

    /// Whether the key names a search rather than a mailbox.
    var isSearch: Bool {
        if case .search = self { true } else { false }
    }
}

extension FfiError {
    /// The sentence to show, for a failure that has one.
    public var reason: String? {
        switch self {
        case .Failed(let reason): reason
        default: nil
        }
    }
}

/// Fills `{name}` placeholders in a translated sentence.
public func fill(_ text: String, _ values: [String: String]) -> String {
    PenguinMailFFI.fill(text: text, pairs: values.map { Pair(name: $0.key, value: $0.value) })
}

// MARK: Sinks

/// What the list sink heard, in the order the core said it.
enum ListEvent: Sendable {
    case opening
    case setRows([ThreadRow], title: String, more: Bool)
    case append([ThreadRow], more: Bool)
    case replace([ThreadRow])
    case dropRows([ThreadKey], next: ThreadKey?)
    case header(ListHeader)
    case loading
    case emptied
    case failed(String)
    case showing(MailboxKey)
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

    func opening() { events.yield(.opening) }
    func setRows(rows: [ThreadRow], title: String, more: Bool) {
        events.yield(.setRows(rows, title: title, more: more))
    }
    func append(rows: [ThreadRow], more: Bool) { events.yield(.append(rows, more: more)) }
    func replace(rows: [ThreadRow]) { events.yield(.replace(rows)) }
    func dropRows(gone: [ThreadKey], next: ThreadKey?) { events.yield(.dropRows(gone, next: next)) }
    func header(header: ListHeader) { events.yield(.header(header)) }
    func loading() { events.yield(.loading) }
    func emptied() { events.yield(.emptied) }
    func failed(reason: String) { events.yield(.failed(reason)) }
    func showing(mailbox: MailboxKey) { events.yield(.showing(mailbox)) }
}

extension MainModel {
    /// What the window shows, for the assistant's tools to read as "on
    /// screen": the mailbox's title and account, the conversation open,
    /// and the rows selected.
    public var onScreen: OnScreenData {
        let account: Int64? =
            switch mailbox {
            case .standard(let account, _), .label(let account, _): account
            case .folder(let account, _): account
            default: nil
            }
        let open = selection.map { key in
            OpenConversationData(key: key, subject: row(key)?.subject ?? "")
        }
        let chosen = selected.sorted {
            ($0.account, $0.threadId, $0.messageId ?? "") < ($1.account, $1.threadId, $1.messageId ?? "")
        }
        return OnScreenData(mailbox: listTitle, account: account, open: open, selected: chosen)
    }
}
