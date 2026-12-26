import AppKit
import PenguinMailModel
import SwiftUI

/// The small panel that holds the Undo Send offer and the line after a
/// send. It hangs off the app's front window, near its foot, so another
/// app's window covers it as it covers that one. A send can outlive every
/// window: with none open it sits at the foot of the screen, and only
/// while the person is in the app.
@MainActor
public final class SendingPanel {
    let panel: NSPanel
    private let model: SendingModel
    /// The app's windows, front first.
    private let windows: () -> [NSWindow]
    /// Whether the app is the one in front.
    private let active: () -> Bool
    private var watching: [Task<Void, Never>] = []
    /// The line read out last. The panel never has the focus, so VoiceOver
    /// would pass over it.
    private var spoken: String?

    /// Room for a window's own line with its Undo, which shows at its foot.
    private static let overToast: CGFloat = 64

    public convenience init(model: SendingModel) {
        self.init(model: model, windows: { NSApp.orderedWindows }, active: { NSApp.isActive })
    }

    init(model: SendingModel, windows: @escaping () -> [NSWindow], active: @escaping () -> Bool) {
        self.model = model
        self.windows = windows
        self.active = active
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 52),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isFloatingPanel = false
        panel.level = .normal
        panel.collectionBehavior = [.fullScreenAuxiliary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.isReleasedWhenClosed = false
        // `refresh` hides it when it stands alone; on a window it stays
        // with the window.
        panel.hidesOnDeactivate = false
        panel.contentViewController = NSHostingController(rootView: SendingBanner(model: model))
        track()
        watch()
    }

    isolated deinit { watching.forEach { $0.cancel() } }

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

    /// Places the panel again when the window it belongs on changes. The
    /// task runs after the notice, when a closing window has closed.
    private func watch() {
        let names = [
            NSWindow.didBecomeMainNotification, NSWindow.willCloseNotification,
            NSWindow.didResizeNotification, NSWindow.didMiniaturizeNotification,
            NSWindow.didDeminiaturizeNotification, NSApplication.didBecomeActiveNotification,
            NSApplication.didResignActiveNotification,
        ]
        watching = names.map { name in
            Task { [weak self] in
                for await _ in NotificationCenter.default.notifications(named: name).map({ _ in () }) {
                    guard let self else { return }
                    self.refresh()
                }
            }
        }
    }

    /// The window to hang the panel off: the front one a person can see.
    private var home: NSWindow? {
        let open = windows().filter {
            $0 !== panel && $0.isVisible && !$0.isMiniaturized && $0.canBecomeMain && $0.sheetParent == nil
        }
        return open.first(where: \.isOnActiveSpace) ?? open.first
    }

    private func refresh() {
        let line = model.notice ?? (model.waiting != nil ? tr("Sending…") : nil)
        if line != spoken { Spoken.say(line) }
        spoken = line
        let home = home
        guard model.waiting != nil || model.notice != nil || model.offering != nil,
            home != nil || active()
        else {
            leave()
            return
        }
        let size = panel.contentViewController?.view.fittingSize ?? NSSize(width: 300, height: 52)
        panel.setContentSize(size)
        if let home {
            panel.setFrameOrigin(
                NSPoint(x: home.frame.midX - size.width / 2, y: home.frame.minY + Self.overToast))
            if panel.parent !== home || !panel.isVisible {
                leave()
                home.addChildWindow(panel, ordered: .above)
            }
        } else {
            if panel.parent != nil { leave() }
            if let area = NSScreen.main?.visibleFrame {
                panel.setFrameOrigin(NSPoint(x: area.midX - size.width / 2, y: area.minY + 24))
            }
            panel.orderFront(nil)
        }
    }

    private func leave() {
        panel.parent?.removeChildWindow(panel)
        panel.orderOut(nil)
    }
}
