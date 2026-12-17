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

    @Test func aRefusedKeychainLeadsToTheSignInPage() async throws {
        let first = try AppCore.open(demo: true)
        // The demo's account that signs in with a form of its own servers,
        // as an IMAP account does.
        var imap: Int64?
        for account in try await first.mail.accounts() {
            if case .form = try await first.mail.signInAgainRoute(account: account.id) {
                imap = account.id
                break
            }
        }
        first.close()
        let refused = try #require(imap, "the demo has an account that signs in with a form")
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
        // Pressing the banner's button signs the account in again.
        core.main.press(banner)
        let opened = ContinuousClock.now + .seconds(10)
        while !isPassword(core.setup?.page) && ContinuousClock.now < opened {
            try await Task.sleep(for: .milliseconds(10))
        }
        guard case .password(let page) = try #require(core.setup).page else {
            Issue.record("the banner opens the account's password page: \(String(describing: core.setup?.page))")
            return
        }
        let row = try #require(core.main.accounts.first { $0.id == refused })
        #expect(page.title == row.email, "the page is for this account")
        #expect(!page.lede.isEmpty, "and says why it asks again")
        core.sheetClosed()
    }

    func isPassword(_ page: AccountSetup.Page?) -> Bool {
        if case .password = page { return true }
        return false
    }
}
