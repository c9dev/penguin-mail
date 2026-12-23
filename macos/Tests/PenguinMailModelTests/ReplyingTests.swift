import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Replies and forwards that are still on their way.
@Suite(.serialized, .takesTurns) @MainActor
struct ReplyingTests {
    @Test func forwardPressedTwiceOpensOneWindowAndSaysItIsLoading() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let blank = try await mail.blank(account: nil)
        let replying = Replying(mail: mail)
        replying.patience = .milliseconds(10)
        let (gate, release) = AsyncStream<Void>.makeStream()
        var asked = 0
        replying.responder = { _, _ in
            asked += 1
            for await _ in gate { break }
            return blank
        }
        let key = ThreadKey(account: 1, threadId: "t", messageId: nil)
        var said: [String] = []
        let first = Task { try await replying.respond(.forward, to: key) { said.append($0) } }
        while said.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        #expect(said == ["Loading the message to forward…"])
        let second = try await replying.respond(.forward, to: key) { _ in }
        #expect(second == nil, "the first press is still loading it")
        release.yield()
        #expect(try await first.value == blank)
        #expect(asked == 1)
        // Once it opened, another press is another forward.
        release.yield()
        #expect(try await replying.respond(.forward, to: key) { _ in } == blank)
    }
}
