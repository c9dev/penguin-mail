import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// A draft the assistant writes opens in a composer through the same hook
/// every other new message uses.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantDraftTests {
    @Test func anAssistantDraftOpensInAComposerUnsentWhenNew() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        var shown: [UInt64] = []
        core.showComposer = { shown.append($0) }
        var fresh = try await core.mail.blank(account: nil)
        // The assistant's draft was never saved, so closing its composer
        // asks, as it does for any message that is the only copy.
        fresh.draftId = nil
        core.sending.compose(fresh)
        #expect(shown == [fresh.composer])
        #expect(core.pending[fresh.composer]?.unsaved == true)
        var saved = try await core.mail.blank(account: nil)
        saved.draftId = "d-1"
        core.sending.compose(saved)
        #expect(core.pending[saved.composer]?.unsaved == false, "a saved draft opens as it is")
    }
}
