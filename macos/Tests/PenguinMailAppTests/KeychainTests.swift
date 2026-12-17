import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// A keychain that says no: the account asks to sign in again, in words,
/// and the other accounts go on listing mail. Demo cores share the demo's
/// folders and the environment is the process's, so these take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct KeychainTests {
    @Test func aRefusedKeychainShowsSignInAgainNotAnEmptyInbox() async throws {
        let first = try AppCore.open(demo: true)
        let accounts = try await first.mail.accounts()
        first.close()
        let refused = accounts[1].id
        setenv("MAILRS_DEMO_REFUSED_KEYRING", String(refused), 1)
        defer { unsetenv("MAILRS_DEMO_REFUSED_KEYRING") }
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        await core.main.start()
        defer { core.main.stop() }
        let limit = ContinuousClock.now + .seconds(10)
        while core.main.banners.isEmpty && ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(10))
        }
        let banner = try #require(core.main.banners.first { $0.account == refused })
        #expect(banner.fix == .signInAgain)
        let row = try #require(core.main.accounts.first { $0.id == refused })
        #expect(row.status?.line == tr("Sign in again to keep syncing"))
        // The accounts around it still show their mail.
        core.main.select(mailbox: .unified(standard: .inbox))
        let listed = ContinuousClock.now + .seconds(10)
        while core.main.rows.isEmpty && ContinuousClock.now < listed {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!core.main.rows.isEmpty)
    }
}
