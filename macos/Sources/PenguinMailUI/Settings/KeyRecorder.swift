import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

extension KeyPressData {
    /// What AppKit says of a key press, handed to Rust as it is: the key
    /// code, what the key types with no modifier but Shift, and the four
    /// modifiers. Rust decides what the press means.
    public init(event: NSEvent) {
        let flags = event.modifierFlags
        self.init(
            keyCode: event.keyCode,
            characters: event.charactersIgnoringModifiers ?? "",
            command: flags.contains(.command),
            shift: flags.contains(.shift),
            option: flags.contains(.option),
            control: flags.contains(.control))
    }
}

/// Listens for key presses while it is on screen, swallowing them so the
/// sheet's own buttons do not act on them, and hands each to `press`.
struct KeyRecorder: NSViewRepresentable {
    let press: (KeyPressData) -> Void

    func makeNSView(context: Context) -> Listener {
        Listener(press: press)
    }

    func updateNSView(_ view: Listener, context: Context) {
        view.press = press
    }

    final class Listener: NSView {
        var press: (KeyPressData) -> Void
        private var monitor: Any?

        init(press: @escaping (KeyPressData) -> Void) {
            self.press = press
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { nil }

        // AppKit calls this with no window as the sheet goes, which ends the
        // listening.
        override func viewDidMoveToWindow() {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard let self, event.window === self.window else { return event }
                self.press(KeyPressData(event: event))
                return nil
            }
        }
    }
}
