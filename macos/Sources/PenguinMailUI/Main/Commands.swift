import PenguinMailFFI
import SwiftUI

/// One thing the main window can do to the conversation shown or to the
/// mailbox, as a toolbar button and a keyboard shortcut. Rust decides what
/// each does; this names it, labels it and says when it applies.
enum MainAction: CaseIterable, Identifiable {
    case newMessage, reply, replyAll, forward, archive, trash, flag, readState

    var id: Self { self }

    @MainActor func title(_ model: MainModel) -> String {
        switch self {
        case .newMessage: tr("New Message")
        case .reply: tr("Reply")
        case .replyAll: tr("Reply All")
        case .forward: tr("Forward")
        case .archive: tr("Archive")
        case .trash: tr("Move to Trash")
        case .flag: model.selectedRow?.flagged == true ? tr("Unflag") : tr("Flag")
        case .readState: model.selectedRow?.unread == true ? tr("Mark as Read") : tr("Mark as Unread")
        }
    }

    @MainActor func symbol(_ model: MainModel) -> String {
        switch self {
        case .newMessage: "square.and.pencil"
        case .reply: "arrowshape.turn.up.left"
        case .replyAll: "arrowshape.turn.up.left.2"
        case .forward: "arrowshape.turn.up.right"
        case .archive: "archivebox"
        case .trash: "trash"
        case .flag: model.selectedRow?.flagged == true ? "flag.slash" : "flag"
        case .readState: model.selectedRow?.unread == true ? "envelope.open" : "envelope.badge"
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

    @MainActor func run(_ model: MainModel) async {
        switch self {
        case .newMessage: await model.newMessage()
        case .reply: await model.respond(.reply)
        case .replyAll: await model.respond(.replyAll)
        case .forward: await model.respond(.forward)
        case .archive: await model.perform(.archive)
        case .trash: await model.perform(.trash)
        case .flag: await model.perform(.toggleFlag)
        case .readState: await model.perform(model.selectedRow?.unread == true ? .markRead : .markUnread)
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
        let title = action.title(model)
        return Button {
            Task { await action.run(model) }
        } label: {
            Label(title, systemImage: action.symbol(model))
        }
        .keyboardShortcut(action.shortcut)
        .disabled(!action.isEnabled(model))
        .help(title)
        .accessibilityLabel(title)
    }
}
