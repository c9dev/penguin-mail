import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel
@testable import PenguinMailUI

/// The menu bar's keys, the letter keys, the Dock badge and the Dock menu,
/// against a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct MenuBarTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        return (model, mail)
    }

    func press(_ code: UInt16, _ characters: String, command: Bool = false) -> KeyPressData {
        KeyPressData(
            keyCode: code, characters: characters, command: command, shift: false, option: false,
            control: false)
    }

    @Test func theViewMenuListsRustsCalendarCommands() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let view = model.menu.calendarCommands(in: .view)
        let rust = mail.calendarCommands().filter { $0.menu == .view }
        #expect(view.map(\.title) == rust.map(\.title), "Rust's words, in Rust's order")
        for title in ["Mail", "Calendar", "Day", "Week", "Month", "Agenda", "Today", "Refresh"] {
            #expect(view.contains { $0.title == tr(title) }, "\(title) is in the View menu")
        }
        #expect(view.contains { $0.kind == .goToDate }, "Go to Date is there")
        #expect(view.contains { $0.kind == .showDeclinedEvents })
        let calendar = try #require(view.first { $0.kind == .showCalendar }?.key)
        #expect(calendar.option && calendar.key == "2", "Option-2 shows the calendar")
        let refresh = try #require(view.first { $0.kind == .refresh }?.key)
        #expect(refresh.command && refresh.key == "r", "Command-R refreshes")
        #expect(model.menu.calendarCommands(in: .file).contains { $0.kind == .newEvent })
        #expect(model.menu.calendarCommands(in: .edit).contains { $0.kind == .delete })
    }

    @Test func theViewMenuHasTheTextSizeCommandsWithRustsKeys() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let commands = model.menu.textSizeCommands
        #expect(commands.map(\.step) == [1, -1, 0])
        #expect(commands.map(\.title) == mail.textSizeCommands().map(\.title), "Rust's words")
        #expect(commands.allSatisfy { $0.key?.command == true }, "each has a Command key")
        #expect(commands.map { $0.key?.key } == ["+", "-", "0"])
    }

    @Test func theFirstNineMailboxesHaveTheirPlacesKeys() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await until("the sidebar") { model.numberedMailboxes.count == 9 }
        let listed = model.numberedMailboxes
        #expect(listed.map { $0.key?.key } == (1...9).map(String.init))
        #expect(listed.allSatisfy { $0.key?.command == true && $0.key?.option == false && $0.key?.shift == false })
        let rows = try #require(model.sidebar).sections.flatMap(\.rows).filter(\.selectable)
        #expect(Array(listed.map(\.mailbox).prefix(rows.count)) == Array(rows.map(\.key).prefix(9)))
        // No other command of the menus has one of these keys.
        let others =
            model.menu.commands.compactMap(\.key) + model.menu.calendarCommands.compactMap(\.key)
            + model.menu.textSizeCommands.compactMap(\.key) + model.menu.flagColorCommands.compactMap(\.key)
        #expect(others.allSatisfy { !listed.compactMap(\.key).contains($0) })
        await model.spaces.show(.calendar)
        await model.goTo(listed[2].mailbox)
        #expect(model.spaces.shown == .mail && model.mailbox == listed[2].mailbox)
    }

    @Test func aClosedAccountsMailboxesHaveNoPlace() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await until("the sidebar") { model.sidebar?.accounts.isEmpty == false }
        let block = try #require(model.sidebar?.accounts.first)
        model.expanded[block.heading.account] = true
        let open = model.shownMailboxes.count
        model.expanded[block.heading.account] = false
        #expect(model.shownMailboxes.count == open - block.rows.filter(\.selectable).count)
    }

    @Test func flagColorHasRustsColorsAndKeys() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let commands = model.menu.flagColorCommands
        #expect(commands.map(\.color) == [.red, .orange, .yellow, .green, .blue, .purple, .gray])
        #expect(commands.map(\.title) == mail.flagColorCommands().map(\.title), "Rust's words")
        #expect(
            commands.allSatisfy { $0.key?.command == true && $0.key?.option == true },
            "Option-Command, as in Mail")
        #expect(commands.map { $0.key?.key } == ["1", "2", "3", "4", "5", "6", "7"])
    }

    @Test func flagColorFlagsTheSelectionAndClearFlagTakesItOff() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await until("the rows") { !model.rows.isEmpty }
        #expect(!model.menuFlagColorIsOn, "nothing selected")
        let key = model.rows[0].key
        model.select(thread: key, byReader: true)
        try await until("a target") { model.menuFlagColorIsOn }
        await model.menuFlagColor(.green)
        try await until("a green flag") { model.row(key)?.flag == .green }
        await model.menuFlagColor(nil)
        try await until("no flag") { model.row(key)?.flag == nil }
    }

    @Test func aTextSizeCommandSizesTheConversationShown() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try #require(model.conversation.zoom == 1)
        await model.menuStepTextSize(1)
        #expect(model.conversation.zoom > 1, "bigger")
        await model.menuStepTextSize(-1)
        await model.menuStepTextSize(-1)
        #expect(model.conversation.zoom < 1, "smaller")
        await model.menuStepTextSize(0)
        #expect(model.conversation.zoom == 1, "normal again")
    }

    /// Puts Contacts on screen and opens its space, as the main window does.
    func showingContacts(_ model: MainModel) async throws {
        for _ in 0..<300 {
            await model.spaces.refresh()
            if model.spaces.toggles.contains(where: { $0.kind == .contacts }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        await model.spaces.show(.contacts)
        try #require(model.spaces.shown == .contacts)
        await model.contacts.open()
        try await until("the people") { model.contacts.list?.rows.isEmpty == false }
    }

    func leaveContacts(_ model: MainModel) async {
        await model.spaces.show(.mail)
    }

    @Test func theCardMenuListsRustsContactsCommands() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await showingContacts(model)
        let rows = try #require(model.contacts.list?.rows)
        model.contacts.select(try #require(rows.first { $0.name.hasPrefix("Priya") }).id)
        try await until("Priya's page") {
            if case .person(let page) = model.contacts.page { page.name.hasPrefix("Priya") } else { false }
        }
        let card = model.contactsCommands(in: .card)
        let rust = mail.contactsCommands(marked: 0).filter { $0.menu == .message || $0.kind == .editCard }
        #expect(Set(card.map(\.title)) == Set(rust.map(\.title)), "Rust's words")
        for title in ["Edit Card", "New Message", "All Their Mail"] {
            #expect(card.contains { $0.title == tr(title) && $0.enabled }, "\(title) is on")
        }
        #expect(card.contains { ($0.title == "Add to VIPs" || $0.title == "Remove from VIPs") && $0.enabled })
        let file = try #require(model.contactsCommands(in: .file).first)
        #expect(file.title == "New Contact" && file.enabled)
        #expect(file.key?.command == true && file.key?.key == "n")
        let edit = model.contactsCommands(in: .edit)
        #expect(edit.contains { $0.kind == .find && $0.key?.key == "f" })
        #expect(edit.contains { $0.kind == .delete })
        await leaveContacts(model)
    }

    @Test func contactsCommandsAreOffWhileMailShows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        #expect(model.spaces.shown == .mail)
        #expect(!model.showsContacts)
        let all = [MainModel.ContactsMenu.file, .card, .edit].flatMap { model.contactsCommands(in: $0) }
        #expect(all.count == 7)
        #expect(all.allSatisfy { !$0.enabled }, "\(all)")
        await model.contacts.run(.newContact)
        #expect(model.contacts.form == nil, "a command that is off does nothing")
    }

    @Test func newContactOpensTheForm() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await showingContacts(model)
        await model.contacts.run(.newContact)
        try await until("the form") { model.contacts.form != nil }
        #expect(model.contacts.form?.isNew == true)
        // With the form up the person commands are off and New Contact stays.
        let card = model.contactsCommands(in: .card)
        #expect(card.allSatisfy { !$0.enabled })
        #expect(model.contactsCommands(in: .file).first?.enabled == true)
        await leaveContacts(model)
    }

    @Test func option3ShowsContacts() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let view = model.menu.calendarCommands(in: .view)
        let contacts = try #require(view.first { $0.kind == .showContacts })
        #expect(contacts.title == "Contacts")
        let key = try #require(contacts.key)
        #expect(key.option && key.key == "3", "Option-3 shows Contacts")
        for _ in 0..<300 {
            await model.spaces.refresh()
            if model.spaces.toggles.contains(where: { $0.kind == .contacts }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        await model.runCalendarCommand(.showContacts)
        #expect(model.spaces.shown == .contacts)
        await leaveContacts(model)
    }

    @Test func aPermissionEventAsksForTheAccount() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let gmail = try #require(try await mail.accounts().first).id
        model.engineChanged(.contactsNeedPermission(account: gmail))
        try await until("the question") { model.permission != nil }
        let ask = try #require(model.permission)
        #expect(ask.account == gmail)
        #expect(ask.heading.lowercased().contains("contacts"), "\(ask.heading)")
        model.dismissPermission()
    }

    @Test func cDoesNothingInAFormField() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await showingContacts(model)
        let rows = try #require(model.contacts.list?.rows)
        model.contacts.select(try #require(rows.first { $0.name.hasPrefix("Priya") }).id)
        try await until("Priya's page") {
            if case .person(let page) = model.contacts.page { page.name.hasPrefix("Priya") } else { false }
        }
        var wrote: [String] = []
        model.contacts.write = { _, address in wrote.append(address) }
        let c = press(8, "c")
        #expect(!model.letter(c, typing: true), "typing in a field is text")
        #expect(wrote.isEmpty)
        #expect(model.letter(c, typing: false), "C writes to the person on the page")
        #expect(wrote.count == 1)
        // With the form up C is not Contacts' either.
        await model.contacts.run(.editCard)
        try await until("the form") { model.contacts.form != nil }
        #expect(!model.contacts.letter(c, typing: false))
        #expect(wrote.count == 1)
        // The slash goes to the search, and a slash typed in a field stays text.
        let slash = press(44, "/")
        let asked = model.contacts.searchRequested
        #expect(!model.letter(slash, typing: true))
        #expect(model.letter(slash, typing: false))
        #expect(model.contacts.searchRequested == asked + 1)
        await leaveContacts(model)
    }

    @Test func calendarCommandsAreOffWhileMailShows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        #expect(model.spaces.shown == .mail)
        #expect(model.calendarCommandIsOn(.showCalendar), "the switch is always there")
        for kind: CalendarCommandKind in [.day, .week, .month, .agenda, .today, .goToDate, .refresh, .showDeclinedEvents] {
            #expect(!model.calendarCommandIsOn(kind), "\(kind) does nothing in Mail")
        }
        await model.runCalendarCommand(.goToDate)
        #expect(!model.calendar.dateAsked, "a command that is off runs nothing")
        await model.spaces.show(.calendar)
        defer { Task { await model.spaces.show(.mail) } }
        #expect(model.calendarCommandIsOn(.day))
        #expect(!model.calendarCommandIsOn(.delete), "no event has the focus")
        #expect(model.calendarCommandIsChecked(.showCalendar))
        await model.spaces.show(.mail)
    }

    @Test func showDeclinedEventsIsCheckedFromRust() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.spaces.show(.calendar)
        try await until("the bar") { model.calendar.bar != nil }
        #expect(!model.calendarCommandIsChecked(.showDeclinedEvents))
        await model.runCalendarCommand(.showDeclinedEvents)
        try await until("the check") { model.calendarCommandIsChecked(.showDeclinedEvents) }
        #expect(model.calendar.bar?.showDeclined == true, "the check is Rust's own answer")
        await model.runCalendarCommand(.showDeclinedEvents)
        try await until("the check to go") { !model.calendarCommandIsChecked(.showDeclinedEvents) }
        await model.spaces.show(.mail)
    }

    @Test func aRecordedKeyChangesTheMenuItem() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = try #require(model.menu.command(.archive)?.key)
        #expect(before.key == "a")
        let settings = try await mail.openSettings()
        let pane = try await settings.keyboard()
        let row = try #require(
            pane.sections.flatMap(\.rows).firstIndex { $0.title.lowercased().contains("archive") })
        _ = try await settings.recordKey(row: UInt32(row), press: press(16, "y", command: true))
        // Rust has the key, and the menu says so once the settings do.
        #expect(model.menu.command(.archive)?.key == before)
        let reads = model.menu.reads
        model.engineChanged(.settingsChanged(effects: [.shortcuts]))
        #expect(model.menu.reads == reads + 1)
        let after = try #require(model.menu.command(.archive)?.key)
        #expect(after.key == "y")
        #expect(after.command && !after.option)
        // A setting that moves no key leaves the menu alone.
        model.engineChanged(.settingsChanged(effects: [.theme]))
        #expect(model.menu.reads == reads + 1)
        _ = try await settings.resetKeys()
    }

    @Test func theLetterEArchivesWhenNoFieldHasFocus() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let settings = try await mail.openSettings()
        _ = try await settings.setChoice(key: "shortcut-preset", index: 1)
        defer { Task { _ = try? await settings.setChoice(key: "shortcut-preset", index: 0) } }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let first = model.rows[0].key
        model.select(thread: first)
        try await until("the conversation") { model.page != nil }
        #expect(model.letter(press(14, "e"), typing: false))
        try await until("the row to leave") { !model.rows.contains { $0.key == first } }
    }

    @Test func theLetterLOpensTheLabelsAndVMovesTheMail() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let settings = try await mail.openSettings()
        _ = try await settings.setChoice(key: "shortcut-preset", index: 1)
        defer { Task { _ = try? await settings.setChoice(key: "shortcut-preset", index: 0) } }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let first = model.rows[0].key
        model.select(thread: first)
        try await until("the conversation") { model.page != nil }
        #expect(model.letter(press(37, "l"), typing: false))
        try await until("the picker for L") { model.filing != nil }
        #expect(model.selection == first)
        model.endFiling()
        // V is Move to: what is picked takes the mail out of the Inbox.
        #expect(model.letter(press(9, "v"), typing: false))
        try await until("the picker for V") { model.filing?.data != nil }
        let picker = try #require(model.filing)
        await picker.search("Receipts")
        await picker.createAndApply()
        try await until("the row to leave") { !model.rows.contains { $0.key == first } }
    }

    @Test func aLetterInTheSearchFieldTypes() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let settings = try await mail.openSettings()
        _ = try await settings.setChoice(key: "shortcut-preset", index: 1)
        defer { Task { _ = try? await settings.setChoice(key: "shortcut-preset", index: 0) } }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let first = model.rows[0].key
        model.select(thread: first)
        try await until("the conversation") { model.page != nil }
        // The field has the focus: the press is the text's, and nothing moves.
        #expect(!model.letter(press(14, "e"), typing: true))
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.rows.contains { $0.key == first })
        // What counts as a field is the text views that take text.
        let field = NSTextView()
        field.isEditable = true
        #expect(LetterKeys.typing(field))
        let reader = NSTextView()
        reader.isEditable = false
        #expect(!LetterKeys.typing(reader))
        #expect(!LetterKeys.typing(nil))
    }

    @Test func lettersStayOffThePageUnderAPopover() async throws {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let view = NSView(frame: window.contentLayoutRect)
        window.contentView = view
        #expect(!LetterKeys.takesLetters(window), "not the main window")
        window.identifier = NSUserInterfaceItemIdentifier("main-1")
        window.orderFront(nil)
        defer { window.close() }
        #expect(LetterKeys.takesLetters(window))
        let popover = NSPopover()
        popover.animates = false
        popover.contentViewController = NSViewController()
        popover.contentViewController?.view = NSView(frame: NSRect(x: 0, y: 0, width: 80, height: 40))
        popover.show(relativeTo: view.bounds, of: view, preferredEdge: .minY)
        #expect(window.childWindows?.isEmpty == false)
        #expect(!LetterKeys.takesLetters(window), "\(window.childWindows?.map { $0.accessibilityRole() as Any } ?? [])")
        popover.close()
        try await until("the popover to go") { LetterKeys.takesLetters(window) }
    }

    @Test func theBadgeFollowsUnreadChanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var shown: [UInt32] = []
        model.badge = { shown.append($0) }
        model.engineChanged(.unreadChanged(allInboxes: 7))
        model.engineChanged(.unreadChanged(allInboxes: 0))
        #expect(shown == [7, 0])
        #expect(Dock.badgeLabel(7) == "7")
        #expect(Dock.badgeLabel(0) == "")
    }

    @Test func theDockMenuListsEachInbox() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var rows: [DockRowData] = []
        try await until("an inbox in the Dock menu") {
            Task { rows = (try? await mail.dockMenu()) ?? rows }
            return rows.contains { $0.kind == .inbox }
        }
        let menu = Dock.menu(rows) { _ in }
        #expect(menu.items.map(\.title) == rows.map(\.title))
        #expect(menu.items.last?.title == tr("Check for Mail"))
        // A row Rust turned off is off in the menu too.
        // AppKit validates a menu as it opens; that must not turn a row on.
        menu.update()
        #expect(zip(menu.items, rows).allSatisfy { $0.isEnabled == $1.enabled })
        let off = Dock.menu([DockRowData(kind: .noUnread, title: "No unread mail", account: nil, enabled: false)]) { _ in }
        off.update()
        #expect(off.items.first?.isEnabled == false)
    }

    @Test func aKeyRustNamesBecomesAMenuKey() {
        func shortcut(_ name: String, shift: Bool = false) -> KeyboardShortcut? {
            keyboardShortcut(KeyEquivalentData(key: name, command: true, shift: shift, option: false))
        }
        #expect(shortcut("Delete")?.key == .delete)
        #expect(shortcut("Return")?.key == .return)
        #expect(shortcut("Left")?.key == .leftArrow)
        #expect(shortcut("r", shift: true)?.modifiers == [.command, .shift])
        #expect(shortcut("F5")?.key == KeyEquivalent(Character(Unicode.Scalar(0xF708)!)))
        #expect(shortcut("Hyper") == nil)
        #expect(keyboardShortcut(nil) == nil)
    }

    @Test func aMessageWindowOffersWhatItCanDo() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        let window = model.messageModel(for: model.rows[0].key)
        defer { window.stop() }
        #expect(window.menuIsOn(.reply))
        #expect(!window.menuIsOn(.mute))
        #expect(!window.menuIsOn(.openWindow))
    }

    /// A draft Rust took out of the outbox is the only copy of the message,
    /// so its composer starts unsaved and closing it does not discard it.
    @Test func aDraftFromTheOutboxOpensUnsaved() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let draft = try await core.mail.blank(account: nil)
        core.main.reopen(draft)
        #expect(core.pending[draft.composer]?.unsaved == true)
        let plain = try await core.mail.blank(account: nil)
        core.main.compose(plain)
        #expect(core.pending[plain.composer]?.unsaved == false)
    }

    /// A draft the core wrote and never saved is the only copy of it, so
    /// the composer opens unsaved; one it saved opens like any draft.
    @Test func aDraftFromRustOpensAComposerUnsaved() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let fresh = try await core.mail.blank(account: nil)
        core.sending.apply(.compose(fresh))
        #expect(core.pending[fresh.composer]?.unsaved == true)
        var saved = try await core.mail.blank(account: nil)
        saved.draftId = "assistant-draft"
        core.sending.apply(.compose(saved))
        #expect(core.pending[saved.composer]?.unsaved == false)
    }

    /// Undo would change a message on its way out behind the writer's back.
    @Test func undoLeavesATextThatTakesNoKeysAlone() {
        let text = NSTextView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        text.allowsUndo = true
        let window = NSWindow(
            contentRect: text.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = text
        text.insertText("words", replacementRange: NSRange(location: 0, length: 0))
        #expect(UndoRoute.manager(for: text)?.canUndo == true)
        text.isEditable = false
        #expect(UndoRoute.manager(for: text) == nil)
        text.isEditable = true
        UndoRoute.manager(for: text)?.undo()
        #expect(text.string == "")
        #expect(UndoRoute.manager(for: nil) == nil)
    }


    @Test func undoInAComposerLeavesTheMainWindowsActionAlone() {
        // A composer with its own Undo uses it.
        #expect(UndoRoute.route(windowCanUndo: true, mainWindowIsKey: false) == .window)
        #expect(UndoRoute.route(windowCanUndo: true, mainWindowIsKey: true) == .window)
        // A composer or a message window with nothing to undo does nothing.
        #expect(UndoRoute.route(windowCanUndo: false, mainWindowIsKey: false) == .nothing)
        // The main window takes back its last mail action.
        #expect(UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true) == .mail)
    }

    @Test func undoInTheMenuTakesTheLastTaskChangeBackOnlyWhileTasksShows() {
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true, tasksCanUndo: true) == .tasks)
        #expect(
            UndoRoute.route(windowCanUndo: true, mainWindowIsKey: true, tasksCanUndo: true) == .window)
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: false, tasksCanUndo: true) == .nothing)
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true, actionCanUndo: false) == .nothing)
    }

    @Test func undoInTheMenuTakesTheLastContactChangeBackOnlyWhileContactsShows() {
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true, contactsCanUndo: true)
                == .contacts)
        // A text field's own Undo still comes first, and another window
        // never takes it.
        #expect(
            UndoRoute.route(windowCanUndo: true, mainWindowIsKey: true, contactsCanUndo: true)
                == .window)
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: false, contactsCanUndo: true)
                == .nothing)
        // Without an offer the mail action stays what Undo takes back.
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true, contactsCanUndo: false)
                == .mail)
    }

    @Test func undoInTheMenuTakesTheCalendarsChangeBackOnlyWhileTheCalendarShows() {
        // The calendar's own change is what Undo takes back while it shows.
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: true, calendarCanUndo: true)
                == .calendar)
        // A text field's own Undo still comes first.
        #expect(
            UndoRoute.route(windowCanUndo: true, mainWindowIsKey: true, calendarCanUndo: true)
                == .window)
        // Another window never takes it.
        #expect(
            UndoRoute.route(windowCanUndo: false, mainWindowIsKey: false, calendarCanUndo: true)
                == .nothing)
    }

    @Test func theFormatMenuActsOnTheKeyComposer() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let key = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        let other = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { key.stop(); other.stop() }
        for model in [key, other] {
            model.body.insertText("some words")
            model.body.select(NSRange(location: 0, length: 4))
        }
        // The menu holds the composer in front, which is the only one it changes.
        key.run(.bold)
        key.run(.heading2)
        #expect(key.isOn(.bold) && key.isOn(.heading2))
        #expect(!other.isOn(.bold) && !other.isOn(.heading2))
        key.run(.clear)
        #expect(!key.isOn(.bold) && key.isOn(.paragraph))
        key.run(.link)
        #expect(key.linkRequested && !other.linkRequested)
        // A message that is going has nothing to format.
        #expect(key.canFormat)
        // Every command has words and an item in the menu.
        #expect(FormatCommand.allCases.allSatisfy { !$0.title.isEmpty })
    }
}
