import AppKit
import PenguinMailFFI
import PenguinMailUI
import SwiftUI

/// The main window: an `NSWindow` around `MainView`. The views know
/// nothing of it; it gives them a place on screen and keeps the frame the
/// person left.
@MainActor
final class MainWindowShell: NSObject, NSWindowDelegate {
    /// The one main window, while it is open.
    private static var open: MainWindowShell?

    private let window: NSWindow
    private let model: MainModel

    private init(model: MainModel) {
        self.model = model
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1180, height: 760),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false)
        super.init()
        window.title = tr("Penguin Mail")
        window.contentViewController = NSHostingController(rootView: MainView(model: model))
        window.isReleasedWhenClosed = false
        window.delegate = self
        // A frame saved by an earlier run wins over this one.
        window.center()
        window.setFrameAutosaveName("PenguinMailMain")
    }

    /// Opens the window, or brings the one there is forward.
    static func show(mail: PenguinMail, compose: @escaping (DraftData) -> Void) {
        if let open {
            open.window.makeKeyAndOrderFront(nil)
            return
        }
        let model = MainModel(mail: mail)
        model.compose = compose
        let shell = MainWindowShell(model: model)
        model.chooseFile = { [weak shell] name in await shell?.chooseFile(named: name) }
        open = shell
        shell.window.makeKeyAndOrderFront(nil)
    }

    /// Shows the conversation `key` in the open window, as a notification
    /// asks.
    static func reveal(_ key: ThreadKey) {
        guard let open else { return }
        NSApp.activate()
        open.model.reveal(thread: key)
    }

    /// Focuses the window and says whether there was one to focus.
    static func bringForward() -> Bool {
        guard let open else { return false }
        NSApp.activate()
        open.window.makeKeyAndOrderFront(nil)
        return true
    }

    /// The save panel, as a sheet on the window, opening where downloads go.
    private func chooseFile(named name: String) async -> URL? {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        panel.title = tr("Save As…")
        let answer = await panel.beginSheetModal(for: window)
        return answer == .OK ? panel.url : nil
    }

    /// Hands an engine event to the open window, if there is one.
    static func engineChanged(_ event: EngineEvent) {
        open?.model.engineChanged(event)
    }

    func windowWillClose(_ notification: Notification) {
        model.stop()
        Self.open = nil
    }
}
