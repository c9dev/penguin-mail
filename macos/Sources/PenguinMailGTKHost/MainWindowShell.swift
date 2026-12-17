import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// The main window: an `NSWindow` around `MainView`. The views know
/// nothing of it; it gives them a place on screen and keeps the frame the
/// person left.
@MainActor
final class MainWindowShell: NSObject, NSWindowDelegate {
    /// The one main window, while it is open.
    private static var open: MainWindowShell?

    /// The size the window opens at, and the least it may shrink to.
    private static let standard = NSSize(width: 1180, height: 760)
    private static let least = NSSize(width: 720, height: 480)

    private let window: NSWindow
    private let model: MainModel
    private let mail: PenguinMail

    private init(model: MainModel, mail: PenguinMail) {
        self.model = model
        self.mail = mail
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.standard),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        super.init()
        window.title = tr("Penguin Mail")
        // Mail's window: one unified bar over the three columns, the
        // sidebar running up beside the window buttons.
        window.toolbarStyle = .unified
        let hosting = NSHostingController(rootView: MainView(model: model))
        // The view's `.toolbar` and `.navigationTitle` become the window's.
        hosting.sceneBridgingOptions = [.toolbars, .title]
        // The window keeps the size the person gives it; SwiftUI's ideal
        // size for the views would otherwise pull it down to a strip.
        hosting.sizingOptions = []
        window.contentViewController = hosting
        // Taking the controller sizes the window to its view, which has no
        // size of its own here.
        window.setContentSize(Self.standard)
        window.isReleasedWhenClosed = false
        window.delegate = self
        // A frame saved by an earlier run wins over this one, unless it is
        // smaller than the window may be, as a frame saved while the views
        // set the size could be.
        window.center()
        window.setFrameAutosaveName("PenguinMailMain")
        let content = window.contentRect(forFrameRect: window.frame).size
        if content.width < Self.least.width || content.height < Self.least.height {
            window.setContentSize(Self.standard)
            window.center()
        }
        // Set after the saved frame is read, which it would otherwise
        // stretch to the least size rather than give way to the standard.
        window.contentMinSize = Self.least
    }

    /// Opens the window, or brings the one there is forward.
    static func show(mail: PenguinMail, compose: @escaping (DraftData) -> Void) {
        if let open {
            open.window.makeKeyAndOrderFront(nil)
            return
        }
        let model = MainModel(mail: mail)
        model.compose = compose
        let shell = MainWindowShell(model: model, mail: mail)
        model.chooseFile = { [weak shell] name in await shell?.chooseFile(named: name) }
        model.openWindow = { [weak model] key in
            if let model { MessageWindowShell.show(key, from: model, compose: compose) }
        }
        open = shell
        shell.window.makeKeyAndOrderFront(nil)
        // Sync looks at more than the inbox while a window is open.
        mail.mainWindowShown(shown: true)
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
        mail.mainWindowShown(shown: false)
    }
}
