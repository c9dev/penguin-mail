import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The warning over the list for an account whose server is nearly full,
/// against the demo core: its first account is, and Rust shows the band
/// over All Inboxes and that account's own mailboxes only.
@Suite(.serialized, .takesTurns) @MainActor
struct StorageBandTests {
    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        return (model, mail)
    }

    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit { Issue.record("timed out: \(what)"); return }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    /// The first look comes after a second. The app's listener says
    /// `StorageChanged` when it lands; these tests hear nothing, so they ask
    /// again as that event would make the model do.
    func inbox(_ model: MainModel) async throws {
        model.select(mailbox: .unified(standard: .inbox))
        let limit = ContinuousClock.now + .seconds(30)
        while model.storageBands.isEmpty {
            if ContinuousClock.now > limit { Issue.record("no band"); return }
            try await Task.sleep(for: .milliseconds(200))
            await model.refreshStorageBands()
        }
    }

    @Test func aNearlyFullAccountShowsItsBandOverAllInboxes() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await inbox(model)
        let band = try #require(model.storageBands.first)
        #expect(band.line.hasSuffix("% full"), "\(band.line)")
        #expect(!band.full)
    }

    @Test func aSearchAndAnotherAccountsMailboxShowNoBand() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await inbox(model)
        let band = try #require(model.storageBands.first)
        model.select(mailbox: .standard(account: band.account + 1, standard: .sent))
        #expect(model.storageBands.isEmpty, "a mailbox change clears the band at once")
        await model.refreshStorageBands()
        #expect(model.storageBands.isEmpty)
        model.select(mailbox: .standard(account: band.account, standard: .sent))
        try await until("its own mailbox") { !model.storageBands.isEmpty }
        #expect(model.storageBands.count == 1, "its own mailboxes show it")
    }

    @Test func closingABandTakesItDownAndRustKeepsItDown() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await inbox(model)
        let band = try #require(model.storageBands.first)
        model.hideStorageBand(band)
        #expect(model.storageBands.isEmpty)
        try await Task.sleep(for: .milliseconds(100))
        await model.refreshStorageBands()
        #expect(model.storageBands.isEmpty, "asking again does not bring it back")
    }

    @Test func reviewingStorageOpensSettingsOnTheAccountAndKeepsTheBandDown() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await inbox(model)
        let band = try #require(model.storageBands.first)
        var shown: Int64?
        model.showAccount = { shown = $0 }
        model.reviewStorage(band)
        #expect(shown == band.account)
        #expect(model.storageBands.isEmpty)
        try await Task.sleep(for: .milliseconds(300))
        await model.refreshStorageBands()
        #expect(model.storageBands.isEmpty, "the dismissal holds at the same level")
    }

    @Test func aLateAnswerForAnotherMailboxIsDropped() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await inbox(model)
        let late = model.storageBands
        model.select(mailbox: .outbox)
        try await Task.sleep(for: .milliseconds(300))
        // The first read is held until the window has moved on; the one
        // after it answers at once.
        let (gate, release) = AsyncStream<Void>.makeStream()
        var held = false
        model.bandReader = { _ in
            if !held {
                held = true
                for await _ in gate { break }
                return late
            }
            return []
        }
        let reading = Task { await model.refreshStorageBands() }
        try await until("the read is held") { held }
        model.select(mailbox: .standard(account: late[0].account + 1, standard: .sent))
        release.yield()
        await reading.value
        model.bandReader = nil
        #expect(model.storageBands.isEmpty, "an answer for the mailbox left behind is dropped")
    }

    @Test func theBandRendersInLightAndDark() async throws {
        let band = StorageBandData(
            account: 1, address: "dana@work.example",
            line: "dana@work.example is 95% full", full: false)
        let full = StorageBandData(
            account: 2, address: "dana@home.example",
            line: "dana@home.example is full and may refuse new mail", full: true)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            for (name, data) in [("nearly", band), ("full", full)] {
                let drawn = try pictures.render(
                    StorageBandView(band: data, review: {}, hide: {}),
                    named: "storage-band-\(name)-\(dark ? "dark" : "light")", dark: dark,
                    size: CGSize(width: 520, height: 64))
                #expect(drawn > 100, "the band draws: \(drawn) inked pixels")
            }
        }
    }
}
