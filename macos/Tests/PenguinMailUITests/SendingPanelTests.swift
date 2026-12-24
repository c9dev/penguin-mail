import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Where the line after a send shows: in Penguin Mail, never over the
/// other apps.
@Suite(.serialized, .takesTurns) @MainActor
struct SendingPanelTests {
    /// The app as the panel sees it: its windows, front first, and whether
    /// the person is in it.
    private final class Desk {
        var windows: [NSWindow] = []
        var active = true
    }

    private func window(x: CGFloat = 200) -> NSWindow {
        let window = NSWindow(
            contentRect: CGRect(x: x, y: 200, width: 700, height: 500),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderFront(nil)
        return window
    }

    private func with(_ check: (Desk, SendingModel, SendingPanel) async throws -> Void) async throws {
        _ = NSApplication.shared
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let sending = SendingModel(mail: mail)
        let desk = Desk()
        let shown = SendingPanel(model: sending, windows: { desk.windows }, active: { desk.active })
        defer {
            shown.panel.parent?.removeChildWindow(shown.panel)
            shown.panel.orderOut(nil)
            desk.windows.forEach { $0.close() }
            sending.stop()
            mail.close()
        }
        try await check(desk, sending, shown)
    }

    @Test func itBelongsToTheAppsWindowAndFloatsOverNoOtherApp() async throws {
        try await with { desk, sending, shown in
            let main = window()
            desk.windows = [main]
            sending.apply(.sent("Message sent"))
            try await until("the line to show") { shown.panel.isVisible }
            #expect(shown.panel.parent === main)
            #expect(shown.panel.level == .normal)
            #expect(main.frame.contains(shown.panel.frame))
            #expect(abs(shown.panel.frame.midX - main.frame.midX) < 1)
            main.setFrame(CGRect(x: 240, y: 180, width: 900, height: 560), display: true)
            try await until("the line to follow the new size") {
                abs(shown.panel.frame.midX - main.frame.midX) < 1
            }
        }
    }

    @Test func itMovesToAnotherWindowWhenItsOwnCloses() async throws {
        try await with { desk, sending, shown in
            let (composer, main) = (window(), window(x: 300))
            desk.windows = [composer, main]
            sending.apply(.queued(seconds: 30, token: 1))
            try await until("the offer to show") { shown.panel.parent === composer }
            desk.windows = [main]
            composer.close()
            try await until("the offer to move") { shown.panel.parent === main }
            #expect(shown.panel.isVisible)
        }
    }

    @Test func withNoWindowItShowsOnlyWhileTheAppIsInFront() async throws {
        try await with { desk, sending, shown in
            sending.apply(.queued(seconds: 30, token: 1))
            try await until("the offer to show") { shown.panel.isVisible }
            #expect(shown.panel.level == .normal)
            desk.active = false
            NotificationCenter.default.post(name: NSApplication.didResignActiveNotification, object: NSApp)
            try await until("the offer to leave with the app") { !shown.panel.isVisible }
            desk.active = true
            NotificationCenter.default.post(name: NSApplication.didBecomeActiveNotification, object: NSApp)
            try await until("the offer to come back") { shown.panel.isVisible }
        }
    }
}
