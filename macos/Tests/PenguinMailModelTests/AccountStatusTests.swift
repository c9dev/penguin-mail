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

    /// The Calendar toggle waits for an account that has started and offers a
    /// calendar, so the switch is read again when an account's state moves.
    @Test func aStateEventReadsTheSpaceSwitchAgain() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        defer { model.stop(); mail.close() }
        let before = model.spaces.reads
        model.engineChanged(.accountState(account: model.accounts[0].id, state: .ok))
        let limit = ContinuousClock.now + .seconds(5)
        while model.spaces.reads == before && ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(model.spaces.reads > before, "a state event reads the switch again")
    }
}
