import Foundation
import Observation
import PenguinMailFFI

/// The icon in the menu bar: whether it is there, its count and its menu,
/// as Rust words them. It works with no window open, so it asks the core
/// itself rather than the main window's model.
@MainActor @Observable
public final class MenuBarIconModel {
    /// What the setting says. The switch in Settings and dragging the icon
    /// out of the menu bar both change it.
    public private(set) var shown: Bool
    public private(set) var menu: MenuBarMenuData?

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var ticket = 0
    /// How the menu is read. A test holds an answer here.
    @ObservationIgnored var reader: (@MainActor () async -> MenuBarMenuData?)?

    public init(mail: PenguinMail) {
        self.mail = mail
        shown = mail.menuBarIconAtStart()
    }

    /// Reads the icon and its menu again: the counts, the accounts, the
    /// next event or the setting changed.
    public func refresh() async {
        ticket += 1
        let mine = ticket
        let read: MenuBarMenuData?
        if let reader { read = await reader() } else { read = try? await mail.menuBarMenu() }
        // A newer read started while this one waited, or the core closed.
        guard mine == ticket, let read else { return }
        if menu != read { menu = read }
        if shown != read.shown { shown = read.shown }
    }

    /// Shows or removes the icon, and keeps the choice.
    public func show(_ on: Bool) {
        guard shown != on else { return }
        shown = on
        // A read under way holds the old setting.
        ticket += 1
        mail.showMenuBarIcon(on: on)
    }
}

/// Whether macOS starts the app at login.
public enum LoginItemState: Equatable, Sendable {
    case off
    case on
    /// Registered, and macOS waits for the person to allow it in System
    /// Settings.
    case needsApproval
    /// The demo, or a copy macOS cannot start.
    case unavailable
}

/// Start at Login. macOS keeps the answer, and the person can change it in
/// System Settings, so this asks it each time and never keeps its own.
@MainActor @Observable
public final class LoginItemModel {
    public private(set) var state: LoginItemState = .off
    /// Why the last change failed, in the system's words.
    public private(set) var failure: String?

    @ObservationIgnored private let read: () -> LoginItemState
    @ObservationIgnored private let change: (Bool) throws -> Void
    @ObservationIgnored public let openSystemSettings: () -> Void

    public init(
        read: @escaping () -> LoginItemState, change: @escaping (Bool) throws -> Void,
        openSystemSettings: @escaping () -> Void = {}
    ) {
        self.read = read
        self.change = change
        self.openSystemSettings = openSystemSettings
        state = read()
    }

    public func refresh() { state = read() }

    public func set(_ on: Bool) {
        failure = nil
        do {
            try change(on)
        } catch {
            failure = error.localizedDescription
        }
        refresh()
        // Asking again for an approval that is due says so with an error of
        // its own, and the row already names what to do.
        if state == .needsApproval { failure = nil }
    }
}
