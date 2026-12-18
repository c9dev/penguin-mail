import AppKit
import PenguinMailFFI
import PenguinMailModel

/// The Dock's badge and menu. Rust counts the unread mail and words the
/// rows; this puts them on the tile.
@MainActor
enum Dock {
    /// The label the badge shows for `count`: empty at zero, which clears
    /// it.
    static func badgeLabel(_ count: UInt32) -> String {
        count == 0 ? "" : String(count)
    }

    static func badge(_ count: UInt32) {
        NSApp.dockTile.badgeLabel = badgeLabel(count)
    }

    /// The Dock menu Rust describes: each inbox with unread mail, then Mark
    /// All as Read, New Message and Check for Mail.
    static func menu(_ rows: [DockRowData], act: @escaping @MainActor (DockRowData) -> Void) -> NSMenu {
        let menu = NSMenu()
        // Rust says which rows are on; AppKit's own validation would turn
        // them all on, as these items have a target and an action.
        menu.autoenablesItems = false
        for row in rows {
            let item = ClosureItem(title: row.title) { act(row) }
            item.isEnabled = row.enabled
            menu.addItem(item)
        }
        return menu
    }
}

/// A menu item that runs a closure.
@MainActor
final class ClosureItem: NSMenuItem {
    private let run: @MainActor () -> Void

    init(title: String, run: @escaping @MainActor () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
    }

    required init(coder: NSCoder) { fatalError("not used") }

    @objc private func fire() { run() }
}
