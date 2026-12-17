import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One thing the main window can do to the conversation shown or to the
/// mailbox, as a toolbar button and a keyboard shortcut. Rust decides what
/// each does; this names it, labels it and says when it applies.
enum MainAction: CaseIterable, Identifiable {
    case newMessage, reply, replyAll, forward, archive, trash, flag, readState

    var id: Self { self }

    @MainActor func title(_ model: MainModel) -> String {
        title(flagged: model.selectedRow?.flagged == true, unread: model.selectedRow?.unread == true)
    }

    @MainActor func symbol(_ model: MainModel) -> String {
        symbol(flagged: model.selectedRow?.flagged == true, unread: model.selectedRow?.unread == true)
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
        case .flag: flagged ? "flag.slash" : "flag"
        case .readState: unread ? "envelope.open" : "envelope.badge"
        }
    }

    var shortcut: KeyboardShortcut {
        switch self {
        case .newMessage: KeyboardShortcut("n", modifiers: .command)
        case .reply: KeyboardShortcut("r", modifiers: .command)
        case .replyAll: KeyboardShortcut("r", modifiers: [.command, .shift])
        case .forward: KeyboardShortcut("f", modifiers: [.command, .shift])
        case .archive: KeyboardShortcut("a", modifiers: [.command, .control])
        case .trash: KeyboardShortcut(.delete, modifiers: .command)
        case .flag: KeyboardShortcut("l", modifiers: [.command, .shift])
        case .readState: KeyboardShortcut("u", modifiers: [.command, .shift])
        }
    }

    /// A new message needs no conversation; the rest act on the one shown.
    @MainActor func isEnabled(_ model: MainModel) -> Bool {
        self == .newMessage || model.selection != nil
    }

    /// Runs the action on the conversation `key` names, or the one shown.
    @MainActor func run(_ model: MainModel, on key: ThreadKey? = nil) async {
        switch self {
        case .newMessage: await model.newMessage()
        case .reply: await model.respond(.reply, to: key)
        case .replyAll: await model.respond(.replyAll, to: key)
        case .forward: await model.respond(.forward, to: key)
        case .archive: await model.perform(.archive, on: key)
        case .trash: await model.perform(.trash, on: key)
        case .flag: await model.perform(.toggleFlag, on: key)
        case .readState:
            let row = key.flatMap(model.row) ?? model.selectedRow
            await model.perform(row?.unread == true ? .markRead : .markUnread, on: key)
        }
    }
}

/// A row's menu in the list, in Mail's order, holding only what the
/// window can do. It acts on the row clicked, which need not be the one
/// shown.
enum RowMenu: Hashable {
    case openInWindow
    case action(MainAction)
    case divider

    static let entries: [RowMenu] = [
        .openInWindow, .action(.reply), .action(.replyAll), .action(.forward), .divider,
        .action(.readState), .action(.flag), .divider, .action(.archive), .action(.trash),
    ]

    /// The entry's words for a row flagged or not, read or not; none for
    /// a divider.
    func title(flagged: Bool, unread: Bool) -> String? {
        switch self {
        case .openInWindow: tr("Open in New Window")
        case .action(let action): action.title(flagged: flagged, unread: unread)
        case .divider: nil
        }
    }

    @MainActor static func run(_ entry: RowMenu, on key: ThreadKey, in model: MainModel) async {
        switch entry {
        case .openInWindow: model.openInWindow(key)
        case .action(let action): await action.run(model, on: key)
        case .divider: break
        }
    }
}

/// The main window's toolbar, in Mail's order: New Message, then what
/// files the conversation away, then the answers, then the flag. Mark as
/// Read or Unread, which Mail keeps out of its standard set, comes last
/// so its button and shortcut stay. Every button is an icon, so each
/// carries the words VoiceOver reads and the tooltip.
struct MainToolbar: ToolbarContent {
    let model: MainModel

    var body: some ToolbarContent {
        ToolbarItem(placement: .primaryAction) { button(.newMessage) }
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.archive, .trash]) { button($0) }
        }
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.reply, .replyAll, .forward]) { button($0) }
        }
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.flag, .readState]) { button($0) }
        }
    }

    private func button(_ action: MainAction) -> some View {
        ActionButton(
            action: action, title: action.title(model), symbol: action.symbol(model),
            enabled: action.isEnabled(model)
        ) { await action.run(model) }
    }
}

/// A message window's toolbar: the main window's, less New Message and
/// Mark as Read or Unread, acting on the conversation the window holds.
struct MessageToolbar: ToolbarContent {
    let model: MessageModel

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.archive, .trash]) { button($0) }
        }
        ToolbarItemGroup(placement: .primaryAction) {
            ForEach([MainAction.reply, .replyAll, .forward]) { button($0) }
        }
        ToolbarItem(placement: .primaryAction) { button(.flag) }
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
        .keyboardShortcut(action.shortcut)
        .disabled(!enabled)
        .help(title)
        .accessibilityLabel(title)
    }
}
