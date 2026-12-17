import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// One composer window: an `NSWindow` around `ComposeView`. The views know
/// nothing of it. It gives them a place on screen, answers their file
/// panel, and sends the close button through the model, so a message with
/// words in it is saved before the window goes.
@MainActor
final class ComposerShell: NSObject, NSWindowDelegate {
    /// The composers that are open.
    private static var open: [ComposerShell] = []

    private let window: NSWindow
    private let model: ComposeModel

    private init(model: ComposeModel) {
        self.model = model
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 560),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        super.init()
        window.title = model.title
        // Mail's composer: Send, the files and the formatting in a unified
        // bar with the title, which follows the subject.
        window.toolbarStyle = .unified
        let hosting = NSHostingController(rootView: ComposeView(model: model))
        // The view's `.toolbar` and `.navigationTitle` become the window's.
        hosting.sceneBridgingOptions = [.toolbars, .title]
        // As the main window: the person sets the size, never the views.
        hosting.sizingOptions = []
        window.contentViewController = hosting
        // Taking the controller sizes the window to its view, which has no
        // size of its own here, so the window would open a pixel wide.
        window.setContentSize(NSSize(width: 640, height: 560))
        window.contentMinSize = NSSize(width: 480, height: 360)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
    }

    /// Opens a composer on `draft`. `unsaved` is for a message that came
    /// back from Undo Send or a failed send.
    static func show(mail: PenguinMail, draft: DraftData, unsaved: Bool = false) {
        let model = ComposeModel(mail: mail, draft: draft, unsaved: unsaved)
        let shell = ComposerShell(model: model)
        model.closeWindow = { [weak shell] in shell?.finish() }
        model.chooseFiles = { [weak shell] in await shell?.chooseFiles() ?? [] }
        open.append(shell)
        NSApp.activate()
        shell.window.makeKeyAndOrderFront(nil)
    }

    /// Keeps what every open composer holds, for the app quitting while
    /// windows are open. False when some composer could not be saved: the
    /// app stays open, and that composer comes forward saying why. The
    /// ones that kept their message close, since their composer is gone.
    static func saveAll() async -> Bool {
        var unkept: [ComposerShell] = []
        for shell in open {
            if await shell.model.flush() {
                shell.finish()
            } else {
                unkept.append(shell)
            }
        }
        guard let first = unkept.first else { return true }
        NSApp.activate()
        first.window.makeKeyAndOrderFront(nil)
        return false
    }

    /// The open panel, as a sheet on the window.
    private func chooseFiles() async -> [URL] {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.title = tr("Attach Files…")
        let answer = await panel.beginSheetModal(for: window)
        return answer == .OK ? panel.urls : []
    }

    /// The model is done: the window may close.
    private func finish() {
        window.close()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if model.isFinished { return true }
        // The model saves or discards first and calls `finish`.
        Task { await model.close() }
        return false
    }

    func windowWillClose(_ notification: Notification) {
        model.stop()
        Self.open.removeAll { $0 === self }
    }
}
