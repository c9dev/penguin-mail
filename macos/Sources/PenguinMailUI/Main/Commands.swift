import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One thing the main window can do to the conversation shown or to the
/// mailbox, as a toolbar button and a keyboard shortcut. Rust decides what
/// each does; this names it, labels it and says when it applies.
enum MainAction: CaseIterable, Identifiable {
    case newMessage, reply, replyAll, forward, archive, trash, junk, flag, readState

    var id: Self { self }

    /// The command Rust words and gates for this action; none for a new
    /// message, which needs no conversation.
    var command: CommandId? {
        switch self {
        case .newMessage: nil
        case .reply: .reply
        case .replyAll: .replyAll
        case .forward: .forward
        case .archive: .archive
        case .trash: .trash
        case .junk: .junk
        case .flag: .toggleFlag
        case .readState: .toggleRead
        }
    }

    /// Rust's words for the rows selected: Delete Forever in a Trash, Not
    /// Junk in Junk, Unflag when every row is flagged.
    @MainActor func title(_ model: MainModel) -> String {
        let flags = model.flags(for: nil)
        let fallback = title(flagged: flags.flagged, unread: flags.unread)
        if self == .trash, model.commands.isOn(.deleteForever) {
            return model.commands.title(.deleteForever, or: fallback)
        }
        return command.map { model.commands.title($0, or: fallback) } ?? fallback
    }

    @MainActor func symbol(_ model: MainModel) -> String {
        let flags = model.flags(for: nil)
        return symbol(flagged: flags.flagged, unread: flags.unread)
    }

    /// The words for a conversation flagged or not, read or not.
    func title(flagged: Bool, unread: Bool) -> String {
        switch self {
        case .newMessage: tr("New Message")
        case .reply: tr("Reply")
        case .replyAll: tr("Reply All")
        case .forward: tr("Forward")
        case .archive: tr("Archive")
        case .trash: tr("Move to Trash")
        case .junk: tr("Junk")
        case .flag: flagged ? tr("Unflag") : tr("Flag")
        case .readState: unread ? tr("Mark as Read") : tr("Mark as Unread")
        }
    }

    func symbol(flagged: Bool, unread: Bool) -> String {
        switch self {
        case .newMessage: "square.and.pencil"
        case .reply: "arrowshape.turn.up.left"
        case .replyAll: "arrowshape.turn.up.left.2"
        case .forward: "arrowshape.turn.up.right"
        case .archive: "archivebox"
        case .trash: "trash"
        case .junk: "xmark.bin"
        case .flag: flagged ? "flag.slash" : "flag"
        case .readState: unread ? "envelope.open" : "envelope.badge"
        }
    }

    /// New Message keeps Command-N here. The rest take their keys from
    /// Rust through the menu bar, so a key the person recorded moves with
    /// the menu item and no button here fights it.
    var shortcut: KeyboardShortcut? {
        self == .newMessage ? KeyboardShortcut("n", modifiers: .command) : nil
    }

    /// A new message needs no conversation; the rest act on the one shown.
    @MainActor func isEnabled(_ model: MainModel) -> Bool {
        guard let command else { return true }
        // Before Rust's first answer the buttons follow the selection.
        if model.commands.states.isEmpty { return model.hasTarget }
        // In a Trash the Delete button erases for good.
        if self == .trash { return model.commands.isOn(.trash) || model.commands.isOn(.deleteForever) }
        return model.commands.isOn(command)
    }

    /// Runs the action on the conversation `key` names, or the one shown.
    @MainActor func run(_ model: MainModel, on key: ThreadKey? = nil) async {
        switch self {
        case .newMessage: await model.newMessage()
        case .reply: await model.respond(.reply, to: key)
        case .replyAll: await model.respond(.replyAll, to: key)
        case .forward: await model.respond(.forward, to: key)
        case .archive: await model.perform(.archive, on: key)
        case .trash:
            await model.perform(model.commands.isOn(.deleteForever) ? .deleteForever : .trash, on: key)
        case .junk: await model.perform(.junk, on: key)
        case .flag: await model.perform(.toggleFlag, on: key)
        case .readState:
            await model.perform(model.flags(for: key).unread ? .markRead : .markUnread, on: key)
        }
    }
}

/// A row's menu in the list, in Mail's order, holding only what the
/// window can do. It acts on the row clicked, which need not be the one
/// shown, or on the whole selection when the row is in it.
enum RowMenu: Hashable {
    case openInWindow
    case action(MainAction)
    case flagColors
    case mute
    case remind
    case moveTo
    case deleteForever
    case dismissFollowUp
    case divider

    static let entries: [RowMenu] = [
        .openInWindow, .action(.reply), .action(.replyAll), .action(.forward), .divider,
        .action(.readState), .action(.flag), .flagColors, .mute, .remind, .moveTo, .divider,
        .action(.archive), .action(.junk), .action(.trash), .deleteForever, .dismissFollowUp,
    ]

    /// The entry's words for a row flagged or not, read or not, in the
    /// mailbox Rust words; none for a divider, a submenu or an entry that
    /// does not apply here.
    @MainActor func title(flagged: Bool, unread: Bool, in model: MainModel) -> String? {
        switch self {
        case .openInWindow: return tr("Open in New Window")
        case .action(let action):
            let fallback = action.title(flagged: flagged, unread: unread)
            // Mailbox words come from Rust; the marks of the row clicked
            // come from the row.
            switch action {
            case .trash:
                // In a Trash Delete is Delete Forever, which has its own entry.
                if !model.commands.states.isEmpty && !model.commands.isOn(.trash) { return nil }
                // In Follow Up Delete is Dismiss Follow-Up, which has one too.
                if model.commands.isOn(.dismissFollowUp) { return nil }
                return model.commands.title(.trash, or: fallback)
            case .junk:
                return model.commands.title(.junk, or: fallback)
            default: return fallback
            }
        case .mute: return model.commands.title(.mute, or: tr("Mute"))
        case .remind: return model.commands.title(.remind, or: tr("Remind Me"))
        case .moveTo: return model.commands.title(.moveTo, or: tr("Move to"))
        case .flagColors: return tr("Flag Color")
        case .deleteForever:
            return model.commands.isOn(.deleteForever) ? model.commands.title(.deleteForever, or: tr("Delete Forever")) : nil
        case .dismissFollowUp:
            return model.commands.isOn(.dismissFollowUp) ? model.commands.title(.dismissFollowUp, or: tr("Dismiss Follow-Up")) : nil
        case .divider: return nil
        }
    }

    /// Whether the entry is a divider, which has no title.
    var isDivider: Bool { self == .divider }

    @MainActor static func run(_ entry: RowMenu, on key: ThreadKey, in model: MainModel) async {
        switch entry {
        case .openInWindow: model.openInWindow(key)
        case .action(let action): await action.run(model, on: key)
        case .mute: await model.perform(.mute, on: key)
        case .remind: model.beginRemind(on: key)
        case .moveTo: await model.beginFiling(on: key, moving: true)
        case .deleteForever: await model.perform(.deleteForever, on: key)
        case .dismissFollowUp: await model.perform(.dismissFollowUp, on: key)
        case .flagColors, .divider: break
        }
    }
}

/// One of the seven colors a flag takes, named for the person and for
/// VoiceOver.
struct FlagChoice: Identifiable {
    let kind: FlagColorKind
    let name: String
    var id: String { name }

    static var all: [FlagChoice] {
        [
            FlagChoice(kind: .red, name: tr("Red")), FlagChoice(kind: .orange, name: tr("Orange")),
            FlagChoice(kind: .yellow, name: tr("Yellow")), FlagChoice(kind: .green, name: tr("Green")),
            FlagChoice(kind: .blue, name: tr("Blue")), FlagChoice(kind: .purple, name: tr("Purple")),
            FlagChoice(kind: .gray, name: tr("Gray")),
        ]
    }
}

/// The seven colors and Clear Flag, for the toolbar's flag menu and a
/// row's menu alike.
struct FlagColorItems: View {
    let model: MainModel
    var key: ThreadKey?

    var body: some View {
        ForEach(FlagChoice.all) { choice in
            Button {
                Task { await model.perform(.flagColor(color: choice.kind), on: key) }
            } label: {
                Label(choice.name, systemImage: "flag.fill")
                    .foregroundStyle(FlagTint.color(choice.kind))
            }
            .accessibilityLabel(choice.name)
        }
        Divider()
        Button(model.commands.title(.clearFlag, or: tr("Clear Flag"))) {
            Task { await model.perform(.clearFlag, on: key) }
        }
    }
}

/// The toolbar over the message list, as Mail keeps it there: New Message,
/// and the buttons for the selection that are used less (Mark as Read or
/// Unread, Label, Categorize Sender). They sit over their own column so the
/// one over the conversation has room for the answers, the flag and a search
/// field that stays open; the system folds the search field into a button
/// once the buttons leave it no room.
struct ListToolbar: ToolbarContent {
    let model: MainModel

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            mainButton(.newMessage, model)
            if model.showsDrafts {
                Button {
                    Task { await model.editDraft() }
                } label: {
                    Label(tr("Edit"), systemImage: "square.and.pencil")
                }
                .disabled(model.selection == nil)
                .help(tr("Edit"))
                .accessibilityLabel(tr("Edit"))
            }
        }
        ToolbarSpacer(.fixed, placement: .primaryAction)
        ToolbarItem(placement: .primaryAction) { mainButton(.readState, model) }
        ToolbarItem(placement: .primaryAction) { FilingButton(model: model) }
        ToolbarItem(placement: .primaryAction) { CategorizeSenderMenu(model: model) }
    }
}

/// The toolbar over the open conversation, in Mail's order: the answers,
/// what files the conversation away, the flag, Add Task, then the assistant. A window
/// too narrow for all of them pushes the last behind the double arrow
/// first. It is not customizable: a customizable toolbar in the mail space
/// and plain ones in the calendar and contacts spaces of the same window
/// crash AppKit's toolbar layout when the window changes space. Every button
/// is an icon, so each carries the words VoiceOver reads and the tooltip.
struct MainToolbar: ToolbarContent {
    let model: MainModel

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.reply, .replyAll, .forward]) { mainButton($0, model) }
        }
        ToolbarSpacer(.fixed, placement: .primaryAction)
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.archive, .trash, .junk]) { mainButton($0, model) }
        }
        ToolbarSpacer(.fixed, placement: .primaryAction)
        ToolbarItemGroup(placement: .primaryAction) {
            mainButton(.flag, model)
            Menu {
                FlagColorItems(model: model)
            } label: {
                Label(tr("Flag Color"), systemImage: "flag.badge.ellipsis")
            }
            .disabled(!model.commands.isOn(.flagColor))
            .help(tr("Flag Color"))
            .accessibilityLabel(tr("Flag Color"))
            // Only mail of an account with tags offers them, as in GTK.
            if model.commands.isOn(.tag) || model.filingTags {
                TagsButton(model: model)
            }
        }
        ToolbarSpacer(.fixed, placement: .primaryAction)
        if model.menu.command(.addTask) != nil {
            ToolbarItem(placement: .primaryAction) {
                AddTaskButton(
                    conversation: model.conversation,
                    enabled: model.commands.states.isEmpty ? model.hasTarget : model.commands.isOn(.addTask))
            }
            ToolbarSpacer(.fixed, placement: .primaryAction)
        }
        // Summarize and Explain beside the assistant that answers them: a
        // row of their own over the conversation took a line of its mail.
        ToolbarItemGroup(placement: .primaryAction) {
            AssistantToggle(model: model.assistant)
            ForEach(AnalysisKind.allCases, id: \.self) { kind in
                AnalysisButton(
                    kind: kind, title: model.assistant.title(of: kind),
                    enabled: model.conversation.key != nil
                ) { Task { await model.assistant.analyze(kind) } }
            }
        }
    }
}

@MainActor private func mainButton(_ action: MainAction, _ model: MainModel) -> some View {
    ActionButton(
        action: action, title: action.title(model), symbol: action.symbol(model),
        enabled: action.isEnabled(model)
    ) { await action.run(model) }
}

/// A message window's toolbar: the main window's, less New Message and
/// Mark as Read or Unread, acting on the conversation the window holds.
struct MessageToolbar: ToolbarContent {
    let model: MessageModel

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.archive, .trash, .junk]) { button($0) }
        }
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.reply, .replyAll, .forward]) { button($0) }
        }
        ToolbarItem(placement: .primaryAction) { button(.flag) }
        if model.taskMenu?.command(.addTask) != nil {
            ToolbarItem(placement: .primaryAction) {
                AddTaskButton(conversation: model.conversation, enabled: true)
            }
        }
        if model.canAnalyze {
            ToolbarItemGroup(placement: .primaryAction) {
                ForEach(AnalysisKind.allCases, id: \.self) { kind in
                    AnalysisButton(kind: kind, title: model.analysisTitle(kind), enabled: true) {
                        model.analyze?(kind)
                    }
                }
            }
        }
    }

    private func button(_ action: MainAction) -> some View {
        ActionButton(
            action: action, title: action.title(flagged: model.flagged, unread: false),
            symbol: action.symbol(flagged: model.flagged, unread: false), enabled: true
        ) {
            switch action {
            case .reply: await model.respond(.reply)
            case .replyAll: await model.respond(.replyAll)
            case .forward: await model.respond(.forward)
            case .archive: await model.perform(.archive)
            case .trash: await model.perform(.trash)
            case .junk: await model.perform(.junk)
            case .flag: await model.perform(.toggleFlag)
            case .newMessage, .readState: break
            }
        }
    }
}

/// One toolbar button. Every one is an icon, so each carries the words
/// VoiceOver reads and the tooltip.
private struct ActionButton: View {
    let action: MainAction
    let title: String
    let symbol: String
    let enabled: Bool
    let run: @MainActor () async -> Void

    var body: some View {
        Button {
            Task { await run() }
        } label: {
            Label(title, systemImage: symbol)
        }
        .optionalShortcut(action.shortcut)
        .disabled(!enabled)
        .help(title)
        .accessibilityLabel(title)
    }
}

extension View {
    /// A key equivalent when there is one.
    @ViewBuilder fileprivate func optionalShortcut(_ shortcut: KeyboardShortcut?) -> some View {
        if let shortcut { keyboardShortcut(shortcut) } else { self }
    }
}

extension AnalysisKind: CaseIterable {
    public static var allCases: [AnalysisKind] { [.summarize, .explain] }
}

/// Summarize or Explain in a toolbar: an icon, with Rust's words for the
/// tooltip and VoiceOver. It waits, dimmed, until those have been read.
struct AnalysisButton: View {
    let kind: AnalysisKind
    let title: String?
    let enabled: Bool
    let run: () -> Void

    var body: some View {
        Button(action: run) { Label(title ?? "", systemImage: Self.symbol(kind)) }
            .disabled(!enabled || title == nil)
            .help(title ?? "")
            .accessibilityLabel(title ?? "")
    }

    static func symbol(_ kind: AnalysisKind) -> String {
        switch kind {
        case .summarize: "text.line.3.summary"
        case .explain: "questionmark.bubble"
        }
    }
}

/// The toolbar's Assistant button: shows or hides the assistant, and says
/// whether it shows.
struct AssistantToggle: View {
    let model: AssistantModel

    var body: some View {
        Button {
            model.toggle()
        } label: {
            Label(tr("Assistant"), systemImage: "sparkles")
        }
        .help(tr("Assistant"))
        .accessibilityLabel(tr("Assistant"))
        .accessibilityAddTraits(model.place == .hidden ? [] : .isSelected)
    }
}
