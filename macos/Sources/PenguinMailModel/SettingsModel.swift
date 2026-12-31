import Foundation
import Observation
import PenguinMailFFI

/// The Settings window: one handle to the core and what each pane shows.
/// Rust builds every row, with its words, its state and whether it is on,
/// and this holds them; a change goes to Rust and the pane is read again
/// from its answer. Closing the window closes the handle, and an answer that
/// comes after that goes nowhere.
@MainActor @Observable
public final class SettingsModel {
    /// The window's panes, in the toolbar's order.
    public enum Pane: String, CaseIterable, Identifiable, Sendable {
        case accounts, reading, writing, notifications, calendar, appearance, keyboard, sync, rules, ai, storage, privacy
        public var id: String { rawValue }
    }

    public var selected = Pane.reading
    /// The account the Accounts pane shows open, when a window asks for one.
    public var selectedAccount: Int64?

    public private(set) var reading: [PaneGroup] = []
    public private(set) var appearance: [PaneGroup] = []
    /// The holidays of Seasonal Touches, under the Appearance rows.
    public private(set) var holidays: HolidaysData?
    public private(set) var neverTranslate: [NeverRowData] = []
    public private(set) var imageSenders: ImageSenders?
    public private(set) var notifications: [PaneGroup] = []
    public private(set) var calendar: [PaneGroup] = []
    public private(set) var workingHours: WorkingHoursData?
    public private(set) var sync: [PaneGroup] = []
    /// The Startup rows, under the Sync pane's own.
    public private(set) var startup: [PaneGroup] = []
    public private(set) var storage: [PaneGroup] = []
    public private(set) var privacy: [PaneGroup] = []
    public private(set) var privacyCounts: PrivacyCounts?
    /// A shorter time to keep mail, waiting for the person's answer.
    public var shorter: ShorterWindow?
    /// Start at Login. The host sets it.
    public var login: LoginItemModel?
    public private(set) var keyboard: KeyboardPane?
    /// The key recording sheet, while one is open.
    public var recording: KeyRecording?
    /// What each account's Name and Color items offer, by account.
    public private(set) var looks: [Int64: AccountLook] = [:]
    /// The account's own menu: Rename and Remove open sheets on this
    /// window, so they show in front of it and work with no main window.
    public let sheets: AccountSheets
    /// Says a line at the bottom of the window that shows toasts. The host
    /// sets it.
    public var say: (String) -> Void {
        get { sheets.say }
        set { sheets.say = newValue }
    }
    /// What the person typed in the search field, and what Rust found.
    public var query = ""
    public private(set) var hits: [SettingsHit] = []
    public private(set) var accountsList: AccountsPane?
    public private(set) var accountPages: [Int64: AccountPane] = [:]
    public private(set) var spaces: [Int64: SpaceData] = [:]
    /// What an account's last change said when it failed, by account.
    public private(set) var accountNotes: [Int64: String] = [:]
    /// Why Use It did not take a server, by account.
    public private(set) var serverNotes: [Int64: String] = [:]
    /// The address sheet, while one is open.
    public var sender: SenderDraft?
    /// The signature sheet of an address, while one is open.
    public var senderSignature: SenderSignatureDraft?
    /// Grant Access for an account: how it signs in again. The host sets
    /// it.
    public var grant: (Int64, GrantData) -> Void = { _, _ in }
    /// The accounts whose server keeps rules, for the Rules pane's choice.
    public private(set) var rulesAccounts: [AccountRow] = []
    /// The Rules of the chosen account, once opened.
    public private(set) var rules: RulesModel?
    public private(set) var writing: [PaneGroup] = []
    public private(set) var templates: [TemplateRow] = []
    public private(set) var templatesWords: TemplatesWords?
    /// The languages each account checks spelling in, and the words kept.
    public private(set) var spelling: SpellingData?
    /// Whether any account exists: the Writing pane says so when none does.
    public private(set) var hasAccounts = true
    /// The Signing and Encryption group of the Writing pane.
    public let protection: ProtectionModel
    /// The AI pane.
    public let ai = AIPageModel()
    /// The Message Actions group of the Reading pane.
    public let actions: MessageActionsModel
    /// The template editor's sheet, while one is open.
    public var editing: TemplateDraft?
    /// The template waiting on Delete's question.
    public var deleting: TemplateRow?

    @ObservationIgnored private var handle: SettingsHandle?
    @ObservationIgnored private(set) var closed = false

    @ObservationIgnored private let mail: PenguinMail

    private init(handle: SettingsHandle, mail: PenguinMail) {
        self.handle = handle
        self.mail = mail
        protection = ProtectionModel(mail: mail)
        actions = MessageActionsModel(handle: handle)
        sheets = AccountSheets(mail: mail)
        ai.loader = { try await handle.aiPage() }
        ai.changer = { key, value in try await handle.aiChange(key: key, value: value) }
        ai.connections.backend = AIBackend(
            connections: { try await handle.aiConnections() },
            usedFor: { try await handle.aiUsedFor() },
            found: { try await handle.aiFound() },
            test: { try await handle.aiTest(connection: $0, entered: $1) },
            saveKey: { try await handle.aiSaveKey(connection: $0, provider: $1, text: $2) },
            models: { try await handle.aiModels(feature: $0, entered: $1) },
            chooseUse: { try await handle.aiChooseUse(feature: $0, index: $1) },
            chooseModel: { try await handle.aiChooseModel(feature: $0, model: $1) },
            useFound: { try await handle.aiUseFound(index: $0) },
            change: { _ = try await handle.aiChange(key: $0, value: $1) })
        ai.tools.backend = AIToolsBackend(
            web: { try await handle.aiWeb() },
            chooseEngine: { try await handle.aiChooseEngine(index: $0) },
            setSearxng: { try await handle.aiSetSearxng(address: $0) },
            saveWebKey: { try await handle.aiSaveWebKey(key: $0, text: $1) },
            testSearch: { try await handle.aiTestSearch(address: $0) },
            mcp: { try await handle.aiMcp() },
            editor: { try await handle.aiMcpEditor(name: $0) },
            save: { try await handle.aiMcpSave(was: $0, input: $1) },
            remove: { try await handle.aiMcpRemove(name: $0) },
            enable: { try await handle.aiMcpEnable(name: $0, on: $1) },
            test: { try await handle.aiMcpTest(was: $0, input: $1) })
        ai.outside.backend = AIOutsideBackend(
            skills: { try await handle.aiSkills() },
            enable: { try await handle.aiSkillEnable(id: $0, on: $1) },
            network: { try await handle.aiSkillNetwork(id: $0, on: $1) },
            openFolder: { try await handle.aiOpenSkillsFolder() },
            outside: { try await handle.aiOutside() },
            setOutside: { try await handle.aiOutsideSet(on: $0) })
    }

    /// Opens the window's side of the core, or nothing when the core is
    /// closed.
    public static func open(mail: PenguinMail) async -> SettingsModel? {
        guard let handle = try? await mail.openSettings() else { return nil }
        return SettingsModel(handle: handle, mail: mail)
    }

    /// Sets the languages `account` checks spelling in; none follows the
    /// system.
    public func setSpellLanguages(account: Int64, _ languages: [String]) async {
        try? await mail.setSpellLanguages(account: account, languages: languages)
        let spoken = try? await mail.spelling()
        guard !closed, let spoken else { return }
        spelling = spoken
    }

    /// Takes a word the writer taught the spell checker back out.
    public func forgetWord(_ word: String) async {
        try? await mail.forgetWord(word: word)
        let spoken = try? await mail.spelling()
        guard !closed, let spoken else { return }
        spelling = spoken
    }

    /// A choice that takes mail off this computer, and what asks about it.
    public struct ShorterWindow: Identifiable, Sendable {
        public let question: StorageQuestion
        let key: String
        let index: UInt32
        public var id: String { question.title }
    }

    /// Changes a Storage choice, asking first when it takes mail away.
    public func setStorage(_ key: String, _ index: UInt32) async {
        guard let handle else { return }
        let question: StorageQuestion?
        do {
            question = try await handle.storageQuestion(key: key, index: index)
        } catch {
            // Not knowing whether mail would go is no reason to change it.
            await load(.storage)
            return
        }
        guard !closed else { return }
        if let question {
            shorter = ShorterWindow(question: question, key: key, index: index)
        } else {
            await setSync(key, index)
        }
    }

    /// The person agreed to keep less.
    public func keepLess(_ asked: ShorterWindow) async {
        shorter = nil
        await setSync(asked.key, asked.index)
    }

    /// Sets the Privacy counts to zero.
    public func startPrivacyAgain() async {
        guard let handle else { return }
        let counts = try? await handle.startPrivacyAgain()
        guard !closed, let counts else { return }
        privacyCounts = counts
    }

    /// Reads `pane` again from the core.
    public func load(_ pane: Pane) async {
        guard let handle else { return }
        switch pane {
        case .reading:
            let rows = try? await handle.reading()
            guard !closed else { return }
            if let rows { reading = rows }
            await actions.load()
        case .privacy:
            let rows = try? await handle.privacy()
            let senders = try? await handle.imageSenders()
            let counts = try? await handle.privacyCounts()
            guard !closed else { return }
            if let rows { privacy = rows }
            if let senders { imageSenders = senders }
            if let counts { privacyCounts = counts }
        case .storage:
            let rows = try? await handle.storage()
            guard !closed, let rows else { return }
            storage = rows
        case .appearance:
            let rows = try? await handle.appearanceRows()
            let never = try? await handle.neverTranslate()
            let days = try? await handle.holidays()
            guard !closed else { return }
            if let rows { appearance = rows }
            if let days { holidays = days }
            if let never { neverTranslate = never }
        case .notifications:
            let rows = try? await handle.notifications()
            guard !closed, let rows else { return }
            notifications = rows
        case .calendar:
            let rows = try? await handle.calendar()
            let hours = try? await handle.workingHours()
            guard !closed else { return }
            if let rows { calendar = rows }
            if let hours { workingHours = hours }
        case .writing:
            let rows = try? await handle.writing()
            let list = try? await handle.templates()
            let accounts = try? await mail.accounts()
            let spoken = try? await mail.spelling()
            guard !closed else { return }
            if let spoken { spelling = spoken }
            if let rows { writing = rows }
            if let list { templates = list }
            templatesWords = handle.templatesWords()
            if let accounts { hasAccounts = !accounts.isEmpty }
            // Asking means running gpg, so it comes last, once, and again
            // only after an import or one of its own switches.
            if protection.state == .unknown { await protection.refill() }
        case .accounts:
            let list = try? await handle.accountsPane()
            guard !closed else { return }
            if let list { accountsList = list }
            if let id = selectedAccount { await loadAccount(id) }
        case .rules:
            let accounts = try? await mail.accounts()
            guard !closed, let accounts else { return }
            rulesAccounts = accounts.filter(\.hasRules)
            let wanted = rulesAccounts.first { $0.id == selectedAccount }?.id ?? rulesAccounts.first?.id
            if rules?.account != wanted { await openRules(wanted) }
        case .ai:
            await ai.load()
            await ai.connections.load()
            await ai.tools.load()
            await ai.outside.load()
        case .keyboard:
            let pane = try? await handle.keyboard()
            guard !closed, let pane else { return }
            keyboard = pane
        case .sync:
            let rows = try? await handle.sync()
            let starting = try? await handle.startup()
            guard !closed, let rows else { return }
            sync = rows
            if let starting { startup = starting }
        default:
            break
        }
    }

    /// Changes a switch of `pane`, then reads the pane again: a switch can
    /// turn other rows on or off.
    public func set(_ key: String, on: Bool, in pane: Pane) async {
        guard let handle else { return }
        _ = try? await handle.setSwitch(key: key, on: on)
        await load(pane)
    }

    /// Changes a switch of the Signing and Encryption group, then shows it as
    /// Rust has it. The lines under the group say what gpg holds, which no
    /// switch changes, so no program runs for this.
    public func setProtection(_ key: String, on: Bool) async {
        guard let handle else { return }
        _ = try? await handle.setSwitch(key: key, on: on)
        guard let groups = try? await mail.protectionSwitches(), !closed else { return }
        protection.apply(switches: groups)
    }

    /// Changes a choice of `pane`, then reads the pane again.
    public func choose(_ key: String, _ index: UInt32, in pane: Pane) async {
        guard let handle else { return }
        _ = try? await handle.setChoice(key: key, index: index)
        await load(pane)
    }

    /// Offers or stops offering a translation of the language `code`.
    public func setNeverTranslate(_ code: String, _ never: Bool) async {
        guard let handle else { return }
        try? await handle.setNeverTranslate(code: code, never: never)
        await load(.appearance)
    }

    /// Stops loading images from `sender`.
    public func forgetImageSender(_ sender: String) async {
        guard let handle else { return }
        let list = try? await handle.forgetImageSender(sender: sender)
        guard !closed, let list else { return }
        imageSenders = list
    }

    /// Starts the working day at `hour`. Rust moves the end when it would
    /// come first, and answers the day as it stands.
    public func setWorkingStart(_ hour: UInt32) async {
        guard let handle else { return }
        let hours = try? await handle.setWorkingStart(hour: hour)
        guard !closed, let hours else { return }
        workingHours = hours
    }

    /// Ends the working day at `hour`; Rust moves the start when it would
    /// come after.
    public func setWorkingEnd(_ hour: UInt32) async {
        guard let handle else { return }
        let hours = try? await handle.setWorkingEnd(hour: hour)
        guard !closed, let hours else { return }
        workingHours = hours
    }

    /// Works or rests on the weekday at `index`, Monday first.
    public func setWorkingDay(_ index: UInt32, _ on: Bool) async {
        guard let handle else { return }
        let hours = try? await handle.setWorkingDay(index: index, on: on)
        guard !closed, let hours else { return }
        workingHours = hours
    }

    /// Changes a sync choice. It applies at once: the accounts' loops
    /// restart with it.
    public func setSync(_ key: String, _ index: UInt32) async {
        guard let handle else { return }
        _ = try? await handle.setSync(key: key, index: index)
        await load(key == "poll" ? .sync : .storage)
    }

    /// Reads one account's page, and the space its server reports.
    public func loadAccount(_ id: Int64) async {
        guard let handle else { return }
        let page = try? await handle.account(id: id)
        let space = try? await mail.space(account: id)
        let look = try? await mail.accountLook(account: id)
        guard !closed else { return }
        if let look { looks[id] = look }
        if let page { accountPages[id] = page } else { accountPages[id] = nil }
        if let space { spaces[id] = space }
    }

    /// Asks Rust what the search field's words name.
    public func search() async {
        guard let handle else { return }
        let asked = query
        let found = try? await handle.search(query: asked)
        // A later word may have come while this answered.
        guard !closed, query == asked, let found else { return }
        hits = found
    }

    /// Opens the pane a hit is in, and clears the search.
    public func open(hit: SettingsHit) {
        let pane: Pane =
            switch hit.pane {
            case .accounts: .accounts
            case .reading: .reading
            case .writing: .writing
            case .notifications: .notifications
            case .calendar: .calendar
            case .appearance: .appearance
            case .keyboard: .keyboard
            case .sync: .sync
            case .rules: .rules
            case .ai: .ai
            case .storage: .storage
            case .privacy: .privacy
            }
        selected = pane
        query = ""
        hits = []
    }

    /// Opens an account's section, and closes the one before.
    public func open(account id: Int64?) async {
        selectedAccount = id
        if let id { await loadAccount(id) }
    }

    /// The accounts, their names or their space changed under the window:
    /// the list and the open section are read again, and a section whose
    /// account went closes.
    public func accountsChanged() async {
        await load(.accounts)
        guard !closed, let id = selectedAccount else { return }
        if accountsList?.rows.contains(where: { $0.id == id }) == true {
            await loadAccount(id)
        } else {
            selectedAccount = nil
            accountPages[id] = nil
            looks[id] = nil
        }
    }

    /// Chooses the account for a task, or the general default when `task` is nil.
    public func setDefault(task: UInt32?, _ index: UInt32) async {
        guard let handle else { return }
        _ = try? await handle.setDefault(task: task, index: index)
        await load(.accounts)
    }

    public func setUseForAll(_ on: Bool) async {
        guard let handle else { return }
        try? await handle.setUseForAll(on: on)
        await load(.accounts)
    }

    public func moveAccount(_ id: Int64, step: Int32) async {
        guard let handle else { return }
        try? await handle.moveAccount(account: id, step: step)
        await load(.accounts)
    }

    private var pendingSignature: (account: Int64, text: String)?
    private var signatureTask: Task<Void, Never>?

    /// A signature as it is typed: saved 600 ms after the last key.
    public func typeSignature(_ id: Int64, _ text: String) {
        pendingSignature = (id, text)
        signatureTask?.cancel()
        signatureTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(600))
            if !Task.isCancelled { await self?.flushSignature() }
        }
    }

    /// Saves the signature still waiting for its 600 ms.
    public func flushSignature() async {
        guard let waiting = pendingSignature else { return }
        pendingSignature = nil
        await setSignature(waiting.account, waiting.text)
    }

    public func setSignature(_ id: Int64, _ text: String) async {
        guard let handle else { return }
        try? await handle.setSignature(account: id, text: text)
        guard !closed else { return }
        await load(.accounts)
    }

    /// Opens the address sheet: a new address with `row` nil, or the one listed.
    public func editSender(account: Int64, _ row: SenderListRow?) {
        sender = SenderDraft(account: account, row: row)
    }

    /// Asks Rust whether the sheet's address can be kept, and holds the answer.
    public func checkSender() async {
        guard let handle, let draft = sender else { return }
        let ready = try? await handle.senderReady(
            account: draft.account, was: draft.was, sender: draft.data)
        guard !closed, sender === draft, let ready else { return }
        draft.ready = ready
    }

    public func saveSender() async {
        guard let handle, let draft = sender, draft.ready else { return }
        try? await handle.saveSender(account: draft.account, was: draft.was, sender: draft.data)
        guard !closed else { return }
        sender = nil
        await loadAccount(draft.account)
    }

    public func removeSender() async {
        guard let handle, let draft = sender, let was = draft.was else { return }
        try? await handle.removeSender(account: draft.account, email: was)
        guard !closed else { return }
        sender = nil
        await loadAccount(draft.account)
    }

    /// Opens an address's signature choice.
    public func editSignature(account: Int64, email: String) async {
        guard let handle else { return }
        let data = try? await handle.senderSignature(account: account, email: email)
        guard !closed, let data else { return }
        senderSignature = SenderSignatureDraft(account: account, email: email, data: data)
    }

    public func saveSenderSignature() async {
        guard let handle, let draft = senderSignature else { return }
        try? await handle.setSenderSignature(
            account: draft.account, email: draft.email, mode: draft.mode, text: draft.text)
        guard !closed else { return }
        senderSignature = nil
    }

    public func setContacts(_ id: Int64, _ on: Bool) async {
        guard let handle else { return }
        try? await handle.setContacts(account: id, on: on)
        await loadAccount(id)
    }

    /// Calendar for Invitations (row 0) or Save New Contacts To (row 1):
    /// Rust keeps the choice its label `index` names.
    /// The label goes too: Rust refuses a choice made on a list that
    /// changed since, and the page reads the new one.
    public func setDestination(_ id: Int64, row: Int, _ index: UInt32) async {
        guard let handle, let rows = accountPages[id]?.destinations, rows.indices.contains(row),
            rows[row].labels.indices.contains(Int(index))
        else { return }
        let label = rows[row].labels[Int(index)]
        if row == 0 {
            try? await handle.setInvitationCalendar(account: id, index: index, label: label)
        } else {
            try? await handle.setContactsDestination(account: id, index: index, label: label)
        }
        guard !closed else { return }
        await loadAccount(id)
    }

    /// The accounts whose servers are being looked for again.
    public private(set) var findingServers: Set<Int64> = []

    /// Find Again: Rust looks for the account's calendar, contacts and
    /// rules servers once more, and the page reads what it found.
    public func findServersAgain(_ id: Int64) async {
        guard let handle, !findingServers.contains(id) else { return }
        findingServers.insert(id)
        serverNotes[id] = nil
        try? await handle.findServersAgain(account: id)
        findingServers.remove(id)
        guard !closed else { return }
        await loadAccount(id)
    }

    /// Accounts whose Import from Gmail is still asking.
    public private(set) var importingSignature: Set<Int64> = []

    /// Import from Gmail: says Rust's line, and gives the signature Gmail
    /// holds to put in the box, which saves it. Nothing once the window
    /// closed or when Gmail had none.
    public func importGmailSignature(_ id: Int64) async -> String? {
        guard let handle, !importingSignature.contains(id) else { return nil }
        importingSignature.insert(id)
        defer { importingSignature.remove(id) }
        // Rust says a failed import in the line; the call itself fails only
        // once the settings are gone.
        guard let imported = try? await handle.importGmailSignature(account: id), !closed else {
            return nil
        }
        say(imported.line)
        return imported.text
    }

    public func setTeams(_ id: Int64, _ on: Bool) async {
        guard let handle else { return }
        try? await handle.setTeams(account: id, on: on)
        await loadAccount(id)
    }

    /// Show Only Subscribed Folders. A failure says why under the account
    /// and the switch goes back.
    public func setOnlySubscribed(_ id: Int64, _ only: Bool) async {
        guard let handle else { return }
        let failure = try? await handle.setOnlySubscribed(account: id, only: only)
        guard !closed else { return }
        accountNotes[id] = failure ?? nil
        await loadAccount(id)
    }

    /// The Calendar and Contacts Servers sheet, while one is open.
    public var typedServers: TypedServersModel?
    /// The key or certificate import, while one is open.
    public var keyImport: KeyImportModel?

    /// Opens the sheet that types `id`'s calendar and contacts servers.
    public func editServers(_ id: Int64) async {
        typedServers?.close()
        typedServers = nil
        guard let opened = await TypedServersModel.open(mail: mail, account: id), !closed else { return }
        opened.kept = { [weak self] in
            self?.serverNotes[id] = nil
            await self?.loadAccount(id)
        }
        opened.dismiss = { [weak self] in self?.typedServers = nil }
        typedServers = opened
    }

    /// Opens the key or certificate import of `kind`: the view shows the
    /// chooser, then the report. `imported` runs after anything came in, so
    /// the rows that say what the keyring holds read it again.
    public func importKeys(_ kind: KeyKind, imported: @escaping () async -> Void) async {
        keyImport?.close()
        keyImport = nil
        guard let opened = await KeyImportModel.open(mail: mail, kind: kind), !closed else { return }
        opened.onImported = imported
        opened.dismiss = { [weak self, weak opened] in
            if self?.keyImport === opened { self?.keyImport = nil }
        }
        keyImport = opened
    }

    public func closeKeyImport() {
        keyImport?.close()
        keyImport = nil
    }

    public func closeTypedServers() {
        typedServers?.close()
        typedServers = nil
    }

    /// Use It. A failure says why under the servers.
    public func useServer(_ id: Int64, _ kind: ServiceKindData) async {
        guard let handle else { return }
        let failure = try? await handle.useServer(account: id, kind: kind)
        guard !closed else { return }
        serverNotes[id] = failure ?? nil
        await loadAccount(id)
    }

    /// Grant Access: asks Rust how the account signs in again and hands
    /// that to the host.
    public func grantAccess(_ id: Int64) async {
        guard let handle else { return }
        let how = try? await handle.grant(account: id)
        guard !closed, let how else { return }
        grant(id, how)
    }

    /// Shows the Rules of `account`, closing the ones before.
    public func openRules(_ account: Int64?, from message: ThreadKey? = nil) async {
        // Claimed before the await: two asks at once leave one handle, the
        // later ask's, and the earlier one's is closed.
        rulesTicket += 1
        let mine = rulesTicket
        rules?.close()
        rules = nil
        selectedAccount = account
        guard let account, let model = await RulesModel.open(mail: mail, account: account) else {
            return
        }
        guard !closed, selectedAccount == account, mine == rulesTicket else { return model.close() }
        model.grant = { [weak self] id in self?.grant(id, .signInAgain) }
        rules = model
        await model.loadOnce()
        if let message, !closed, mine == rulesTicket { await model.openForm(from: message) }
    }
    @ObservationIgnored private var rulesTicket = 0

    /// Opens the editor on template `id`, or on a new one with none.
    public func editTemplate(_ id: Int64?) async {
        guard let handle else { return }
        if let id {
            guard let template = try? await handle.template(id: id), !closed else { return }
            editing = TemplateDraft(
                id: template.id, name: template.name, subject: template.subject,
                markdown: template.markdown)
        } else {
            editing = TemplateDraft(id: 0, name: "", subject: "", markdown: "")
        }
    }

    /// Saves the editor's template: the sheet closes, or says in Rust's
    /// words what it needs.
    public func saveTemplate() async {
        guard let handle, let draft = editing else { return }
        draft.problem = nil
        let answer = try? await handle.saveTemplate(
            template: TemplateData(
                id: draft.id, name: draft.name, subject: draft.subject, markdown: draft.markdown))
        guard !closed, let answer else { return }
        switch answer {
        case .saved:
            editing = nil
            await load(.writing)
        case .problem(let line):
            draft.problem = line
        }
    }

    /// Asks before deleting `template`.
    public func askToDelete(_ template: TemplateRow) {
        deleting = template
    }

    /// Deletes the template Delete asked about.
    public func confirmDelete() async {
        guard let handle, let template = deleting else { return }
        deleting = nil
        try? await handle.deleteTemplate(id: template.id)
        guard !closed else { return }
        await load(.writing)
    }

    /// The question before a template goes.
    public func deleteQuestion(_ template: TemplateRow) -> String {
        handle?.deleteTemplateQuestion(name: template.name) ?? ""
    }

    /// Opens the recording sheet for the action at `row` of the pane.
    public func beginRecording(row: UInt32, title: String, heading: String) {
        guard let keyboard else { return }
        recording = KeyRecording(row: row, title: title, heading: heading, body: keyboard.recordBody)
    }

    /// A key pressed while the recording sheet shows. Rust decides what it
    /// comes to: a key set or put back closes the sheet, Escape closes it
    /// with no change, and a refusal or a taken key says why in the sheet.
    public func press(_ press: KeyPressData) async {
        guard let handle, let sheet = recording, !sheet.asking, !sheet.busy else { return }
        sheet.busy = true
        let plan = try? await handle.recordKey(row: sheet.row, press: press)
        sheet.busy = false
        guard !closed, let plan, recording === sheet else { return }
        switch plan {
        case .ignored:
            break
        case .cancel:
            recording = nil
        case .set:
            recording = nil
            await load(.keyboard)
        case .refused(let body):
            sheet.body = body
        case .taken(let body, let canSwap):
            sheet.body = body
            sheet.asking = true
            sheet.canSwap = canSwap
        }
    }

    /// Swap, in the sheet that asked: the two actions trade keys.
    public func swapKeys() async {
        guard let handle, recording != nil else { return }
        try? await handle.swapKeys()
        guard !closed else { return }
        recording = nil
        await load(.keyboard)
    }

    /// Puts the action at `row` back on its default keys.
    public func restoreKey(row: UInt32) async {
        guard let handle else { return }
        try? await handle.restoreKey(row: row)
        await load(.keyboard)
    }

    /// Puts every key back.
    public func resetKeys() async {
        guard let handle else { return }
        try? await handle.resetKeys()
        await load(.keyboard)
    }

    /// Closes the window's side: the answers still on their way are dropped.
    public func close() {
        closed = true
        ai.close()
        actions.close()
        protection.close()
        typedServers?.close()
        typedServers = nil
        closeKeyImport()
        signatureTask?.cancel()
        rules?.close()
        rules = nil
        // A signature typed in the last 600 ms is still the person's: send it
        // before the handle closes, since a change made before close stands.
        let waiting = pendingSignature
        pendingSignature = nil
        let last = handle
        handle = nil
        if let waiting, let last {
            Task {
                try? await last.setSignature(account: waiting.account, text: waiting.text)
                last.close()
            }
        } else {
            last?.close()
        }
    }
}

/// A template as the editor holds it, with what Rust said of the last save.
@MainActor @Observable
public final class TemplateDraft: Identifiable {
    public let id: Int64
    public var name: String
    public var subject: String
    public var markdown: String
    public var problem: String?

    public var isNew: Bool { id == 0 }

    private let was: [String]

    /// Whether closing the editor would lose something.
    public var changed: Bool { Self.words(name, subject, markdown) != was }

    private static func words(_ name: String, _ subject: String, _ markdown: String) -> [String] {
        [name, subject].map { $0.trimmingCharacters(in: .whitespacesAndNewlines) } + [markdown]
    }

    init(id: Int64, name: String, subject: String, markdown: String) {
        self.id = id
        self.name = name
        self.subject = subject
        self.markdown = markdown
        was = Self.words(name, subject, markdown)
    }
}

/// The recording sheet: the action, what the sheet says now, and whether it
/// asks about a taken key.
@MainActor @Observable
public final class KeyRecording: Identifiable {
    public let row: UInt32
    public let title: String
    public let heading: String
    public var body: String
    /// A taken key is being asked about: further presses wait for the answer.
    public var asking = false
    public var canSwap = false
    var busy = false

    init(row: UInt32, title: String, heading: String, body: String) {
        self.row = row
        self.title = title
        self.heading = heading
        self.body = body
    }
}

/// An address as the sheet holds it.
@MainActor @Observable
public final class SenderDraft: Identifiable {
    public let account: Int64
    public let was: String?
    public var email: String
    public var name: String
    public var isDefault: Bool
    public var plus: Bool
    public var dot: Bool
    public let own: Bool
    /// Rust's answer to whether Save may go.
    public var ready = false

    init(account: Int64, row: SenderListRow?) {
        self.account = account
        was = row?.sender.email
        email = row?.sender.email ?? ""
        name = row?.sender.name ?? ""
        isDefault = row?.sender.isDefault ?? false
        plus = row?.sender.plus ?? false
        dot = row?.sender.dot ?? false
        own = row?.own ?? false
    }

    var data: SenderData {
        SenderData(email: email, name: name, isDefault: isDefault, plus: plus, dot: dot)
    }
}

/// An address's signature choice as its sheet holds it.
@MainActor @Observable
public final class SenderSignatureDraft: Identifiable {
    public let account: Int64
    public let email: String
    public let title: String
    public let help: String
    public let modes: [String]
    public var mode: UInt32
    public var text: String

    init(account: Int64, email: String, data: SenderSignatureData) {
        self.account = account
        self.email = email
        title = data.title
        help = data.help
        modes = data.modes
        mode = data.selected
        text = data.text
        was = (data.selected, data.text)
    }

    private let was: (mode: UInt32, text: String)

    /// Whether closing the sheet would lose something.
    public var changed: Bool { was != (mode, text) }
}
