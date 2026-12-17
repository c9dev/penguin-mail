import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// A conversation in a window of its own: an `NSWindow` around
/// `MessageView`, one per conversation. The views know nothing of it. It
/// gives them a place on screen, answers their save panel, and keeps the
/// frame the person left, shared by every message window as Mail does.
@MainActor
final class MessageWindowShell: NSObject, NSWindowDelegate {
    /// Which conversations have a window, for opening one again to bring
    /// its window forward.
    private static let windows = MessageWindows()
    /// The windows that are open.
    private static var open: [MessageWindowShell] = []

    /// The size a message window opens at, and the least it may shrink to.
    private static let standard = NSSize(width: 820, height: 760)
    private static let least = NSSize(width: 480, height: 360)

    private let window: NSWindow
    let model: MessageModel

    private init(model: MessageModel) {
        self.model = model
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.standard),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        super.init()
        window.title = model.title
        // Mail's message window: the buttons in a unified bar with the
        // subject.
        window.toolbarStyle = .unified
        let hosting = NSHostingController(rootView: MessageView(model: model))
        // The view's `.toolbar` and `.navigationTitle` become the window's.
        hosting.sceneBridgingOptions = [.toolbars, .title]
        // The person sets the size, never the views.
        hosting.sizingOptions = []
        window.contentViewController = hosting
        // Taking the controller sizes the window to its view, which has no
        // size of its own here.
        window.setContentSize(Self.standard)
        window.isReleasedWhenClosed = false
        window.delegate = self
        // A frame saved by an earlier window wins, unless it is smaller
        // than the window may be. Every message window shares the one
        // name, so a new one opens where the last was left. AppKit lets
        // one open window hold a name at a time; the others step down
        // from the newest open one, as document windows do.
        window.center()
        if !window.setFrameAutosaveName("PenguinMailMessage"), let last = Self.open.last {
            let frame = last.window.frame
            window.setFrameTopLeftPoint(NSPoint(x: frame.minX + 22, y: frame.maxY - 22))
        }
        let content = window.contentRect(forFrameRect: window.frame).size
        if content.width < Self.least.width || content.height < Self.least.height {
            window.setContentSize(Self.standard)
            window.center()
        }
        // Set after the saved frame is read, as the main window's is.
        window.contentMinSize = Self.least
    }

    /// Opens the conversation `key` names in a window of its own, built
    /// by `main`, or brings forward the window it is already in. Drafts go
    /// to `compose`, the host's own, which lasts as long as the app.
    static func show(_ key: ThreadKey, from main: MainModel, compose: @escaping (DraftData) -> Void) {
        let (model, isNew) = windows.open(key) { main.messageModel(for: $0) }
        model.compose = compose
        if !isNew, let shell = open.first(where: { $0.model === model }) {
            NSApp.activate()
            shell.window.makeKeyAndOrderFront(nil)
            return
        }
        let shell = MessageWindowShell(model: model)
        model.closeWindow = { [weak shell] in shell?.window.close() }
        model.chooseFile = { [weak shell] name in await shell?.chooseFile(named: name) }
        open.append(shell)
        model.start()
        NSApp.activate()
        shell.window.makeKeyAndOrderFront(nil)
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

    func windowWillClose(_ notification: Notification) {
        model.stop()
        Self.windows.closed(model)
        Self.open.removeAll { $0 === self }
    }
}
