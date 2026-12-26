import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Draws the demo's sidebar off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct SidebarRenderTests {
    @Test func theDemoSidebarRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.sidebar == nil {
            if ContinuousClock.now > limit { Issue.record("no sidebar"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                SidebarList(model: model), named: dark ? "sidebar-dark" : "sidebar-light", dark: dark,
                size: CGSize(width: 260, height: 700))
            #expect(drawn > 500, "the sidebar draws its rows: \(drawn) inked pixels")
        }
    }
}
