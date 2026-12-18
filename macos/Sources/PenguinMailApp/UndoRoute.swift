/// Where Edit > Undo goes.
enum UndoRoute: Equatable {
    /// The window in front has something of its own to take back.
    case window
    /// The main window's last mail action, as its toast's Undo does.
    case mail
    case nothing

    /// A window with its own Undo gets it. Without one, only the main window
    /// reaches the last mail action: Undo typed in a composer or a message
    /// window must not archive a thread back from another window.
    static func route(windowCanUndo: Bool, mainWindowIsKey: Bool) -> UndoRoute {
        if windowCanUndo { return .window }
        return mainWindowIsKey ? .mail : .nothing
    }
}
