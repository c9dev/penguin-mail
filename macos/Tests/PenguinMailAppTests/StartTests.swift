import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// Starting the app: the core it opens, a second copy, no accounts, and a
/// window closing before Rust answers. Demo cores share the demo's
/// folders and the environment is the process's, so these take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct StartTests {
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

    /// Points the data and config folders at one of this test's own.
    func realFolder(_ name: String) throws -> URL {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-mail-\(name)-\(ProcessInfo.processInfo.processIdentifier)")
        try? FileManager.default.removeItem(at: root)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("data"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("config"), withIntermediateDirectories: true)
        setenv("MAILRS_DATA_DIR", root.appendingPathComponent("data").path, 1)
        setenv("MAILRS_CONFIG", root.appendingPathComponent("config/config.toml").path, 1)
        return root
    }

    func leave(_ root: URL) {
        unsetenv("MAILRS_DATA_DIR")
        unsetenv("MAILRS_CONFIG")
        try? FileManager.default.removeItem(at: root)
    }

    /// The checks open mail and write pictures of windows to a folder.
    @Test func onlyTheDemoRunsTheWindowChecks() {
        #expect(AppCore.demoAsks(for: "--demo-tour", arguments: ["app", "--demo", "--demo-tour"]))
        #expect(!AppCore.demoAsks(for: "--demo-tour", arguments: ["app", "--demo-tour"]))
        #expect(!AppCore.demoAsks(for: "--demo-tour", arguments: ["app", "--demo"]))
    }

    @Test func theDemoCoreOpensAndListsAccounts() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let accounts = try await core.mail.accounts()
        // Three sample Gmail accounts, then Fastmail, Outlook and a server
        // of the person's own.
        #expect(accounts.count == 6)
    }

    @Test func aMessageThatStartsAsMarkdownKeepsItsSource() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        var draft = try await core.mail.blank(account: nil)
        draft.html = "<p>Hello <strong>Ann</strong></p>"
        draft = try await core.mail.switchFormat(draft: draft, to: .markdown)
        #expect(draft.format == .markdown)
        core.openComposer(draft)
        try await until("the composer's draft") { core.pending[draft.composer] != nil }
        let opened = try #require(core.pending[draft.composer]).draft
        #expect(opened.format == .markdown)
        #expect(opened.markdown.contains("**Ann**"))
    }

    @Test func aSecondCoreOnTheSameRealFolderIsRefused() throws {

        let root = try realFolder("second-copy")
        defer { leave(root) }
        let first = try AppCore.open(demo: false)
        defer { first.close() }
        do {
            let second = try AppCore.open(demo: false)
            second.close()
            Issue.record("a second copy opened on the same folder")
        } catch let FfiError.Failed(reason) {
            #expect(reason.contains("Another copy of Penguin Mail"), "\(reason)")
        }
    }

    @Test func noAccountsShowsWelcome() async throws {
        let root = try realFolder("welcome")
        defer { leave(root) }
        let core = try AppCore.open(demo: false)
        defer { core.close() }
        let model = MainModel(mail: core.mail)
        #expect(!model.needsWelcome, "nothing is known before the sidebar is read")
        await model.start()
        defer { model.stop() }
        #expect(model.accounts.isEmpty)
        #expect(model.needsWelcome)
    }

    @Test func aClosedConversationDropsItsAnswer() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let main = MainModel(mail: core.mail)
        await main.start()
        defer { main.stop() }
        main.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !main.rows.isEmpty }
        let key = main.rows[0].key
        // One conversation is asked and left at once; another, asked the
        // same, shows that an answer was on its way.
        let closed = Conversation(mail: core.mail)
        closed.show(key)
        closed.leave()
        let open = Conversation(mail: core.mail)
        open.show(key)
        defer { open.leave() }
        try await until("the open conversation's page") { open.page != nil }
        try await Task.sleep(for: .milliseconds(300))
        #expect(closed.page == nil)
        #expect(closed.key == nil)
    }
}
