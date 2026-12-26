import AppKit

/// Where Edit > Undo goes.
enum UndoRoute: Equatable {
    /// The window in front has something of its own to take back.
    case window
    /// The main window's last mail action, as its toast's Undo does. Only
    /// while Mail shows or that toast is up.
    case mail
    /// The newest change to an event, while the calendar shows and its Undo
    /// offer is up.
    case calendar
    /// The last contact change, while Contacts shows and its lane offers Undo.
    case contacts
    /// The last change of a task, while Tasks shows and its lane offers Undo.
    case tasks
    case nothing

    /// What the window in front takes back with, if its focus is in something
    /// that takes changes. Undo changes the words even in a text view that
    /// takes no keys, such as a message on its way out.
    @MainActor static func manager(for focus: NSResponder?) -> UndoManager? {
        if let text = focus as? NSTextView, !text.isEditable { return nil }
        return focus?.undoManager
    }

    /// A window with its own Undo gets it. Without one, only the main window
    /// reaches the last mail action: Undo typed in a composer or a message
    /// window must not archive a thread back from another window.
    static func route(
        windowCanUndo: Bool, mainWindowIsKey: Bool, calendarCanUndo: Bool = false,
        contactsCanUndo: Bool = false, tasksCanUndo: Bool = false, actionCanUndo: Bool = true
    ) -> UndoRoute {
        if windowCanUndo { return .window }
        guard mainWindowIsKey else { return .nothing }
        if contactsCanUndo { return .contacts }
        if tasksCanUndo { return .tasks }
        if calendarCanUndo { return .calendar }
        return actionCanUndo ? .mail : .nothing
    }
}
