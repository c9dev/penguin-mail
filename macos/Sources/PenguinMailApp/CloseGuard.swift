import AppKit
import SwiftUI

/// Lets a window ask before it closes. SwiftUI has no hook for the close
/// button, so this puts a delegate in front of the one SwiftUI installed:
/// it answers `windowShouldClose` and passes everything else along.
struct CloseGuard: NSViewRepresentable {
    /// Whether the window may close without asking.
    let allowed: () -> Bool
    /// Called instead of closing when it may not: the owner saves or
    /// discards, then closes the window itself.
    let ask: () -> Void
    /// Hands over the window, for a quit that brings it forward.
    let found: (NSWindow) -> Void

    func makeNSView(context: Context) -> NSView {
        let view = Probe()
        view.attach = { window in
            found(window)
            guard !(window.delegate is Forwarder) else { return }
            let forwarder = Forwarder(original: window.delegate, guard: self)
            context.coordinator.forwarder = forwarder
            window.delegate = forwarder
        }
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        context.coordinator.forwarder?.guarding = self
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator {
        /// The window holds its delegate weakly, so this keeps it.
        var forwarder: Forwarder?
    }

    /// Finds the window once the view is in one.
    private final class Probe: NSView {
        var attach: (NSWindow) -> Void = { _ in }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window { attach(window) }
        }
    }

    @MainActor
    final class Forwarder: NSObject, NSWindowDelegate {
        // Read by the selectors AppKit asks on any thread, written once.
        nonisolated(unsafe) private weak var original: (any NSWindowDelegate)?
        var guarding: CloseGuard

        init(original: (any NSWindowDelegate)?, guard guarding: CloseGuard) {
            self.original = original
            self.guarding = guarding
        }

        func windowShouldClose(_ sender: NSWindow) -> Bool {
            if guarding.allowed() { return original?.windowShouldClose?(sender) ?? true }
            guarding.ask()
            return false
        }

        override func responds(to selector: Selector!) -> Bool {
            super.responds(to: selector) || (original as AnyObject?)?.responds(to: selector) == true
        }

        override func forwardingTarget(for selector: Selector!) -> Any? {
            (original as AnyObject?)?.responds(to: selector) == true ? original : nil
        }
    }
}
