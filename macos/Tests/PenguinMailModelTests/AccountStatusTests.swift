import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// What the sidebar says of an account that is not syncing.
@Suite(.serialized, .takesTurns) @MainActor
struct AccountStatusTests {
    @Test func aStateEventRedrawsTheAccountLine() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        defer { model.stop(); mail.close() }
        let before = model.sidebarReads
        model.engineChanged(.accountState(account: model.accounts[0].id, state: .offline))
        let limit = ContinuousClock.now + .seconds(5)
        while model.sidebarReads == before && ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(model.sidebarReads > before, "a state event reads the accounts again")
        #expect(model.banners.isEmpty, "a demo that syncs needs no banner")
    }
}
