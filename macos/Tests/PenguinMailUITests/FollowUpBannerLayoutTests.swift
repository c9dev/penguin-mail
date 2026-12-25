import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The follow-up banner in a real window. A wrap without a bound let the
/// narrowest list ask for a line a word, which raised the window's least
/// height above the window, and the whole content slid up under the
/// toolbar.
@Suite(.serialized, .takesTurns) @MainActor
struct FollowUpBannerLayoutTests {
    @Test func theBannerKeepsTheWindowsLeastHeight() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        let host = NSHostingView(rootView: MainView(model: model))
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 1400, height: 900),
            styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil; model.stop(); mail.close() }
        await model.start()
        model.followUpBanner = nil
        try await Task.sleep(for: .milliseconds(300))
        let without = host.fittingSize.height
        // Not the 900 asked for: the system fits a window to a small screen.
        let height = window.frame.height
        model.followUpBanner = "3 sent messages have had no reply"
        try await Task.sleep(for: .milliseconds(300))
        let with = host.fittingSize.height
        #expect(with - without < 100, "the banner adds a line or three, not \(with - without) pt")
        #expect(window.frame.height == height, "the window keeps its size")
    }
}
