import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import ServiceManagement
import SwiftUI

/// What the icon looks like in the menu bar: the one-color penguin
/// envelope, with a dot while something is unread, and the count beside it.
struct MenuBarIconLabel: View {
    let menu: MenuBarMenuData?

    var body: some View {
        HStack(spacing: 3) {
            Image(nsImage: Self.image(unread: menu?.unread == true))
            if let count = menu?.count, !count.isEmpty { Text(count) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(menu?.spoken ?? tr("Penguin Mail"))
    }

    /// The drawing from the app's bundle, which the menu bar colors. A copy
    /// run outside a bundle has none and shows an envelope.
    static func image(unread: Bool) -> NSImage {
        let name = unread ? "MenuBarUnread" : "MenuBar"
        guard let url = Bundle.main.url(forResource: name, withExtension: "svg"), let image = image(at: url) else {
            return NSImage(systemSymbolName: unread ? "envelope.badge" : "envelope", accessibilityDescription: nil)
                ?? NSImage()
        }
        return image
    }

    static func image(at url: URL) -> NSImage? {
        guard let image = NSImage(contentsOf: url) else { return nil }
        image.size = NSSize(width: 18, height: 18)
        image.isTemplate = true
        return image
    }
}

/// The icon's menu, as Rust lists it.
struct MenuBarIconMenu: View {
    let rows: [MenuBarRowData]
    let act: (MenuBarRowData) -> Void

    var body: some View {
        ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
            switch row.kind {
            case .separator: Divider()
            case .words: Text(row.title)
            default: Button(row.title) { act(row) }.disabled(!row.enabled)
            }
        }
    }
}

extension AppCore {
    /// What a row of the menu bar icon's menu does.
    func menuBarChosen(_ row: MenuBarRowData) {
        switch row.kind {
        case .words, .separator: break
        case .inbox:
            guard let account = row.account else { return }
            showMain()
            Task { await main.goTo(.standard(account: account, standard: .inbox)) }
        case .event:
            guard let spot = menuBarIcon.menu?.event else { return }
            Task { await notices.showEvent(spot) }
        case .markAllRead:
            Task {
                if let line = try? await mail.markInboxesRead(), !line.isEmpty { main.say(line) }
            }
        case .open: showMain()
        case .newMessage:
            NSApp.activate()
            Task { await main.newMessage() }
        case .checkMail: mail.checkMail(account: nil)
        case .checkForUpdates: takeUpdate(.check)
        case .installUpdate: takeUpdate(.install)
        case .whatsNew: openReleasePage()
        case .quit: NSApp.terminate(nil)
        }
    }

    /// Brings the main window to the front, opening it when it is closed.
    func showMain() {
        showWindow("main")
        NSApp.activate()
    }
}

/// Start at Login, through the system's own list of login items.
@MainActor
enum LoginItem {
    static func model(demo: Bool) -> LoginItemModel {
        // The demo's store is thrown away, and a copy outside a bundle is
        // nothing macOS could start.
        guard !demo, Bundle.main.bundleURL.pathExtension == "app" else {
            return LoginItemModel(read: { .unavailable }, change: { _ in })
        }
        return LoginItemModel(
            read: { state(SMAppService.mainApp.status) },
            change: { on in
                if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            },
            openSystemSettings: { SMAppService.openSystemSettingsLoginItems() })
    }

    static func state(_ status: SMAppService.Status) -> LoginItemState {
        switch status {
        case .enabled: .on
        case .requiresApproval: .needsApproval
        // `notFound` is also what a copy that was never registered says.
        case .notRegistered, .notFound: .off
        @unknown default: .off
        }
    }

    /// Whether macOS started this copy as a login item: it says so in the
    /// event that opens the app. `--background` stands in for it.
    static var startedThisCopy: Bool {
        if CommandLine.arguments.contains("--background") { return true }
        guard let event = NSAppleEventManager.shared().currentAppleEvent,
            event.eventID == kAEOpenApplication
        else { return false }
        return event.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
    }
}
