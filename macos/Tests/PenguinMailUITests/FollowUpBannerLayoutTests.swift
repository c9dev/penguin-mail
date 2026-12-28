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
    /// Waits until `loaded`, and then until no height has changed for half
    /// a second: a busy machine can take many seconds to fill the window.
    func settled(
        _ host: NSView, in window: NSWindow, _ loaded: () -> Bool
    ) async throws -> (least: CGFloat, window: CGFloat) {
        var last = (least: CGFloat(-1), window: CGFloat(-1))
        var same = 0
        let limit = ContinuousClock.now + .seconds(60)
        while same < 5 {
            if ContinuousClock.now > limit {
                Issue.record("the window never settled")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(100))
            let now = (least: host.fittingSize.height, window: window.frame.height)
            same = loaded() && now == last ? same + 1 : 0
            last = now
        }
        return last
    }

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
        let line = "3 sent messages have had no reply"
        // The system fits a window to a small screen, so its height is read
        // and not taken to be the 900 asked for. The last read of the banner
        // may come late, so each wait sets it again.
        let without = try await settled(host, in: window) {
            if model.followUpBanner != nil { model.followUpBanner = nil }
            return model.sidebar != nil && model.categoryBar != nil && !model.rows.isEmpty
                && !model.storageBands.isEmpty
        }
        let with = try await settled(host, in: window) {
            if model.followUpBanner != line { model.followUpBanner = line }
            return true
        }
        let added = with.least - without.least
        #expect(added < 100, "the banner adds a line or three, not \(added) pt")
        // The demo shows a storage band too. The app asks for 480 itself, and
        // a small screen has little more than 600.
        #expect(with.least <= 560, "the notices leave the least height to the app")
        #expect(with.window == without.window, "the window keeps its size")
    }
}
