import Foundation
import PenguinMailFFI

/// What the main window redoes for one effect of a settings change. Rust
/// names the effects; the GTK window's `apply_effect` is the model.
public enum EffectStep: Hashable, Sendable {
    /// Lists the mailbox again.
    case relist
    /// Reads the sidebar again.
    case sidebar
    /// Reads the category bar again.
    case categories
    /// Reads how the list looks, and the layout.
    case look
    /// Drops the faces, so the rows ask for them again.
    case faces
    /// Reads the menu bar's commands again.
    case menu
    /// Zooms the page to the text size.
    case textSize
    /// Says the language shows after a restart.
    case restart
    /// Reads the assistant's connection and model again.
    case assistant
    /// Reads the holiday dress again.
    case season
    /// Reads the message actions the menus list again.
    case messageActions
}

/// How the main window follows an effect.
public enum EffectHandling: Equatable, Sendable {
    case steps([EffectStep])
    /// Nothing to redo here, and why: Rust or another part of the app did
    /// it, or the Mac has no such thing.
    case elsewhere(String)
}

/// The columns that show: all three, or one at a time.
public enum Columns: Equatable, Sendable {
    case all
    /// One at a time, and no conversation is open: the list.
    case list
    /// One at a time, and a conversation is open: the conversation.
    case reader
}

extension MainModel {
    /// Every effect Rust names. `handling` switches over them without a
    /// default, so a new one cannot compile until the window says what it
    /// does.
    public static let everyEffect: [EffectKind] = [
        .listShape, .pullToRefresh, .bookings, .accounts, .rowColors, .rowAppearance, .shortcuts,
        .mailLayout, .smartMailboxes, .vips, .followUps, .categories, .assistant, .textSize,
        .contacts, .theme, .language, .calendar, .translation, .toolbar, .listNotices, .seasonal,
        .iconStyle, .messageActions, .menuBarIcon, .tasks,
    ]

    public static func handling(_ kind: EffectKind) -> EffectHandling {
        switch kind {
        case .listShape, .bookings: .steps([.look, .relist])
        case .pullToRefresh: .steps([.look])
        case .accounts: .elsewhere("AccountsChanged reads the sidebar.")
        case .rowColors: .steps([.look])
        case .rowAppearance: .steps([.look, .faces])
        case .shortcuts: .steps([.menu])
        case .mailLayout: .steps([.look])
        case .smartMailboxes, .vips, .followUps: .steps([.sidebar, .relist])
        case .categories: .steps([.categories, .relist])
        case .assistant: .steps([.assistant])
        case .textSize: .steps([.textSize])
        case .contacts: .steps([.faces])
        case .theme: .elsewhere("The app restyles itself.")
        case .language: .steps([.restart])
        case .tasks: .elsewhere("TasksChanged refreshes the task marks, strips and space switch.")
        case .calendar: .elsewhere("Rust redraws the open calendar, its list and the next event itself.")
        case .translation: .elsewhere("Rust offers each open message its card again.")
        case .toolbar: .elsewhere("The system's toolbar customization keeps its own.")
        case .listNotices: .elsewhere("Rust redraws each open conversation's band.")
        case .seasonal: .steps([.season])
        case .iconStyle: .elsewhere("The Mac app draws SF Symbols, not the GTK icon styles.")
        case .messageActions: .steps([.messageActions])
        case .menuBarIcon: .elsewhere("The app shows or removes its icon itself.")
        }
    }

    /// Follows the effects a settings change brought. Each step runs once,
    /// however many effects name it.
    func apply(_ effects: [EffectKind]) {
        var steps: [EffectStep] = []
        for kind in effects {
            guard case .steps(let more) = Self.handling(kind) else { continue }
            for step in more where !steps.contains(step) { steps.append(step) }
        }
        // The menu is read at once; the rest wait on Rust.
        if steps.contains(.menu) { menu.reload() }
        if steps.contains(.assistant) { Task { await assistant.reload() } }
        if steps.contains(.faces) { faces.forget() }
        if steps.contains(.messageActions) { Task { await readMessageActions() } }
        if steps.contains(.season) { Task { await season.refresh() } }
        if steps.contains(.restart) {
            // Nothing on screen changes until then, so the toast stays up.
            say(
                tr("Penguin Mail shows the new language after a restart"),
                button: ToastButton(title: tr("Restart"), lasting: true) { [weak self] in self?.restart() })
        }
        let later = steps.filter { [.relist, .sidebar, .categories, .look, .textSize].contains($0) }
        guard !later.isEmpty else { return }
        Task {
            // The look first: the list redraws with what it says.
            if later.contains(.look) { await readLook() }
            if later.contains(.sidebar) { await refreshSidebar() }
            if later.contains(.categories) { await refreshCategoryBar() }
            if later.contains(.textSize) { await conversation.readTextSize() }
            if later.contains(.relist) { reload() }
        }
    }

    /// Which columns show: one at a time hides the list behind the
    /// conversation and the conversation behind the list.
    public var columns: Columns {
        guard listLook?.oneAtATime == true else { return .all }
        return selection == nil && selected.isEmpty ? .list : .reader
    }
}
