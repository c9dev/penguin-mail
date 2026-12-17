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
/// With `listening` off, as when the sheet asks about a taken key, every
/// press goes on to the sheet's buttons so Return and Escape answer it.
struct KeyRecorder: NSViewRepresentable {
    var listening = true
    let press: (KeyPressData) -> Void

    func makeNSView(context: Context) -> Listener {
        let view = Listener(press: press)
        view.listening = listening
        return view
    }

    func updateNSView(_ view: Listener, context: Context) {
        view.press = press
        view.listening = listening
    }

    final class Listener: NSView {
        var press: (KeyPressData) -> Void
        var listening = true
        private var monitor: Any?

        /// Whether a press in `window` is taken for the recording.
        func takes(from window: NSWindow?) -> Bool {
            listening && window != nil && window === self.window
        }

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
                guard let self, self.takes(from: event.window) else { return event }
                self.press(KeyPressData(event: event))
                return nil
            }
        }
    }
}
