import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import Testing

@testable import PenguinMailUI

/// The card that asks to leave mailing lists shows what it would send.
@Suite @MainActor
struct AssistantUnsubscribeTests {
    @Test func theUnsubscribeCardListsEveryAddress() {
        let request = RequestData(
            to: "leave-4c1f9a2e0b7d@lists.trailnotes.example",
            subject: "unsubscribe 4c1f9a2e0b7d", body: "Please take dana@example.test off the list.")
        let text = UnsubscribeLines.text(of: request)
        #expect(text.contains("leave-4c1f9a2e0b7d@lists.trailnotes.example"), "the whole address, never cut")
        #expect(text.contains("unsubscribe 4c1f9a2e0b7d"))
        #expect(text.contains("Please take dana@example.test off the list."))
        #expect(text.split(separator: "\n").count == 3, "address, subject, body")
    }
}
