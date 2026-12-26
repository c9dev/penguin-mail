import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// The menu bar's mail commands. Rust offers each one with its words and
/// its key; the window in front is what they act on, and says whether each
/// applies to the selection.
struct MenuBar: Commands {
    let core: AppCore?
    @FocusedValue(\.menuTarget) private var target
    @FocusedValue(\.composeModel) private var composer

    /// SwiftUI's builder takes ten commands at most (older runners fail on
    /// more), so the menus come in two halves.
    var body: some Commands {
        fileAndEditMenus
        otherMenus
    }

    @CommandsBuilder private var fileAndEditMenus: some Commands {
        // Print and Export sit where Mail has them, in File.
        CommandGroup(replacing: .printItem) {
            items(.file)
        }
        // Undo goes to a text field that has something to take back, as in
        // any Mac app, and otherwise takes back the last mail action, as its
        // toast's Undo does, but only from the main window: a composer or a
        // message window with nothing to undo leaves that action alone.
        CommandGroup(replacing: .undoRedo) {
            Button(tr("Undo")) {
                let manager = UndoRoute.manager(for: NSApp.keyWindow?.firstResponder)
                switch UndoRoute.route(
                    windowCanUndo: manager?.canUndo == true, mainWindowIsKey: target is MainModel,
                    calendarCanUndo: (target as? MainModel)?.calendarCanUndo == true,
                    contactsCanUndo: (target as? MainModel)?.contactsCanUndo == true,
                    tasksCanUndo: (target as? MainModel)?.tasksCanUndo == true,
                    actionCanUndo: (target as? MainModel)?.actionCanUndo == true)
                {
                case .window: manager?.undo()
                case .calendar:
                    if let core { Task { await core.main.eventChanges.undo() } }
                case .contacts:
                    if let core { Task { await core.main.contacts.undo() } }
                case .tasks:
                    if let core { Task { await core.main.tasks.undo() } }
                case .mail:
                    if let core { Task { await core.main.undoLast() } }
                case .nothing: break
                }
            }
            .keyboardShortcut("z", modifiers: .command)
            Button(tr("Redo")) {
                if let manager = UndoRoute.manager(for: NSApp.keyWindow?.firstResponder), manager.canRedo {
                    manager.redo()
                }
            }
            .keyboardShortcut("z", modifiers: [.command, .shift])
        }
        // Save sits where Mail has it: Save Draft, on the composer in front.
        CommandGroup(replacing: .saveItem) {
            Button(tr("Save Draft")) { Task { await composer?.saveDraft() } }
                .keyboardShortcut("s")
                .disabled(composer == nil)
        }
        // Find in the conversation, beside the text editing commands.
        CommandGroup(after: .textEditing) {
            // Command-F is the search of the space on screen while another
            // one than Mail shows.
            Button(tr("Find in the conversation")) { run(.open) }
                .keyboardShortcut("f")
                .disabled(!showsConversation)
            Button(tr("Next Match")) { run(.next) }
                .keyboardShortcut("g")
                .disabled(!showsConversation)
            Button(tr("Previous Match")) { run(.previous) }
                .keyboardShortcut("g", modifiers: [.command, .shift])
                .disabled(!showsConversation)
        }
        CommandGroup(after: .toolbar) {
            // Named, and keyed, by Rust's shortcut table.
            if let core {
                Button(core.main.menu.assistant.title) { core.main.assistant.toggle() }
                    .optionalShortcut(keyboardShortcut(core.main.menu.assistant.key))
                    .disabled(core.main.needsWelcome)
            }
            // Summarize and Explain take the words of the two suggestions.
            if let core {
                ForEach(AnalysisKind.allCases, id: \.self) { kind in
                    if let title = core.main.assistant.title(of: kind) {
                        Button(title) { Task { await core.main.assistant.analyze(kind) } }
                            .disabled(core.main.needsWelcome || core.main.selection == nil)
                    }
                }
            }
            items(.view)
            calendarItems(.view)
            textSizeItems()
        }
        CommandGroup(after: .newItem) {
            calendarItems(.file)
            contactsItems(.file)
        }
    }

    @CommandsBuilder private var otherMenus: some Commands {
        CommandGroup(after: .pasteboard) {
            calendarItems(.edit)
            contactsItems(.edit)
        }
        // Contacts.app's Card menu: the commands about the person shown.
        // It is there while Contacts shows.
        if core?.main.showsContacts == true {
            CommandMenu(tr("Card")) {
                contactsItems(.card)
            }
        }
        CommandMenu(tr("Format")) {
            FormatItems(model: composer)
        }
        CommandMenu(tr("Mailbox")) {
            mailboxItems()
        }
        CommandMenu(tr("Message")) {
            items(.message)
            flagColorItems()
            messageActionItems()
        }
        CommandGroup(after: .newItem) {
            Button(tr("Check for Mail")) { core?.mail.checkMail(account: nil) }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(core == nil)
        }
        // Mail has no help book here; the keys are in Settings, where they
        // can be changed.
        CommandGroup(replacing: .help) {
            Button(tr("Keyboard Shortcuts")) { core?.openSettings(.keyboard) }
                .keyboardShortcut("?", modifiers: .command)
                .disabled(core == nil)
        }
    }

    @ViewBuilder private func items(_ menu: MenuKind) -> some View {
        if let model = core?.main.menu {
            ForEach(model.commands(in: menu), id: \.id) { command in
                Button(title(command)) {
                    guard let target else { return }
                    Task { await target.menuRun(command.id) }
                }
                .optionalShortcut(keyboardShortcut(command.key))
                .disabled(!(target?.menuIsOn(command.id) ?? false))
            }
        }
    }

    /// The first mailboxes of the sidebar, with the keys Rust's table gives
    /// their places.
    @ViewBuilder private func mailboxItems() -> some View {
        if let main = core?.main {
            ForEach(main.numberedMailboxes, id: \.place) { row in
                Button(row.title) { Task { await main.goTo(row.mailbox) } }
                    .optionalShortcut(keyboardShortcut(row.key))
                    .disabled(!(target is MainModel))
            }
        }
    }

    /// Flag Color: the seven colors with Rust's names and chords
    /// (Option-Command-1 to 7, as in Mail), then Clear Flag.
    @ViewBuilder private func flagColorItems() -> some View {
        if let model = core?.main.menu, !model.flagColorCommands.isEmpty {
            Menu(tr("Flag Color")) {
                ForEach(model.flagColorCommands, id: \.title) { command in
                    Button(command.title) {
                        guard let target else { return }
                        Task { await target.menuFlagColor(command.color) }
                    }
                    .optionalShortcut(keyboardShortcut(command.key))
                }
                Divider()
                Button(tr("Clear Flag")) {
                    guard let target else { return }
                    Task { await target.menuFlagColor(nil) }
                }
            }
            .disabled(!(target?.menuFlagColorIsOn ?? false))
        }
    }

    /// The person's own message actions, which Settings > Reading keeps.
    @ViewBuilder private func messageActionItems() -> some View {
        if let names = core?.main.menu.messageActions, !names.isEmpty {
            Divider()
            ForEach(names, id: \.self) { name in
                Button(name) {
                    guard let target else { return }
                    Task { await target.menuRunAction(name) }
                }
                .disabled(!(target?.menuRunsActions ?? false))
            }
        }
    }

    /// Make Text Bigger, Smaller and Normal, with Rust's words and chords.
    /// They size the page of the conversation shown, and are off with none.
    @ViewBuilder private func textSizeItems() -> some View {
        if let model = core?.main.menu {
            ForEach(model.textSizeCommands, id: \.step) { command in
                Button(command.title) {
                    guard let target else { return }
                    Task { await target.menuStepTextSize(command.step) }
                }
                .optionalShortcut(keyboardShortcut(command.key))
                .disabled(!showsConversation)
            }
        }
    }

    /// The calendar's commands of `menu`, with Rust's words and chords. Mail
    /// has no way to run them, so the main window's model is the target.
    @ViewBuilder private func calendarItems(_ menu: MenuKind) -> some View {
        if let main = core?.main {
            ForEach(main.menu.calendarCommands(in: menu), id: \.kind) { command in
                Toggle(
                    command.title,
                    isOn: Binding(
                        get: { main.calendarCommandIsChecked(command.kind) },
                        set: { _ in Task { await main.runCalendarCommand(command.kind) } })
                )
                .optionalShortcut(keyboardShortcut(command.key))
                // Only with the main window in front: Option-2 typed in a
                // composer is a character, not the switch.
                .disabled(!(target is MainModel) || !main.calendarCommandIsOn(command.kind))
            }
        }
    }

    /// Contacts' commands of `menu`, with Rust's words, chords and which are
    /// on. They act on the main window's Contacts, whichever window is in
    /// front: with none in front they are off.
    @ViewBuilder private func contactsItems(_ menu: MainModel.ContactsMenu) -> some View {
        if let main = core?.main {
            ForEach(main.contactsCommands(in: menu), id: \.kind) { command in
                Button(command.title) { Task { await main.contacts.run(command.kind) } }
                    .optionalShortcut(keyboardShortcut(command.key))
                    .disabled(!(target is MainModel) || !command.enabled)
            }
        }
    }

    /// Whether the window in front shows a conversation: a message window
    /// does, the main window only while Mail shows.
    private var showsConversation: Bool {
        guard let target else { return false }
        return (target as? MainModel)?.showsMail ?? true
    }

    private func title(_ command: MenuCommandData) -> String {
        target?.menuTitle(command.id, or: command.title) ?? command.title
    }

    private func run(_ step: FindStep) {
        guard let target else { return }
        Task { await target.menuFind(step) }
    }
}

extension View {
    @ViewBuilder func optionalShortcut(_ shortcut: KeyboardShortcut?) -> some View {
        if let shortcut { keyboardShortcut(shortcut) } else { self }
    }
}
