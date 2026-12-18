import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The inbox's category tabs and Categorize Sender.
@Suite(.serialized, .takesTurns) @MainActor
struct CategoryTests {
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
        try await until("the sidebar and rows") { model.sidebar != nil && model.rows.count >= 3 }
        return (model, mail)
    }

    @Test func theDemoInboxShowsItsCategories() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the bar") { model.categoryBar != nil }
        #expect(model.categoryBar?.chips.map(\.title) == ["All", "Primary", "Updates", "Promotions", "Social"].map { tr($0) })
        model.select(mailbox: .unified(standard: .sent))
        #expect(model.categoryBar == nil, "no bar over Sent")
    }

    @Test func choosingACategoryListsIt() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the bar") { model.categoryBar != nil }
        let before = model.categoryBar?.selected
        let other: CategoryKind = before == .social ? .updates : .social
        model.showCategory(other)
        #expect(model.categoryBar?.selected == other)
        try await until("Rust to keep it") {
            model.categoryBar?.selected == other && model.listState == .loaded
        }
    }

    @Test func categorizeSenderSaysRustsLine() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        // Nothing open: nothing to categorize, and nothing said.
        await model.categorizeSender(.promotions)
        #expect(model.toast == nil, "\(model.toast ?? "")")
        let row = try #require(model.rows.first)
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        await model.categorizeSender(.promotions)
        #expect(model.toast?.contains(tr("Promotions")) == true, "\(model.toast ?? "")")
    }

    @Test func aClosedWindowDropsTheBarsLateAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the bar") { model.categoryBar != nil }
        let late = model.categoryBar
        model.categoryBar = nil
        // Rust's answer is held until the window has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.barReader = {
            for await _ in gate { break }
            return late
        }
        let reading = Task { await model.refreshCategoryBar() }
        await Task.yield()
        model.stop()
        release.yield()
        await reading.value
        #expect(model.categoryBar == nil, "a closed window keeps no late bar")
    }
}

@Suite(.serialized, .takesTurns) @MainActor
struct CategoryRenderTests {
    @Test func theBarRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        model.select(mailbox: .unified(standard: .inbox))
        let limit = ContinuousClock.now + .seconds(60)
        while model.categoryBar == nil {
            if ContinuousClock.now > limit { Issue.record("no bar"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let bar = try #require(model.categoryBar)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                CategoryBar(model: model, bar: bar), named: dark ? "categories-dark" : "categories-light",
                dark: dark, size: CGSize(width: 380, height: 44))
            #expect(drawn > 100, "the bar draws: \(drawn) inked pixels")
        }
    }
}
