import AppKit
import PenguinMailFFI
import PenguinMailModel

/// Single-letter keys in the main window, as Gmail's preset has them. Rust
/// reads the keys and says whether each press is one; this only tells it
/// whether a text field has the focus.
@MainActor
final class LetterKeys {
    private var monitor: Any?
    private let main: MainModel
    /// Whether the window in front is the main window, which these keys
    /// belong to. A sheet over it, a composer and a message window are not.
    private let inMainWindow: @MainActor () -> Bool

    init(main: MainModel, inMainWindow: @escaping @MainActor () -> Bool = LetterKeys.mainWindowIsKey) {
        self.main = main
        self.inMainWindow = inMainWindow
    }

    func start() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, MainActor.assumeIsolated({ self.handle(event) }) else { return event }
            return nil
        }
    }

    func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    /// True when Rust took the press.
    func handle(_ event: NSEvent) -> Bool {
        guard inMainWindow() else { return false }
        let press = KeyPressData(
            keyCode: event.keyCode, characters: event.charactersIgnoringModifiers ?? "",
            command: event.modifierFlags.contains(.command),
            shift: event.modifierFlags.contains(.shift),
            option: event.modifierFlags.contains(.option),
            control: event.modifierFlags.contains(.control))
        return main.letter(press, typing: Self.typing(NSApp.keyWindow?.firstResponder))
    }

    /// Whether the responder takes text, as a search field or a field in a
    /// sheet does. A web view that shows a message does not.
    static func typing(_ responder: NSResponder?) -> Bool {
        guard let text = responder as? NSTextView else { return false }
        return text.isEditable || text.isFieldEditor
    }

    static func mainWindowIsKey() -> Bool {
        NSApp.keyWindow.map(takesLetters) ?? false
    }

    /// Whether the letters act on the page of `window`: it is the main
    /// window, with no sheet and no popover over the page. A popover with
    /// nothing to type in leaves the focus with the window under it.
    static func takesLetters(_ window: NSWindow) -> Bool {
        guard window.sheetParent == nil, window.attachedSheet == nil,
            window.identifier?.rawValue.hasPrefix("main") == true
        else { return false }
        return !(window.childWindows ?? []).contains { $0.isVisible && $0.accessibilityRole() == .popover }
    }
}
