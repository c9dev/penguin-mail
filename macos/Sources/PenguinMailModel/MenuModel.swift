import Foundation
import Observation
import PenguinMailFFI

/// The menu bar's commands, as Rust offers them: each one's menu, words and
/// key equivalent. Rust reads the keys the person recorded, so the model
/// reads them again whenever the settings say the shortcuts changed.
@MainActor @Observable
public final class MenuModel {
    /// What Rust offers now.
    public private(set) var commands: [MenuCommandData] = []
    /// How many times the commands were read, for tests.
    public private(set) var reads = 0
    /// What Rust offers the calendar's menus now.
    public private(set) var calendarCommands: [CalendarCommandData] = []
    /// The View menu's Assistant item: its name and the key Rust gives it.
    public private(set) var assistant: AssistantMenuData
    /// What Rust offers the View menu's text size items now.
    public private(set) var textSizeCommands: [TextSizeCommandData] = []
    /// The Message menu's Flag Color items, with Rust's names and keys.
    public private(set) var flagColorCommands: [FlagColorCommandData] = []
    /// The keys of the sidebar's first mailboxes, from the top.
    public private(set) var mailboxKeys: [KeyEquivalentData?] = []
    @ObservationIgnored private let mailboxKeySource: () -> [KeyEquivalentData?]
    /// The person's message actions, by name.
    public internal(set) var messageActions: [String] = []
    @ObservationIgnored private let flagColorSource: () -> [FlagColorCommandData]
    @ObservationIgnored private let textSizeSource: () -> [TextSizeCommandData]
    @ObservationIgnored private let assistantSource: () -> AssistantMenuData
    @ObservationIgnored private let source: () -> [MenuCommandData]
    @ObservationIgnored private let calendarSource: () -> [CalendarCommandData]

    /// The commands this app can run from a menu. Rust offers more, such as
    /// the labels picker and Always Load Images, that the app reaches from
    /// the window itself.
    public static let runnable: Set<CommandId> = [
        .reply, .replyAll, .forward, .toggleFlag, .toggleRead, .markRead, .markUnread, .mute,
        .archive, .trash, .junk, .addTask, .createRule, .unsubscribe, .blockSender, .openWindow,
        .print, .export, .viewSource,
    ]

    public init(
        source: @escaping () -> [MenuCommandData],
        calendar: @escaping () -> [CalendarCommandData] = { [] },
        assistant: @escaping () -> AssistantMenuData = { AssistantMenuData(title: "Assistant", key: nil) },
        textSize: @escaping () -> [TextSizeCommandData] = { [] },
        flagColors: @escaping () -> [FlagColorCommandData] = { [] },
        mailboxKeys: @escaping () -> [KeyEquivalentData?] = { [] }
    ) {
        self.source = source
        self.mailboxKeySource = mailboxKeys
        self.flagColorSource = flagColors
        self.calendarSource = calendar
        self.assistantSource = assistant
        self.textSizeSource = textSize
        self.assistant = assistant()
        reload()
    }

    /// Reads the commands again, after a change to the shortcuts.
    public func reload() {
        commands = source()
        calendarCommands = calendarSource()
        assistant = assistantSource()
        textSizeCommands = textSizeSource()
        flagColorCommands = flagColorSource()
        mailboxKeys = mailboxKeySource()
        reads += 1
    }

    /// The calendar's commands of `menu`, in the order Rust lists them.
    public func calendarCommands(in menu: MenuKind) -> [CalendarCommandData] {
        calendarCommands.filter { $0.menu == menu }
    }

    /// The commands of `menu`, in the order Rust lists them.
    public func commands(in menu: MenuKind) -> [MenuCommandData] {
        commands.filter { $0.menu == menu && Self.runnable.contains($0.id) }
    }

    public func command(_ id: CommandId) -> MenuCommandData? {
        commands.first { $0.id == id }
    }
}

/// One of the sidebar's first mailboxes, as the Mailbox menu lists it.
public struct NumberedMailbox: Equatable, Sendable {
    /// Its place in the sidebar, from 0.
    public var place: Int
    public var title: String
    public var mailbox: MailboxKey
    public var key: KeyEquivalentData?
}

extension MainModel {
    /// The mailboxes the sidebar shows that can open, from the top. The rows
    /// of a closed account are not among them.
    var shownMailboxes: [(title: String, key: MailboxKey)] {
        let sections = (sidebar?.sections ?? []).flatMap(\.rows).filter(\.selectable).map { ($0.title, $0.key) }
        let accounts = (sidebar?.accounts ?? []).filter { isExpanded($0.heading) }.flatMap { block in
            // "Inbox" alone would not say whose it is.
            block.rows.filter(\.selectable).map { ("\(block.heading.title): \($0.title)", $0.key) }
        }
        return sections + accounts
    }

    /// The mailboxes Command-1 to 9 open, with the key each has.
    public var numberedMailboxes: [NumberedMailbox] {
        zip(shownMailboxes, menu.mailboxKeys).enumerated().map { place, pair in
            NumberedMailbox(place: place, title: pair.0.title, mailbox: pair.0.key, key: pair.1)
        }
    }

    /// Opens a mailbox from the menu bar, in Mail whichever space showed.
    public func goTo(_ mailbox: MailboxKey) async {
        await spaces.show(.mail)
        select(mailbox: mailbox)
    }

    /// Runs the command a menu item names on the selection, or the
    /// conversation shown.
    public func runMenu(_ id: CommandId) async {
        switch id {
        case .reply: await respond(.reply)
        case .replyAll: await respond(.replyAll)
        case .forward: await respond(.forward)
        case .archive: await perform(.archive)
        case .trash: await perform(commands.isOn(.deleteForever) ? .deleteForever : .trash)
        case .junk: await perform(.junk)
        case .toggleFlag: await perform(.toggleFlag)
        case .mute: await perform(.mute)
        case .markRead: await perform(.markRead)
        case .markUnread: await perform(.markUnread)
        case .toggleRead: await perform(flags(for: nil).unread ? .markRead : .markUnread)
        case .label: await beginFiling()
        case .addTask: await conversation.beginTask()
        case .createRule: await createRule()
        case .unsubscribe: await conversation.unsubscribe()
        case .blockSender: await conversation.blockSender()
        case .openWindow: openInWindow()
        case .print: conversation.printer.print()
        case .export: await conversation.exportMessage()
        case .viewSource: await conversation.viewSource()
        default: break
        }
    }

    /// Hands a key press in the main window to Rust, which says whether it
    /// is a letter key or half of a sequence. True when it was, and the
    /// press is not to go on; false while a text field has the focus, and
    /// for every key Rust does not know.
    public func letter(_ press: KeyPressData, typing: Bool) -> Bool {
        // The calendar's own keys answer first while it shows.
        if spaces.shown == .calendar, calendar.letter(press, typing: typing) { return true }
        if spaces.shown == .contacts, contacts.letter(press, typing: typing) { return true }
        if spaces.shown == .tasks, tasks.letter(press, typing: typing) { return true }
        guard let action = mail.letter(press: press, typing: typing, textSelected: false) else {
            return false
        }
        Task { await runLetter(action) }
        return true
    }

    /// What a letter key asks for.
    public func runLetter(_ action: LetterAction) async {
        switch action {
        case .command(let id): await runMenu(id)
        case .compose: await newMessage()
        case .nextConversation: step(by: 1)
        case .previousConversation: step(by: -1)
        case .openFocused, .selectFocused, .wait: break
        case .clearSelection, .backToList: select(thread: nil)
        case .search:
            // The search key goes to the space on screen.
            switch spaces.shown {
            case .tasks: tasks.requestSearch()
            case .contacts: contacts.requestSearch()
            case .calendar: calendar.run(.search)
            default: searching = true
            }
        case .selectAll: select(many: Set(rows.map(\.key)))
        case .undo: await undoLast()
        case .moveTo: await beginFiling(moving: true)
        case .goTo(let name):
            if let key = Self.mailbox(named: name) { select(mailbox: key) }
        }
    }

    /// The mailbox a sequence names, such as `g` then `i`.
    static func mailbox(named name: String) -> MailboxKey? {
        switch name {
        case "inbox": .unified(standard: .inbox)
        case "flagged": .unified(standard: .flagged)
        case "drafts": .unified(standard: .drafts)
        case "sent": .unified(standard: .sent)
        case "all-mail": .folder(account: nil, folder: .archive)
        default: nil
        }
    }

    /// Moves the selection by `delta` rows, and stays at either end.
    private func step(by delta: Int) {
        guard !rows.isEmpty else { return }
        let at = selection.flatMap { key in rows.firstIndex { $0.key == key } }
        let next = min(max((at ?? (delta > 0 ? -1 : rows.count)) + delta, 0), rows.count - 1)
        select(thread: rows[next].key)
    }
}

extension MainModel {
    /// The items of Contacts' menus: File gets New Contact, Card the
    /// commands about the person on the page, Edit the rest. Rust words
    /// them and says which are on.
    public enum ContactsMenu: Sendable { case file, card, edit }

    public func contactsCommands(in menu: ContactsMenu) -> [ContactsCommandData] {
        contacts.commands().filter { command in
            switch menu {
            case .file: command.menu == .file
            case .card: command.menu == .message || command.kind == .editCard
            case .edit: command.menu == .edit && command.kind != .editCard
            }
        }
    }

    /// Whether Contacts is what the window shows.
    public var showsContacts: Bool { spaces.shown == .contacts }

    /// Whether the mail is what the window shows. The commands about a
    /// conversation do nothing while another space hides it.
    public var showsMail: Bool { spaces.shown == .mail }

    /// Whether a calendar command can run now: the switch between Mail and
    /// the Calendar always can, the rest only while the calendar shows, and
    /// New Event and Delete only with somewhere to put an event or one to
    /// delete.
    public func calendarCommandIsOn(_ kind: CalendarCommandKind) -> Bool {
        switch kind {
        case .showMail, .showCalendar, .showContacts, .showTasks: return spaces.visible
        default: break
        }
        guard spaces.shown == .calendar else { return false }
        switch kind {
        case .newEvent: return calendar.bar?.newEvent.enabled ?? false
        case .delete: return calendar.focused != nil
        default: return true
        }
    }

    /// Whether the command carries a check: the toggle on screen, or
    /// Show Declined Events while declined events show.
    public func calendarCommandIsChecked(_ kind: CalendarCommandKind) -> Bool {
        switch kind {
        case .showMail: spaces.shown == .mail
        case .showCalendar: spaces.shown == .calendar
        case .showContacts: spaces.shown == .contacts
        case .showTasks: spaces.shown == .tasks
        case .showDeclinedEvents: calendar.bar?.showDeclined ?? false
        case .day: calendar.bar?.view == .day
        case .week: calendar.bar?.view == .week
        case .month: calendar.bar?.view == .month
        case .agenda: calendar.bar?.view == .agenda
        default: false
        }
    }

    /// Runs a calendar command from the menu bar.
    public func runCalendarCommand(_ kind: CalendarCommandKind) async {
        guard calendarCommandIsOn(kind) else { return }
        switch kind {
        case .showMail: await spaces.show(.mail)
        case .showCalendar: await spaces.show(.calendar)
        case .showContacts: await spaces.show(.contacts)
        case .showTasks: await spaces.show(.tasks)
        case .newEvent: await calendar.newEvent()
        case .delete:
            if let spot = calendar.focused { _ = await calendar.delete(spot) }
        case .day: calendar.setView(.day)
        case .week: calendar.setView(.week)
        case .month: calendar.setView(.month)
        case .agenda: calendar.setView(.agenda)
        case .today: calendar.today()
        case .goToDate: calendar.askForDate()
        case .refresh: await calendar.refresh()
        case .showDeclinedEvents:
            try? await mail.setShowDeclined(on: !(calendar.bar?.showDeclined ?? false))
        }
    }
}

/// What the menu bar acts on: the main window's model, or a message
/// window's, whichever window is in front. Rust names the commands, the
/// words and the keys; the target runs them.
@MainActor
public protocol MenuTarget: AnyObject {
    func menuRun(_ id: CommandId) async
    func menuIsOn(_ id: CommandId) -> Bool
    func menuTitle(_ id: CommandId, or fallback: String) -> String
    /// The find bar of the conversation shown: open it, or step to the
    /// next or previous match.
    func menuFind(_ step: FindStep) async
    /// Makes the text of the conversation shown bigger (1), smaller (-1)
    /// or normal (0).
    func menuStepTextSize(_ step: Int32) async
    /// Flags the selection, or the conversation shown, in `color`; nil
    /// clears the flag.
    func menuFlagColor(_ color: FlagColorKind?) async
    /// Whether Flag Color applies to what the window shows.
    var menuFlagColorIsOn: Bool { get }
    /// Hands the selection, or the conversation shown, to a message action.
    func menuRunAction(_ name: String) async
    /// Whether there is anything to hand over.
    var menuRunsActions: Bool { get }
}

extension MenuTarget {
    public func menuFlagColor(_ color: FlagColorKind?) async {}
    public var menuFlagColorIsOn: Bool { false }
    public func menuRunAction(_ name: String) async {}
    public var menuRunsActions: Bool { false }
}

public enum FindStep: Sendable {
    case open, next, previous
}

extension MainModel: MenuTarget {
    public func menuRun(_ id: CommandId) async { await runMenu(id) }

    public func menuIsOn(_ id: CommandId) -> Bool {
        guard showsMail else { return false }
        // Before Rust's first answer the items follow the selection.
        if commands.states.isEmpty { return hasTarget }
        if id == .trash { return commands.isOn(.trash) || commands.isOn(.deleteForever) }
        return commands.isOn(id)
    }

    public func menuTitle(_ id: CommandId, or fallback: String) -> String {
        if id == .trash, commands.isOn(.deleteForever) {
            return commands.title(.deleteForever, or: fallback)
        }
        return commands.title(id, or: fallback)
    }

    public func menuFind(_ step: FindStep) async {
        await conversation.menuFind(step)
    }

    public func menuStepTextSize(_ step: Int32) async {
        await conversation.stepTextSize(step)
    }

    public func menuFlagColor(_ color: FlagColorKind?) async {
        if let color { await perform(.flagColor(color: color)) } else { await perform(.clearFlag) }
    }

    public var menuFlagColorIsOn: Bool {
        showsMail && (commands.states.isEmpty ? hasTarget : commands.isOn(.flagColor))
    }

    public func menuRunAction(_ name: String) async { await runMessageAction(name) }

    public var menuRunsActions: Bool { showsMail && hasTarget }
}

extension MessageModel: MenuTarget {
    public func menuRun(_ id: CommandId) async {
        switch id {
        case .reply: await respond(.reply)
        case .replyAll: await respond(.replyAll)
        case .forward: await respond(.forward)
        case .archive: await perform(.archive)
        case .trash: await perform(.trash)
        case .junk: await perform(.junk)
        case .toggleFlag: await perform(.toggleFlag)
        case .print: conversation.printer.print()
        case .export: await conversation.exportMessage()
        case .viewSource: await conversation.viewSource()
        case .unsubscribe: await conversation.unsubscribe()
        case .blockSender: await conversation.blockSender()
        case .addTask: await conversation.beginTask()
        default: break
        }
    }

    public func menuIsOn(_ id: CommandId) -> Bool {
        switch id {
        case .reply, .replyAll, .forward, .archive, .trash, .junk, .toggleFlag, .print, .export,
            .viewSource, .unsubscribe, .blockSender, .addTask:
            true
        default: false
        }
    }

    public func menuTitle(_ id: CommandId, or fallback: String) -> String {
        id == .toggleFlag ? (flagged ? tr("Unflag") : tr("Flag")) : fallback
    }

    public func menuFlagColor(_ color: FlagColorKind?) async {
        if let color { await perform(.flagColor(color: color)) } else { await perform(.clearFlag) }
    }

    public var menuFlagColorIsOn: Bool { true }

    public func menuRunAction(_ name: String) async { await runMessageAction(name) }

    public var menuRunsActions: Bool { true }

    public func menuFind(_ step: FindStep) async {
        await conversation.menuFind(step)
    }

    public func menuStepTextSize(_ step: Int32) async {
        await conversation.stepTextSize(step)
    }
}

extension Conversation {
    func menuFind(_ step: FindStep) async {
        switch step {
        case .open: find.open()
        case .next: await find.step(forward: true)
        case .previous: await find.step(forward: false)
        }
    }
}
