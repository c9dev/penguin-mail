import Foundation
import PenguinMailFFI
import Testing

@testable import PenguinMailUI

/// Several demo cores in one process share the demo's folders, so these
/// tests take turns.
@Suite(.serialized) @MainActor
struct MainModelTests {
    /// Waits for `done`, which the main actor's turns make true, up to a
    /// generous limit so a failure is a message and not a hang.
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        return (model, mail)
    }

    @Test func selectingTheInboxFillsTheList() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        #expect(!model.accounts.isEmpty)
        #expect(!model.mailboxes.isEmpty)
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        #expect(model.mailbox == .unified(standard: .inbox))
        #expect(!model.listTitle.isEmpty)
        #expect(model.listState == .loaded)
    }

    @Test func archivingTheSelectedThreadSelectsTheNext() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let first = model.rows[0].key
        let second = model.rows[1].key
        model.select(thread: first)
        try await until("the conversation") { model.page != nil }
        await model.perform(.archive)
        #expect(model.selection == second)
        try await until("the archived row to leave") { !model.rows.contains { $0.key == first } }
        #expect(model.selection == second)
        try await until("the next conversation") { model.page != nil }
    }

    @Test func aJapaneseSubjectReachesTheRowUnchanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        // The thread is two days old, so it may be on a later page.
        while !model.rows.contains(where: { $0.subject == "会議の資料について" }) && model.hasMore {
            let have = model.rows.count
            model.loadMore()
            try await until("the next page") { model.rows.count > have || !model.hasMore }
        }
        let row = try #require(model.rows.first { $0.subject == "会議の資料について" })
        #expect(row.from == "أحمد المنصوري")
        model.select(thread: row.key)
        try await until("the Japanese page") { model.page?.html.contains("明日の会議の資料を添付します") == true }
    }

    @Test func aSidebarRefreshFollowsAccountsChanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = model.sidebarReads
        model.engineChanged(.accountsChanged)
        try await until("the sidebar read") { model.sidebarReads > before }
    }

    @Test func anAccountThatLeavesTakesItsRowsAndOpenThreadWithIt() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        let leaving = model.rows[0].account
        model.select(thread: model.rows[0].key)
        try await until("the conversation") { model.page != nil }
        model.apply(accounts: model.accounts.filter { $0.id != leaving })
        #expect(model.selection == nil)
        #expect(model.page == nil)
        #expect(!model.rows.contains { $0.account == leaving })
    }

    @Test func aThreadLeftBehindNeverShowsItsPage() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 1 }
        let first = model.rows[0].key
        let second = model.rows[1].key
        model.select(thread: first)
        model.select(thread: second)
        try await until("the second page") { model.page != nil }
        #expect(model.selection == second)
        // Whatever the first thread sends after this reaches no one.
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.selection == second)
        let subject = try #require(model.rows.first { $0.key == first }?.subject)
        #expect(model.page?.html.contains(subject) != true || subject.isEmpty)
    }
}
