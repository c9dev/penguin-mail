import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The menus a message page asks for, and the link preview.
@Suite(.serialized, .takesTurns) @MainActor
struct PageMenuTests {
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

    func opened() async throws -> (MainModel, PenguinMail, ThreadRow) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { model.listState == .loaded && !model.rows.isEmpty }
        let row = try #require(model.rows.first)
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        return (model, mail, row)
    }

    /// The id of the first message the page holds, from its article.
    func firstMessage(_ model: MainModel) throws -> String {
        let html = try #require(model.conversation.page?.html)
        let start = try #require(html.range(of: "id=\"m-"))
        let rest = html[start.upperBound...]
        return String(rest[..<rest.firstIndex(of: "\"")!])
    }

    func titles(_ menu: NSMenu?) -> [String] { menu?.items.map(\.title) ?? [] }

    @Test func aRightClickAsksRustForTheMessagesMenu() async throws {
        let (model, mail, _) = try await opened()
        defer { model.stop(); mail.close() }
        let uri = "mailrs:menu/\(try firstMessage(model))/5/6/1"
        let asked = try #require(model.conversation.pageRequest(uri))
        let menu = await PageMenuBuilder.menu(for: asked, conversation: model.conversation, host: model)
        let names = titles(menu)
        #expect(names.contains(tr("Archive")), "\(names)")
        #expect(names.contains(tr("Flag Color")), "\(names)")
        #expect(!names.contains(tr("Reply")), "the Mac window runs no replies yet: \(names)")
        #expect(model.conversation.pageRequest("mailrs:toggle/x") == nil)
    }

    @Test func copyLinkWithoutTrackersCopiesRustsLink() async throws {
        let (model, mail, _) = try await opened()
        defer { model.stop(); mail.close() }
        let href = "https://example.com/read?id=1&utm_source=news"
        let asked = PageRequestData.link(messageId: "m", href: href, x: 1, y: 2)
        let menu = try #require(await PageMenuBuilder.menu(for: asked, conversation: model.conversation, host: model))
        let clean = try #require(menu.items.first { $0.title == tr("Copy Link Without Trackers") })
        _ = clean.target?.perform(clean.action, with: clean)
        #expect(NSPasteboard.general.string(forType: .string) == "https://example.com/read?id=1")
    }

    @Test func anUnsafeLinkShowsRustsWarning() async throws {
        let (model, mail, _) = try await opened()
        defer { model.stop(); mail.close() }
        let warned = try #require(
            model.conversation.linkPreview(href: "https://evil.example/login", text: "https://bank.example"))
        #expect(warned.reason == tr("The displayed address points to a different site."))
        let fine = try #require(model.conversation.linkPreview(href: "https://example.com/read", text: "Read more"))
        #expect(fine.reason.isEmpty)
    }

    @Test func aClosedConversationDropsItsMenu() async throws {
        let (model, mail, _) = try await opened()
        defer { model.stop(); mail.close() }
        let id = try firstMessage(model)
        #expect(await model.conversation.messageMenu(id, in: .unified(standard: .inbox)) != nil)
        model.select(many: [])
        try await until("the conversation to leave") { model.conversation.key == nil }
        #expect(await model.conversation.messageMenu(id, in: .unified(standard: .inbox)) == nil)
        let asked = PageRequestData.menu(messageId: id, x: 1, y: 2)
        let menu = await PageMenuBuilder.menu(for: asked, conversation: model.conversation, host: model)
        #expect(menu == nil, "a conversation that left shows no menu")
    }
}
