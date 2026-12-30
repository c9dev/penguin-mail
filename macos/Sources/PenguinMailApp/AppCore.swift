import AppKit
import Foundation
import Observation
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI

/// The mail core and what every window of the app shares: the main
/// window's model, the line about sent messages, and the drafts waiting for
/// a composer window. Swift owns the process; the core runs on a thread of
/// `ffi`'s own, opened before any window.
@MainActor @Observable
final class AppCore {
    let mail: PenguinMail
    /// The main window's model. One main window exists at a time, and the
    /// message windows lean on its list for their rows.
    let main: MainModel
    let sending: SendingModel
    /// The line and the Undo offer after a send, in a panel of their own,
    /// since a send can outlive every window.
    @ObservationIgnored let sendingPanel: SendingPanel
    /// The conversations that have a window of their own.
    let conversations = MessageWindows()
    /// The composer windows that are open.
    let composers = Composers()
    /// The Add Account sheet, while one is open. The sidebar's button, the
    /// menu and the welcome open this one sheet.
    private(set) var setup: AccountSetup?
    /// The Switch to JMAP sheet, while one is open.
    private(set) var switching: SwitchToJmap?
    /// The Hide My Email sheet, while one is open.
    private(set) var hiding: HideMyEmail?
    /// The Add Shared Mailbox sheet, while one is open.
    private(set) var sharing: SharedMailbox?
    /// The Settings window's side of the core, while the window is open.
    private(set) var settings: SettingsModel?
    /// What the About window says.
    let about: AboutModel
    /// The check for a newer release.
    let update: UpdateModel
    /// The icon in the menu bar.
    let menuBarIcon: MenuBarIconModel
    /// Start at Login.
    let login: LoginItemModel
    /// The main window waited at launch for `firstWindow`, since the icon in
    /// the menu bar is enough for a copy macOS started at login.
    let holdsFirstWindow: Bool
    /// The hidden web view Rust reads unsubscribe pages with.
    @ObservationIgnored private var unsubscribeHost: UnsubscribeWebHost?
    /// The Automatic Reply sheet, while one is open.
    private(set) var autoReplying: AutoReplyModel?
    /// Opens the Settings window. The window's view hands it over as it
    /// appears, since only a view can reach SwiftUI's open action.
    @ObservationIgnored var showSettings: () -> Void = {}
    /// What the window asked to open on, until the window has its model.
    @ObservationIgnored private var settingsFor: (SettingsModel.Pane, Int64?, ThreadKey?)?
    private var quitting = false
    /// A sheet whose open is waiting on the core holds its place here, so a
    /// second click while it waits opens nothing.
    @ObservationIgnored private var opening: Set<String> = []
    @ObservationIgnored private var settingsWanted = false
    /// The Dock menu's rows, as Rust last worded them. The Dock asks for the
    /// menu at once, so it gets these, and they are read again for the next
    /// time whenever the unread counts move.
    @ObservationIgnored private var dockRows: [DockRowData] = []
    @ObservationIgnored private var letters: LetterKeys?
    /// Picks on notifications, which Rust words and this app carries out.
    @ObservationIgnored let notices = NoticeResponses()
    @ObservationIgnored private var notifier: MacNotifier?
    @ObservationIgnored private var reminders: MacReminders?
    /// Follows the Mac's network for a real core. The demo ignores the
    /// network, so it has none.
    @ObservationIgnored private(set) var networkWatch: NetworkWatch?

    /// A draft that has a composer window coming, with whether it came
    /// back from Undo Send or a failed send, unsaved.
    struct Pending {
        var draft: DraftData
        var unsaved: Bool
        /// Why a message came back from a failed send, for its notices line.
        var problem: String?
    }

    /// Drafts waiting for their composer window, by `DraftData.composer`.
    @ObservationIgnored private(set) var pending: [UInt64: Pending] = [:]
    /// Opens a window by scene id. The windows' views hand it over as they
    /// appear, since only a view can reach SwiftUI's open action.
    @ObservationIgnored var showWindow: (_ id: String) -> Void = { _ in }
    @ObservationIgnored var showComposer: (UInt64) -> Void = { _ in }
    @ObservationIgnored var showConversation: (ThreadKey) -> Void = { _ in }
    @ObservationIgnored var showSourceWindow: (UInt64) -> Void = { _ in }
    @ObservationIgnored var showLooseWindow: (UInt64) -> Void = { _ in }
    @ObservationIgnored var showProblemWindow: (UInt64) -> Void = { _ in }
    @ObservationIgnored var showCalendarFileWindow: (UInt64) -> Void = { _ in }
    /// Work that wants a window before any view could hand over the open
    /// action, as a file the app was launched on. Run once one has.
    @ObservationIgnored private var waitingForWindows: [@MainActor () -> Void] = []
    @ObservationIgnored private var windowsAreReady = false
    /// Mail files read and waiting for their window, by the id Rust gave.
    @ObservationIgnored private(set) var looseFiles: [UInt64: LooseFileData] = [:]
    /// Files that would not open, waiting for their window.
    @ObservationIgnored private(set) var problems: [UInt64: FileProblem] = [:]
    @ObservationIgnored private var nextProblem: UInt64 = 0

    /// A calendar file that has a window open, or one coming: what Rust
    /// said the file looked like then, and the window's way to be raised.
    struct CalendarFileEntry {
        var stamp: FileStampData
        var model: CalendarFileModel
        var reveal: () -> Void = {}
    }

    /// The calendar files with a window, by the path Rust knows them by.
    @ObservationIgnored private(set) var calendarFiles: [String: CalendarFileEntry] = [:]
    /// Calendar files waiting for their window, by the id it opens with,
    /// with the key they are kept under.
    @ObservationIgnored private var waitingCalendarFiles: [UInt64: String] = [:]
    @ObservationIgnored private var nextCalendarFile: UInt64 = 0

    /// A file that would not open: its name and Rust's reason.
    struct FileProblem {
        var name: String
        var reason: String
    }
    /// Sources waiting for their window, by the id the window opens with.
    @ObservationIgnored private(set) var sources: [UInt64: SourceModel] = [:]
    @ObservationIgnored private var nextSource: UInt64 = 0

    private init(mail: PenguinMail, demo: Bool) {
        self.mail = mail
        menuBarIcon = MenuBarIconModel(mail: mail)
        update = UpdateModel(mail: mail)
        // The demo starts from fresh settings, which have the icon off.
        if demo, CommandLine.arguments.contains("--demo-menu-bar") { menuBarIcon.show(true) }
        holdsFirstWindow = menuBarIcon.shown
        login = LoginItem.model(demo: demo)
        main = MainModel(mail: mail)
        main.doubleClickGap = .milliseconds(Int(NSEvent.doubleClickInterval * 1000))
        about = AboutModel(mail: mail)
        sending = SendingModel(mail: mail)
        sendingPanel = SendingPanel(model: sending)
        main.assistantWanted = { [unowned self] in
            showWindow(main.assistant.place == .detached ? "assistant" : "main")
        }
        main.compose = { [unowned self] draft in openComposer(draft) }
        main.showComposer = { [unowned self] id in showComposer(id) }
        main.reopen = { [unowned self] draft in openComposer(draft, unsaved: true) }
        main.openWindow = { [unowned self] key in showConversation(key) }
        main.chooseFile = { name in await FilePanels.save(named: name) }
        Self.wireFiles(main.conversation, core: self)
        main.addAccount = { [unowned self] in addAccount() }
        main.addSharedMailbox = { [unowned self] owner in Task { await addSharedMailbox(owner: owner) } }
        main.hideMyEmail = { [unowned self] account in hideMyEmail(preselect: account) }
        main.switchToJmap = { [unowned self] account in Task { await switchToJmap(account: account) } }
        main.signInAgain = { [unowned self] account in Task { await signInAgain(account: account) } }
        main.showRules = { [unowned self] account in openSettings(.rules, account: account) }
        main.showRuleFrom = { [unowned self] account, message in openSettings(.rules, account: account, ruleFrom: message) }
        main.showAccount = { [unowned self] account in openSettings(.accounts, account: account) }
        main.assistant.openSettings = { [unowned self] in openSettings(.ai) }
        main.assistant.openLink = { NSWorkspace.shared.open($0) }
        main.assistant.copied = { text in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
        main.showAutoReply = { [unowned self] account in Task { await autoReply(account: account) } }
        main.restart = { Relaunch.now() }
        // The engine can speak after the app core went, so these hold it weakly.
        // The calendar's sidebar sends the person to what an account needs,
        // and to the mail a waiting card came in.
        let side = main.calendar.side!
        side.say = { [unowned self] line in main.say(line) }
        side.fix = { [unowned self] account, kind in
            switch kind {
            case .connect, .grantAccess:
                Task {
                    guard let how = try? await mail.grantAccessRoute(account: account) else { return }
                    grantAccess(account: account, how: how)
                }
            case .reviewCertificate: Task { await main.reviewCertificate(account: account) }
            case .signInAgain: Task { await signInAgain(account: account) }
            }
        }
        let openMail: (ThreadKey) -> Void = { [unowned self] key in
            Task {
                await main.spaces.show(.mail)
                main.reveal(thread: key)
            }
        }
        side.openMail = openMail
        main.calendar.openMail = openMail
        main.calendar.addCalendarAccount = { [unowned self] in addAccount(.byHand(.calendar)) }
        main.calendar.chooseAttachments = { await FilePanels.attach() }
        // A contact's site may be a plain http one; nothing else opens.
        main.contacts.openURL = { address in
            guard let url = URL(string: address), ["http", "https"].contains(url.scheme?.lowercased()) else { return }
            NSWorkspace.shared.open(url)
        }
        main.contacts.canOpenPhone = { NSWorkspace.shared.urlForApplication(toOpen: $0) != nil }
        main.contacts.openPhone = { [unowned self] url, failure in
            if !NSWorkspace.shared.open(url) { main.say(failure) }
        }
        // An address in an event opens in the browser, when it is a web one.
        main.calendar.openURL = { address in
            guard let url = URL(string: address), url.scheme?.lowercased() == "https" else { return }
            NSWorkspace.shared.open(url)
        }
        side.removeAccount = { [unowned self] account in
            Task { await main.accountSheets.beginRemove(account: account) }
        }
        main.accountsChanged = { [weak self] in
            self?.refreshMenuBarIcon()
            Task { await self?.settings?.accountsChanged() }
        }
        main.nextEventChanged = { [weak self] in self?.refreshMenuBarIcon() }
        main.updateChanged = { [weak self] in
            self?.refreshMenuBarIcon()
            Task { await self?.update.refresh() }
        }
        // New Task and the calendar's quick event are popovers with words in
        // them, which no window counts as a sheet.
        update.formOpen = { [weak self] in
            NSApp.windows.contains { $0.attachedSheet != nil } || self?.main.conversation.newTask != nil
                || self?.main.calendar.quick != nil
        }
        update.restartNow = { Relaunch.intoUpdate() }
        // Without a notification center the line in the main window does.
        main.updateFound = { [weak self] title, _ in self?.main.say(title) }
        main.storageChanged = { [weak self] in Task { await self?.settings?.accountsChanged() } }
        main.badge = { [weak self] count in
            Dock.badge(count)
            self?.refreshDock()
            self?.refreshMenuBarIcon()
        }
        main.tasksChanged = { [unowned self] in conversations.tasksChanged() }
        main.settingsChanged = { [unowned self] effects in
            if effects.contains(.theme) { Task { await applyAppearance() } }
            if effects.contains(.menuBarIcon) {
                refreshMenuBarIcon()
                Task { await settings?.load(.sync) }
            }
        }
        // A message Undo or a failure gave back is written again, unsaved.
        sending.reopen = { [unowned self] draft in openComposer(draft, unsaved: true) }
        sending.reopenFailed = { [unowned self] draft, reason in
            openComposer(draft, unsaved: true, problem: reason)
        }
        // A message the core wrote, as the assistant's drafts will be. One it
        // never saved is the only copy, so its composer starts unsaved.
        sending.compose = { [unowned self] draft in openComposer(draft, unsaved: draft.draftId == nil) }
    }

    /// Opens the store, the demo's when `demo` says so, and starts syncing.
    /// Throws when another copy of the app holds the folder.
    static func open(demo: Bool) throws -> AppCore {
        let relay = Relay()
        let mail = try PenguinMail.openOnOwnThread(demo: demo, listener: relay)
        let core = AppCore(mail: mail, demo: demo)
        if core.holdsFirstWindow {
            // macOS brings back the window of the last run before the app
            // can say it waits. Registered, the default lasts for this run.
            UserDefaults.standard.register(defaults: ["ApplePersistenceIgnoreState": true])
        }
        // Until this arrives the attachment rows keep their paperclips.
        mail.setScaler(scaler: ImageScaler())
        relay.model = core.main
        if !demo { core.networkWatch = NetworkWatch(mail: mail) }
        Task { await core.applyAppearance() }
        core.refreshDock()
        core.refreshMenuBarIcon()
        Task { await core.update.refresh() }
        core.wireNotices(center: SystemCenter.available ? SystemCenter() : nil)
        core.letters = LetterKeys(main: core.main)
        core.letters?.start()
        core.startUnsubscribeHost()
        return core
    }

    /// Gives Rust the hidden web view it reads unsubscribe pages with.
    /// Until Rust answers, a list whose way out is a page goes to the
    /// person's own browser.
    private func startUnsubscribeHost() {
        let host = UnsubscribeWebHost()
        unsubscribeHost = host
        let mail = mail
        Task { [weak host] in
            guard let page = try? await mail.setUnsubscribeHost(host: host ?? UnsubscribeWebHost()) else { return }
            host?.events = page
        }
    }

    /// Lets the core go. A message inside its Undo delay is sent first, or
    /// kept in the Outbox, as `ffi`'s owner does when it stops.
    func close() {
        letters?.stop()
        letters = nil
        sheetClosed()
        switchingClosed()
        hidingClosed()
        sharingClosed()
        settingsClosed()
        autoReplyClosed()
        networkWatch?.stop()
        networkWatch = nil
        unsubscribeHost?.stop()
        unsubscribeHost = nil
        main.stop()
        // The chat ends with the app: Rust denies what waits on a yes and
        // drops the turn without waiting on a model, and nothing it says
        // after this draws.
        main.assistant.close()
        sending.stop()
        mail.close()
    }

    /// Whether the contact form lets the main window go, or the app: Rust
    /// asks when it holds typing, over the form, wherever the window was.
    func mayLeaveContact() async -> Bool {
        guard main.contacts.holdsTyping else { return true }
        NSApp.activate()
        showWindow("main")
        await main.spaces.show(.contacts)
        return await main.contacts.mayLeaveForm()
    }

    /// Keeps what a quit would lose: every open composer's words, the open task's,
    /// then every message held for Undo Send. True when the app may go. False when it
    /// stays open, because a composer could not save or a message could be
    /// kept nowhere: the person sees it on screen. A second call while one
    /// runs answers False and leaves the first to finish.
    func prepareToQuit() async -> Bool {
        guard !quitting else { return false }
        quitting = true
        defer { quitting = false }
        let patience = Duration.seconds(Int64(quitPatienceSeconds()))
        // A person reading the question takes the time they need.
        guard await mayLeaveContact() else { return false }
        guard await composers.saveAll(patience: patience) else { return false }
        // The open task's text, saved as typed, and a step typed but not
        // entered. A store that does not answer holds the quit no longer
        // than a composer may.
        main.tasks.saveText()
        main.tasks.commitStep()
        _ = await Composers.race(patience: patience) { [tasks = main.tasks] in
            await tasks.settled()
            return true
        }
        do {
            switch try await mail.prepareToQuit() {
            case .ready:
                return true
            case .keptOpen:
                // The core handed the message back, and `sending` reopens
                // its composer with the reason.
                return false
            }
        } catch {
            // A core that is already closed has nothing left to keep.
            return true
        }
    }

    /// Opens the Add Account sheet, or leaves the one that is open.
    func addAccount(_ opening: AccountSetup.Opening = .pick) {
        guard setup == nil else { return }
        let model = AccountSetup(mail: mail)
        model.finished = { [unowned self] in sheetClosed() }
        model.openInbox = { [unowned self] _ in main.select(mailbox: .unified(standard: .inbox)) }
        // A sign-in page opens in the person's browser.
        model.openURL = { NSWorkspace.shared.open($0) }
        setup = model
        model.prepare(opening)
        Task { await model.load(opening) }
    }

    /// Grant Access: the calendar page for an account whose mail has a
    /// password of its own, and a new sign-in for any other.
    private func grantAccess(account: Int64, how: GrantData) {
        switch how {
        case .connectCalendar: addAccount(.consent(account: account))
        case .signInAgain: Task { await signInAgain(account: account) }
        }
    }

    /// Opens the way `account` signs in again: Rust says whether that is its
    /// own form, the browser or the setup of a Google project of its own.
    func signInAgain(account: Int64) async {
        guard setup == nil, let route = try? await mail.signInAgainRoute(account: account) else {
            return
        }
        let email = main.accounts.first { $0.id == account }?.email
        switch route {
        case .form:
            addAccount(.again(account: account))
        case .browser(let browser), .refused(let browser):
            addAccount(.browser(browser, address: email, again: account))
        case .ownProject(let address):
            addAccount(.ownProject(address: address, again: account))
        case .onlineAccounts:
            // No Online Accounts on a Mac: the route never comes.
            break
        }
        setup?.signedInAgain = { [unowned self] line in main.say(line) }
    }

    /// Opens Switch to JMAP for `account`, when a look found its session.
    func switchToJmap(account: Int64) async {
        guard switching == nil, opening.insert("switch").inserted else { return }
        defer { opening.remove("switch") }
        guard let sheet = await SwitchToJmap.open(mail: mail, account: account) else { return }
        sheet.openURL = { NSWorkspace.shared.open($0) }
        sheet.finished = { [unowned self] line, rulesOff in
            switchingClosed()
            // The line says how many rules the switch turned off, and
            // Show Rules goes to them.
            if rulesOff > 0 {
                main.say(
                    line,
                    button: .init(title: tr("Show Rules")) { [unowned self] in
                        openSettings(.rules, account: account)
                    })
            } else {
                main.say(line)
            }
        }
        switching = sheet
        await sheet.load()
    }

    /// Opens Hide My Email, with `preselect` chosen for new addresses.
    func hideMyEmail(preselect: Int64? = nil) {
        guard hiding == nil else { return }
        let sheet = HideMyEmail(mail: mail, preselect: preselect)
        sheet.copy = { text in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
        sheet.grant = { [unowned self] account, browser in
            // Each consent asks for every scope the app uses, so granting
            // is signing in again through the provider's own page.
            let email = main.accounts.first { $0.id == account }?.email
            hidingClosed()
            addAccount(.browser(browser, address: email, again: account))
        }
        hiding = sheet
        Task { await sheet.load() }
    }

    /// Opens Add Shared Mailbox for the Microsoft account `owner`.
    func addSharedMailbox(owner: Int64) async {
        guard sharing == nil, opening.insert("shared").inserted else { return }
        defer { opening.remove("shared") }
        guard let sheet = await SharedMailbox.open(mail: mail, owner: owner) else { return }
        sheet.openURL = { NSWorkspace.shared.open($0) }
        sheet.added = { [unowned self] in sharingClosed() }
        sharing = sheet
        await sheet.load()
    }

    /// Opens Settings on `pane`, and on `account`'s section when given.
    func openSettings(_ pane: SettingsModel.Pane, account: Int64? = nil, ruleFrom: ThreadKey? = nil) {
        if let settings {
            settings.selected = pane
            settings.selectedAccount = account
            if pane == .rules { Task { await settings.openRules(account, from: ruleFrom) } }
        } else {
            settingsFor = (pane, account, ruleFrom)
        }
        showSettings()
    }

    /// Opens Automatic Reply of `account`, or leaves the one that is open.
    func autoReply(account: Int64) async {
        guard autoReplying == nil, opening.insert("reply").inserted else { return }
        defer { opening.remove("reply") }
        guard let sheet = await AutoReplyModel.open(mail: mail, account: account) else { return }
        sheet.saved = { [unowned self] line in
            autoReplyClosed()
            main.say(line)
        }
        sheet.grant = { [unowned self] id in Task { await signInAgain(account: id) } }
        autoReplying = sheet
    }

    func autoReplyClosed() {
        autoReplying?.close()
        autoReplying = nil
    }

    /// The Settings window appeared: opens its side of the core. A window
    /// that closes before the core answers leaves nothing open.
    func settingsAppeared() async {
        // The window is here again even when an open from before it closed is
        // still answering: that answer is the one it shows.
        settingsWanted = true
        guard settings == nil, opening.insert("settings").inserted else { return }
        defer { opening.remove("settings") }
        let model = await SettingsModel.open(mail: mail)
        model?.login = login
        // The window went while the core was answering: nothing keeps it.
        guard settingsWanted else { return model?.close() ?? () }
        model?.say = { [unowned self] text in main.say(text) }
        model?.actions.shown = { [unowned self] in main.selection }
        // Open Folder shows the skills folder in Finder; Copy Settings puts
        // the text for another AI app on the pasteboard.
        model?.ai.outside.reveal = { NSWorkspace.shared.activateFileViewerSelecting([$0]) }
        model?.ai.outside.copy = { text in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
        model?.grant = { [unowned self] account, how in grantAccess(account: account, how: how) }
        settings = model
        if let (pane, account, ruleFrom) = settingsFor {
            settingsFor = nil
            model?.selected = pane
            model?.selectedAccount = account
            if pane == .rules { await model?.openRules(account, from: ruleFrom) }
        }
    }

    /// The Settings window went away.
    func settingsClosed() {
        settingsWanted = false
        settings?.close()
        settings = nil
    }

    /// Dresses the app in the style Settings chose: the system's, light or
    /// dark. Rust decides which; this only hands it to AppKit.
    func applyAppearance() async {
        guard let data = try? await mail.appearance() else { return }
        switch data.scheme {
        case .system: NSApp.appearance = nil
        case .light: NSApp.appearance = NSAppearance(named: .aqua)
        case .dark: NSApp.appearance = NSAppearance(named: .darkAqua)
        }
    }

    /// The Add Shared Mailbox sheet went away.
    func sharingClosed() {
        sharing?.close()
        sharing = nil
    }

    /// The Hide My Email sheet went away.
    func hidingClosed() {
        hiding?.close()
        hiding = nil
    }

    /// The Switch to JMAP sheet went away.
    func switchingClosed() {
        switching?.close()
        switching = nil
    }

    /// The sheet went away: closes its model and lets the next press open
    /// a new one.
    func sheetClosed() {
        setup?.close()
        setup = nil
    }

    /// Opens a composer window on `draft`.
    func openComposer(_ draft: DraftData, unsaved: Bool = false, problem: String? = nil) {
        pending[draft.composer] = Pending(draft: draft, unsaved: unsaved, problem: problem)
        showComposer(draft.composer)
    }

    /// Opens a window on a message's source.
    func openSource(_ data: SourceData) {
        nextSource += 1
        let model = SourceModel(data)
        model.chooseFile = { await FilePanels.save(named: $0) }
        sources[nextSource] = model
        showSourceWindow(nextSource)
    }

    /// Runs `job` now, or once a view has handed over the way to open
    /// windows.
    func whenWindowsAreReady(_ job: @escaping @MainActor () -> Void) {
        if windowsAreReady { job() } else { waitingForWindows.append(job) }
    }

    /// A view handed over the way to open windows: what waited can go.
    func windowsReady() {
        let first = !windowsAreReady
        windowsAreReady = true
        if first {
            startWindowCheck()
            startMenuBarCheck()
            startTour()
        }
        let waiting = waitingForWindows
        waitingForWindows = []
        for job in waiting { job() }
    }

    /// The demo started with `--demo-menu-bar` shows the icon, and says a few
    /// seconds later whether a main window opened too, which one started
    /// with `--background`, as if at login, must not do.
    private func startMenuBarCheck() {
        guard CommandLine.arguments.contains("--demo-menu-bar") else { return }
        Task {
            // The counts come with the first pass over the accounts.
            for _ in 0..<100 where menuBarIcon.menu?.unread != true { try? await Task.sleep(for: .milliseconds(200)) }
            try? await Task.sleep(for: .seconds(2))
            let open = NSApp.windows.contains { $0.isVisible && $0.frame.width > 400 }
            let rows = menuBarIcon.menu?.rows.map { $0.kind == .separator ? "-" : $0.title } ?? []
            let line = "penguin-mail: main window \(open ? "open" : "closed"), menu \(rows.joined(separator: " | "))\n"
            FileHandle.standardError.write(Data(line.utf8))
        }
    }

    /// Whether this run was asked for one of the checks, which open mail and
    /// record windows: only ever the demo's, never the person's own.
    static func demoAsks(for check: String, arguments: [String] = CommandLine.arguments) -> Bool {
        arguments.contains("--demo") && arguments.contains(check)
    }

    /// `scripts/check-macos-app.sh --start` starts the demo with
    /// `--demo-windows`: once the list has rows it opens a conversation, a
    /// composer and a problem window, and each says when it got its
    /// content (`sceneReady`). A window that stays empty fails the check.
    private func startWindowCheck() {
        guard Self.demoAsks(for: "--demo-windows") else { return }
        Task { [self] in
            for _ in 0..<150 where main.rows.isEmpty { try? await Task.sleep(for: .milliseconds(200)) }
            guard let row = main.rows.first else { return }
            showConversation(row.key)
            await main.newMessage()
            nextProblem += 1
            problems[nextProblem] = FileProblem(name: "check", reason: "check")
            showProblemWindow(nextProblem)
        }
    }

    /// `scripts/tour-macos-app.sh` starts the demo with `--demo-tour`: the
    /// app walks through its windows and spaces, saying on standard error
    /// which one it shows now ("penguin-mail: tour 3 settings"), and records
    /// its windows into the folder `PENGUIN_TOUR_OUT` names.
    private func startTour() {
        guard Self.demoAsks(for: "--demo-tour") else { return }
        Task { [self] in
            let folder = ProcessInfo.processInfo.environment["PENGUIN_TOUR_OUT"].map { URL(fileURLWithPath: $0) }
            // The pictures follow the system style unless asked: this is the
            // style Settings sets, so the system's own setting stays as it is.
            switch ProcessInfo.processInfo.environment["PENGUIN_TOUR_APPEARANCE"] {
            case "light": NSApp.appearance = NSAppearance(named: .aqua)
            case "dark": NSApp.appearance = NSAppearance(named: .darkAqua)
            default: break
            }
            @MainActor func step(_ number: Int, _ name: String) async {
                FileHandle.standardError.write(Data("penguin-mail: tour \(number) \(name)\n".utf8))
                // Let the window draw before it is recorded.
                try? await Task.sleep(for: .seconds(2))
                if let folder { WindowDump.write(step: "\(number)-\(name)", into: folder) }
                try? await Task.sleep(for: .seconds(1))
            }
            for _ in 0..<150 where main.rows.isEmpty { try? await Task.sleep(for: .milliseconds(200)) }
            guard let row = main.rows.first else { return }
            await step(1, "mail")
            main.select(thread: row.key)
            await step(2, "mail-with-a-conversation")
            await checkSidebar("mail", step: step)
            // PENGUIN_TOUR_FULLSCREEN=1 also records the main window in full
            // screen, where the title bar moves into a window of its own.
            if ProcessInfo.processInfo.environment["PENGUIN_TOUR_FULLSCREEN"] != nil,
                let window = tourMainWindow()
            {
                window.toggleFullScreen(nil)
                try? await Task.sleep(for: .seconds(3))
                await step(21, "mail-full-screen")
                window.toggleFullScreen(nil)
                try? await Task.sleep(for: .seconds(3))
            }
            showConversation(row.key)
            await step(3, "message-window")
            await main.newMessage()
            await step(4, "composer")
            showSettings()
            await step(5, "settings")
            showWindow("about")
            await step(6, "about")
            showWindow("assistant")
            await step(7, "assistant")
            await main.spaces.show(.calendar)
            await step(8, "calendar")
            checkHoursScrolled()
            await checkSidebar("calendar", step: step)
            FileHandle.standardError.write(Data("penguin-mail: tour showing contacts\n".utf8))
            await main.spaces.show(.contacts)
            await step(9, "contacts")
            await checkSidebar("contacts", step: step)
            await main.spaces.show(.tasks)
            if let first = main.tasks.page?.rows.dropFirst().first { main.tasks.open(first.id) }
            await step(11, "tasks")
            await checkSidebar("tasks", step: step)
            await main.spaces.show(.mail)
            await main.respond(.reply)
            await step(10, "reply")
            // Rounds of every switch between the spaces: for timing them
            // (PENGUIN_TRACE_SWITCH), and because AppKit has thrown while
            // SwiftUI changed the toolbar on the way from the Calendar to
            // Contacts, which one switch per tour seldom shows.
            let rounds = Int(ProcessInfo.processInfo.environment["PENGUIN_TOUR_ROUNDS"] ?? "") ?? 0
            for round in 0..<max(rounds, 0) {
                FileHandle.standardError.write(Data("penguin-mail: tour round \(round + 1)\n".utf8))
                for space in [SpaceKind.calendar, .contacts, .tasks, .calendar, .mail, .contacts, .mail, .tasks, .mail] {
                    await main.spaces.show(space)
                    try? await Task.sleep(for: .milliseconds(1500))
                }
            }
            // PENGUIN_TOUR_OPENS=N goes N times between the longest
            // conversation in the list and the next row, for timing an open
            // with PENGUIN_TRACE_SWITCH (and MAILRS_DEMO_BULK for a long
            // conversation and a mailbox of a real size).
            let opens = Int(ProcessInfo.processInfo.environment["PENGUIN_TOUR_OPENS"] ?? "") ?? 0
            if opens > 0 {
                await main.spaces.show(.mail)
                try? await Task.sleep(for: .seconds(2))
                let rows = main.rows
                if let long = rows.max(by: { $0.count < $1.count }) {
                    let others = rows.filter { $0.key != long.key }
                    for round in 0..<opens {
                        FileHandle.standardError.write(Data("penguin-mail: tour open \(round + 1)\n".utf8))
                        main.select(thread: long.key)
                        try? await Task.sleep(for: .seconds(3))
                        if !others.isEmpty { main.select(thread: others[round % others.count].key) }
                        try? await Task.sleep(for: .seconds(3))
                    }
                }
            }
            // The trace writes a switch when the next one starts, or four
            // seconds after it.
            if rounds > 0 || opens > 0 { try? await Task.sleep(for: .seconds(5)) }
            FileHandle.standardError.write(Data("penguin-mail: tour done\n".utf8))
        }
    }

    /// The main window, brought to the front: the tour runs beside other
    /// apps, so the app may not be active and have no key window.
    private func tourMainWindow() -> NSWindow? {
        let window = NSApp.windows.first { window in
            window.isVisible && TourChecks.sidebarButton(in: window) != nil
        } ?? NSApp.keyWindow ?? NSApp.mainWindow
        window?.makeKeyAndOrderFront(nil)
        return window
    }

    /// Rust asks the hours to open at the week's first events. Hours left
    /// at midnight when it asked for later show a screen of empty night.
    /// The demo puts its next event a few minutes after now, so a tour run
    /// after midnight is asked for the small hours and stays at the top.
    private func checkHoursScrolled() {
        guard let window = tourMainWindow(), let hours = TourChecks.deepestScroll(in: window) else {
            return TourChecks.problem("calendar: found no hours to scroll")
        }
        let asked = main.calendar.scroll?.hour ?? 0
        TourChecks.note(
            "calendar: hours \(Int(hours.height)) pt tall, scrolled to \(Int(hours.offset)) pt for hour \(asked)")
        if asked >= 1, hours.offset < 1 {
            TourChecks.problem("calendar: the hours stayed at midnight, not at hour \(Int(asked))")
        }
    }

    /// Clicks the main window's sidebar button twice, as a person would,
    /// and says what did not happen: the sidebar folding away, or coming
    /// back. A title bar button something else covers is a problem in
    /// either state.
    private func checkSidebar(_ space: String, step: @MainActor (Int, String) async -> Void) async {
        guard let window = tourMainWindow() else { return TourChecks.problem("\(space): no main window") }
        try? await Task.sleep(for: .milliseconds(500))
        TourChecks.checkTitlebar(of: window, step: space)
        guard let button = TourChecks.sidebarButton(in: window) else {
            return TourChecks.problem("\(space): the title bar has no sidebar button")
        }
        let before = TourChecks.sidebarWidth(in: window) ?? 0
        let text = await TourChecks.pageText(in: window)
        TourChecks.click(button)
        try? await Task.sleep(for: .milliseconds(1500))
        let folded = TourChecks.sidebarWidth(in: window) ?? 0
        TourChecks.note("\(space): sidebar \(Int(before)) pt, after a click \(Int(folded)) pt")
        if folded > 1 { TourChecks.problem("\(space): the sidebar button did not fold the sidebar away") }
        await step(30, "\(space)-sidebar-folded")
        TourChecks.checkTitlebar(of: window, step: "\(space) with the sidebar folded")
        guard let again = TourChecks.sidebarButton(in: window) else {
            return TourChecks.problem("\(space): with the sidebar folded, the title bar has no sidebar button")
        }
        TourChecks.click(again)
        try? await Task.sleep(for: .milliseconds(1500))
        let back = TourChecks.sidebarWidth(in: window) ?? 0
        TourChecks.note("\(space): after a second click \(Int(back)) pt")
        if back < 100 { TourChecks.problem("\(space): the sidebar button did not bring the sidebar back") }
        // A page on screen before the sidebar moved is still there after.
        if let text, text > 0 {
            let after = await TourChecks.pageText(in: window) ?? 0
            TourChecks.note("\(space): page text \(text) characters, after the sidebar round \(after)")
            if after == 0 { TourChecks.problem("\(space): the page went empty when the sidebar folded and came back") }
        }
        await step(31, "\(space)-sidebar-back")
    }

    /// A window got its content. Said on standard error for the window
    /// check only.
    func sceneReady(_ kind: String) {
        guard CommandLine.arguments.contains("--demo-windows") else { return }
        FileHandle.standardError.write(Data("penguin-mail: window ready \(kind)\n".utf8))
    }

    /// Opens the mail file at `url` in a window of its own, or a window
    /// that says why it will not open.
    func openMailFile(_ url: URL) async {
        do {
            let file = try await mail.readMailFile(path: url.path)
            whenWindowsAreReady { [self] in openLoose(file) }
        } catch {
            let reason = (error as? FfiError)?.reason ?? error.localizedDescription
            whenWindowsAreReady { [self] in
                nextProblem += 1
                problems[nextProblem] = FileProblem(name: url.lastPathComponent, reason: reason)
                showProblemWindow(nextProblem)
            }
        }
    }

    /// Opens the calendar file at `url` in a window of its own. A file
    /// already open and unchanged is brought forward; a changed one gets a
    /// fresh window in place of the old, since Add in the mail window
    /// rewrites files by title.
    func openCalendarFile(_ url: URL) {
        whenWindowsAreReady { [self] in
            let first = calendarFilePlan(path: url.path, held: nil)
            let key = first.path
            let held = calendarFiles[key]
            let plan = held.map { calendarFilePlan(path: url.path, held: $0.stamp) } ?? first
            switch plan.reopen {
            case .raise:
                held?.reveal()
                return
            case .replace:
                held?.model.closeWindow()
            case .fresh:
                break
            }
            let model = CalendarFileModel(mail: mail, url: URL(fileURLWithPath: key))
            model.showCalendar = { [unowned self] in
                showWindow("main")
                NSApp.activate()
                Task { await main.spaces.refresh() }
            }
            calendarFiles[key] = CalendarFileEntry(stamp: plan.stamp, model: model)
            nextCalendarFile += 1
            waitingCalendarFiles[nextCalendarFile] = key
            showCalendarFileWindow(nextCalendarFile)
        }
    }

    /// Hands a calendar file's window its model, once.
    func take(calendarFile id: UInt64) -> (key: String, model: CalendarFileModel)? {
        guard let key = waitingCalendarFiles.removeValue(forKey: id),
            let entry = calendarFiles[key]
        else { return nil }
        return (key, entry.model)
    }

    /// The window of a calendar file is up: this is how to bring it forward.
    func calendarFile(_ key: String, model: CalendarFileModel, reveal: @escaping () -> Void) {
        guard calendarFiles[key]?.model === model else { return }
        calendarFiles[key]?.reveal = reveal
    }

    /// A calendar file's window closed. A newer window for the same file
    /// is not forgotten with it.
    func calendarFileClosed(_ key: String, model: CalendarFileModel) {
        if calendarFiles[key]?.model === model { calendarFiles[key] = nil }
    }

    /// Opens a window on a message Rust holds, a file's or an attachment's.
    func openLoose(_ file: LooseFileData) {
        looseFiles[file.id] = file
        showLooseWindow(file.id)
    }

    /// Hands a message window its message, once, with the model that
    /// shows it.
    func take(loose id: UInt64) -> LooseModel? {
        guard let file = looseFiles.removeValue(forKey: id) else { return nil }
        let model = LooseModel(mail: mail, file: file)
        model.compose = { [unowned self] draft in openComposer(draft) }
        model.chooseFile = { await FilePanels.save(named: $0) }
        Self.wireFiles(model.conversation, core: self)
        return model
    }

    /// Hands a problem window what it says, once.
    func take(problem id: UInt64) -> FileProblem? {
        problems.removeValue(forKey: id)
    }

    /// Hands a source window its model, once.
    func take(source id: UInt64) -> SourceModel? {
        sources.removeValue(forKey: id)
    }

    /// Hands a composer window its draft, once.
    func take(composer id: UInt64) -> Pending? {
        pending.removeValue(forKey: id)
    }

    /// The model of the window for `key`'s conversation. It keeps the
    /// mailbox and the replies of the main model it came from.
    func conversation(_ key: ThreadKey) -> MessageModel {
        let model = conversations.open(key) { main.messageModel(for: $0) }.model
        model.compose = main.compose
        Self.wireFiles(model.conversation, core: self)
        return model
    }

    /// Gives a conversation the panels its attachments use: Quick Look and
    /// the folder chooser for Save All.
    private static func wireFiles(_ conversation: Conversation, core: AppCore) {
        conversation.chooseFolder = { await FilePanels.chooseFolder() }
        conversation.showSource = { [weak core] data in core?.openSource(data) }
        conversation.quickLook = { url, closed in QuickLook.shared.show(url, closed: closed) }
        conversation.openLink = { url in NSWorkspace.shared.open(url) }
        // A card's Show in Calendar raises the main window, whichever window
        // the conversation is in, and reads the switch again.
        conversation.calendarShown = { [weak core] in
            guard let core else { return }
            core.showWindow("main")
            NSApp.activate()
            Task { await core.main.spaces.refresh() }
        }
        // Show Task on a strip does the same.
        conversation.showTask = { [weak core] id in
            guard let core else { return }
            core.showWindow("main")
            NSApp.activate()
            Task { await core.main.showTask(id) }
        }
        conversation.openFile = { url in NSWorkspace.shared.open(url) }
        conversation.openMessage = { [weak core] file in core?.openLoose(file) }
        conversation.copyText = { text in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
    }

    /// Hands Rust the notification center, and carries out what a pick on a
    /// notification asks. With no center, as in a command-line process,
    /// nothing is posted.
    func wireNotices(center: NoticeCenter?) {
        notices.choose = { [mail] id, button in
            (try? await mail.notificationChosen(id: id, button: button)) ?? .done
        }
        notices.reveal = { [weak self] key in
            self?.showWindow("main")
            NSApp.activate()
            // Calendar or Contacts may be what the window shows.
            await self?.main.spaces.show(.mail)
            self?.main.reveal(thread: key)
        }
        notices.reply = { [weak self] key in await self?.main.respond(.reply, to: key) }
        notices.copy = { code in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(code, forType: .string)
        }
        notices.chooseReminder = { [mail] target, button in
            (try? await mail.reminderChosen(target: target, button: button)) ?? .done
        }
        notices.showEvent = { [weak self] spot in
            self?.showWindow("main")
            NSApp.activate()
            await self?.main.showEvent(spot)
        }
        notices.showTask = { [weak self] id in
            self?.showWindow("main")
            NSApp.activate()
            await self?.main.showTask(id)
        }
        notices.open = { NSWorkspace.shared.open($0) }
        notices.showUpdate = { [weak self] in self?.showAbout() }
        guard let center else { return }
        // Mail and reminders go through one center and one authorization.
        let desk = NoticeDesk(center: center)
        let notifier = MacNotifier(center: center, desk: desk)
        self.notifier = notifier
        let reminders = MacReminders(desk: desk) { [mail] id, taken in
            mail.reminderPosted(id: id, accepted: taken)
        }
        self.reminders = reminders
        main.updateFound = { [weak self] title, body in
            Task {
                if await UpdateNotice.post(title: title, body: body, on: desk) { return }
                self?.main.say(title)
            }
        }
        Task {
            try? await mail.setNotifier(notifier: notifier)
            await mail.setReminderPoster(poster: reminders)
        }
    }

    /// The next step of an update, from a menu: the About window says what
    /// comes of it.
    func takeUpdate(_ step: UpdateStep) {
        showAbout()
        Task { await update.take(step) }
    }

    func showAbout() {
        showWindow("about")
        NSApp.activate()
    }

    func openReleasePage() { NSWorkspace.shared.open(update.page) }

    func refreshMenuBarIcon() {
        Task { [menuBarIcon] in await menuBarIcon.refresh() }
    }

    /// Opens the main window that waited at launch. A copy macOS started at
    /// login stays in the menu bar.
    func firstWindow(atLogin: Bool) {
        guard holdsFirstWindow, !atLogin else { return }
        whenWindowsAreReady { [self] in showWindow("main") }
    }

    /// Reads the Dock menu's rows again, for the next time it opens.
    func refreshDock() {
        Task { [weak self] in
            guard let self, let rows = try? await mail.dockMenu() else { return }
            dockRows = rows
        }
    }

    /// The Dock menu, from the rows Rust last gave.
    func dockMenu() -> NSMenu {
        refreshDock()
        return Dock.menu(dockRows) { [weak self] row in self?.dockChosen(row) }
    }

    func dockChosen(_ row: DockRowData) {
        switch row.kind {
        case .inbox:
            if let account = row.account {
                showWindow("main")
                main.select(mailbox: .standard(account: account, standard: .inbox))
            }
        case .markAllRead:
            Task {
                if let line = try? await mail.markInboxesRead(), !line.isEmpty { main.say(line) }
            }
        case .newMessage:
            Task { await main.newMessage() }
        case .checkMail:
            mail.checkMail(account: nil)
        case .noUnread:
            break
        }
    }

    /// Hears the engine on its owner's thread and tells the main window's
    /// model on the main actor, in order.
    private final class Relay: EngineListener, @unchecked Sendable {
        @MainActor weak var model: MainModel?

        func changed(event: EngineEvent) {
            Task { @MainActor [weak self] in self?.model?.engineChanged(event) }
        }
    }
}
