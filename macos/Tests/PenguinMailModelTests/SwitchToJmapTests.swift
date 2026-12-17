import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Switch to JMAP sheet's model on a demo core, which cannot switch an
/// account and says so. Demo cores share the demo's folders, so these take
/// turns.
@Suite(.serialized, .takesTurns) @MainActor
struct SwitchToJmapTests {
    /// The demo's Fastmail account, once the look for its JMAP session ran.
    func switchable(_ mail: PenguinMail) async throws -> AccountRow {
        let limit = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < limit {
            if let found = try await mail.accounts().first(where: { $0.canSwitchToJmap }) {
                return found
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        throw CancellationError()
    }

    func opened() async throws -> (SwitchToJmap, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let account = try await switchable(mail)
        let sheet = try #require(await SwitchToJmap.open(mail: mail, account: account.id))
        await sheet.load()
        return (sheet, mail)
    }

    @Test func theSheetSaysWhatChangesAndWhatStays() async throws {
        let (sheet, mail) = try await opened()
        defer { sheet.close(); mail.close() }
        let offer = try #require(sheet.offer)
        #expect(offer.secretTitle == tr("API Token"))
        #expect(offer.changes.contains { $0.title == tr("New mail arrives as it is sent") })
        #expect(offer.stays.contains { $0.title == tr("Your own data") })
        #expect(!sheet.canSwitch, "nothing is typed")
        sheet.secret = "fmu1-token"
        #expect(sheet.canSwitch)
    }

    @Test func anAccountWithNoJmapSessionOpensNoSheet() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        _ = try await switchable(mail)
        let other = try #require(try await mail.accounts().first { !$0.canSwitchToJmap })
        #expect(await SwitchToJmap.open(mail: mail, account: other.id) == nil)
    }

    @Test func theDemoRefusalShowsInRustsWordsAndKeepsTheSecret() async throws {
        let (sheet, mail) = try await opened()
        defer { sheet.close(); mail.close() }
        sheet.secret = "fmu1-token"
        await sheet.switchNow()
        let failure = try #require(sheet.failure)
        #expect(failure.line.hasPrefix(tr("Could not switch to JMAP: ").replacing("{reason}", with: "")))
        #expect(failure.line.contains(tr("Your IMAP account is unchanged.")))
        #expect(!failure.again)
        #expect(sheet.phase == .offer, "the field is back, with what was typed")
        #expect(sheet.secret == "fmu1-token")
    }

    @Test func aClosedSwitchSheetDropsItsAnswer() async throws {
        let (sheet, mail) = try await opened()
        defer { mail.close() }
        var finished = 0
        sheet.finished = { _, _ in finished += 1 }
        sheet.secret = "fmu1-token"
        let running = Task { await sheet.switchNow() }
        // Closed while the core works: the task runs to its first wait on
        // the core, and nothing between this check and `close` suspends.
        while sheet.phase != .running { await Task.yield() }
        sheet.close()
        await running.value
        #expect(sheet.failure == nil, "a sheet that is gone says nothing")
        #expect(finished == 0)
    }

    @Test func theBrowserSignInSaysWhyTheDemoCannotAndLeavesTheWait() async throws {
        let (sheet, mail) = try await opened()
        defer { sheet.close(); mail.close() }
        await sheet.signInWithBrowser()
        #expect(sheet.failure != nil)
        #expect(sheet.phase == .offer, "the wait ended")
    }
}
