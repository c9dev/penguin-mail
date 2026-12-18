import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Draws the composer's parts off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct ComposeRenderTests {
    func model(_ mail: PenguinMail) async throws -> ComposeModel {
        var draft = try await mail.blank(account: nil)
        draft.to = ["ann@example.org"]
        draft.subject = "Contract"
        return ComposeModel(mail: mail, draft: draft)
    }

    @Test func theSendLaterSheetRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let composing = try await model(mail)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                SendLaterSheet(model: composing), named: dark ? "send-later-dark" : "send-later-light",
                dark: dark, size: CGSize(width: 340, height: 420))
            #expect(drawn > 300, "the sheet draws its picker: \(drawn) inked pixels")
        }
    }
}
