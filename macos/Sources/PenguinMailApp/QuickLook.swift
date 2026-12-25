import AppKit
import Quartz

/// Quick Look's panel, showing the one scratch copy Rust wrote for an
/// attachment. When the panel closes, or shows another file, the copy is
/// given back so Rust deletes it.
@MainActor
final class QuickLook: NSObject, QLPreviewPanelDataSource, QLPreviewPanelDelegate {
    static let shared = QuickLook()

    private var url: URL?
    private var closed: (@MainActor () -> Void)?
    private var watching: NSObjectProtocol?

    /// Shows `url`. `closed` runs once the panel is gone or has moved on.
    func show(_ url: URL, closed: @escaping @MainActor () -> Void) {
        finish()
        guard let panel = QLPreviewPanel.shared() else {
            closed()
            return
        }
        self.url = url
        self.closed = closed
        panel.dataSource = self
        panel.delegate = self
        panel.reloadData()
        panel.makeKeyAndOrderFront(nil)
        watching = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification, object: panel, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.finish() }
        }
    }

    private func finish() {
        if let watching { NotificationCenter.default.removeObserver(watching) }
        watching = nil
        let done = closed
        closed = nil
        url = nil
        done?()
    }

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int {
        MainActor.assumeIsolated { url == nil ? 0 : 1 }
    }

    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { url as NSURL? }
    }
}
