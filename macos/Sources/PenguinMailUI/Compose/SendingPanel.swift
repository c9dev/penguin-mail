import AppKit
import PenguinMailModel
import SwiftUI

/// The small panel at the foot of the screen that holds the Undo Send
/// offer and the line after a send. It is the smallest surface that works
/// with the main window shut, since a send can outlive every window.
@MainActor
public final class SendingPanel {
    private let panel: NSPanel
    private let model: SendingModel

    public init(model: SendingModel) {
        self.model = model
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 52),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isFloatingPanel = true
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.isReleasedWhenClosed = false
        panel.hidesOnDeactivate = false
        panel.contentViewController = NSHostingController(rootView: SendingBanner(model: model))
        track()
    }

    /// Shows the panel while there is something to say, and asks again
    /// whenever the model changes.
    private func track() {
        withObservationTracking {
            _ = (model.waiting, model.notice, model.offering)
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.refresh()
                self.track()
            }
        }
    }

    private func refresh() {
        guard model.waiting != nil || model.notice != nil || model.offering != nil else {
            panel.orderOut(nil)
            return
        }
        let size = panel.contentViewController?.view.fittingSize ?? NSSize(width: 300, height: 52)
        panel.setContentSize(size)
        if let screen = NSScreen.main {
            let area = screen.visibleFrame
            panel.setFrameOrigin(
                NSPoint(x: area.midX - size.width / 2, y: area.minY + 24))
        }
        panel.orderFrontRegardless()
    }
}
