import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

@Suite(.serialized, .takesTurns) @MainActor
struct SenderCardTests {
    /// A sender's popover belongs to the conversation it opened from: once
    /// the window shows another or none, Block Sender in it would act on
    /// the wrong person.
    @Test func aSenderCardGoesWhenTheConversationLeaves() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let conversation = Conversation(mail: mail)
        await conversation.openCard("mara.okafor@example.org")
        #expect(conversation.card != nil)
        conversation.leave()
        #expect(conversation.card == nil)
        await conversation.openCard("mara.okafor@example.org")
        #expect(conversation.card != nil)
        conversation.show(ThreadKey(account: 1, threadId: "t-sale", messageId: nil))
        #expect(conversation.card == nil)
        conversation.leave()
    }

    /// An answer that comes after the card was closed opens nothing.
    @Test func aCardClosedWhileOpeningStaysClosed() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let conversation = Conversation(mail: mail)
        let opening = Task { await conversation.openCard("mara.okafor@example.org") }
        // Let the open start and wait on Rust before the popover closes.
        await Task.yield()
        conversation.closeCard()
        await opening.value
        #expect(conversation.card == nil)
    }
}
