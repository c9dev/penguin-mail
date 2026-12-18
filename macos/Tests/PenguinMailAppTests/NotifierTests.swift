import Foundation
import PenguinMailFFI
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// A center that remembers what it was asked, in place of the system's.
@MainActor
final class FakeCenter: NoticeCenter {
    var authorizations = 0
    var categories: [NoticeCategory] = []
    var added: [PostedNotice] = []
    var removed: [String] = []

    func authorize() async { authorizations += 1 }
    func register(_ categories: [NoticeCategory]) { self.categories = categories }
    func add(_ notice: PostedNotice) { added.append(notice) }
    func remove(_ ids: [String]) { removed += ids }
}

@Suite(.serialized) @MainActor
struct NotifierTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(10)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func notice(_ id: String = "token", buttons: [NoticeButtonKind] = [.markRead, .delete, .reply]) -> NoticeData {
        NoticeData(
            id: id, title: "Ada Lovelace", subtitle: nil, body: "Engine notes",
            buttons: buttons.map { NoticeButtonData(kind: $0, title: $0.action.capitalized) })
    }

    @Test func aNoticeIsPostedWithItsButtons() async throws {
        let center = FakeCenter()
        let notifier = MacNotifier(center: center)
        notifier.post(notice: notice())
        try await until("the notice") { !center.added.isEmpty }
        let posted = try #require(center.added.first)
        #expect(posted.id == "token")
        #expect(posted.title == "Ada Lovelace" && posted.body == "Engine notes")
        let category = try #require(center.categories.first { $0.id == posted.category })
        #expect(category.actions.map(\.id) == ["mark-read", "delete", "reply"])
        // Reply brings the app forward; the others work in the background.
        #expect(category.actions.map(\.foreground) == [false, false, true])
        // Permission is asked once, however many notices come.
        notifier.post(notice: notice("second"))
        try await until("the second notice") { center.added.count == 2 }
        #expect(center.authorizations == 1)
        #expect(center.categories.count == 1)
    }

    @Test func aNoticeWithOtherButtonsGetsItsOwnCategory() async throws {
        let center = FakeCenter()
        let notifier = MacNotifier(center: center)
        notifier.post(notice: notice("a"))
        notifier.post(notice: notice("b", buttons: [.copyCode, .markRead]))
        try await until("both") { center.added.count == 2 }
        #expect(center.categories.count == 2)
        #expect(Set(center.added.map(\.category)).count == 2)
    }

    @Test func aWithdrawnNoticeLeaves() async throws {
        let center = FakeCenter()
        let notifier = MacNotifier(center: center)
        notifier.withdraw(ids: ["token", "other"])
        try await until("the removal") { !center.removed.isEmpty }
        #expect(center.removed == ["token", "other"])
    }

    @Test func openingANoticeRevealsTheThread() async throws {
        let responses = NoticeResponses()
        let key = ThreadKey(account: 1, threadId: "t", messageId: nil)
        var asked: [(String, NoticeButtonKind?)] = []
        var revealed: [ThreadKey] = []
        responses.choose = { id, button in
            asked.append((id, button))
            return .open(key: key)
        }
        responses.reveal = { revealed.append($0) }
        await responses.picked(id: "token", action: nil)
        #expect(asked.count == 1 && asked[0].0 == "token" && asked[0].1 == nil)
        #expect(revealed == [key])
    }

    @Test func aNoticeClickedBeforeTheCoreIsUpOpensItsThreadOnceItIs() async throws {
        let clicks = NoticeClicks()
        var answered: [String] = []
        // The click that launched the app comes first.
        await clicks.clicked(id: "launch", action: nil)
        await clicks.clicked(id: "again", action: "reply")
        #expect(answered.isEmpty, "nothing is answered with no core")
        clicks.ready { id, action in answered.append("\(id):\(action ?? "-")") }
        try await until("the held clicks") { answered.count == 2 }
        #expect(answered == ["launch:-", "again:reply"], "in the order they came")
        // After that, a click is answered at once.
        await clicks.clicked(id: "later", action: nil)
        #expect(answered.last == "later:-")
    }

    @Test func replyOpensAComposer() async throws {
        let responses = NoticeResponses()
        let key = ThreadKey(account: 1, threadId: "t", messageId: nil)
        var replied: [ThreadKey] = []
        var revealed: [ThreadKey] = []
        responses.choose = { _, button in
            #expect(button == .reply)
            return .reply(key: key)
        }
        responses.reveal = { revealed.append($0) }
        responses.reply = { replied.append($0) }
        await responses.picked(id: "token", action: "reply")
        #expect(revealed == [key] && replied == [key])
    }

    @Test func aCopiedCodeGoesToTheClipboardAndAStrangeActionAsksNothing() async throws {
        let responses = NoticeResponses()
        var copied: [String] = []
        var asked = 0
        responses.choose = { _, _ in
            asked += 1
            return .copied(code: "123456")
        }
        responses.copy = { copied.append($0) }
        await responses.picked(id: "token", action: "copy-code")
        #expect(copied == ["123456"])
        await responses.picked(id: "token", action: "com.apple.UNNotificationDismissActionIdentifier")
        #expect(asked == 1, "an action nobody registered is not put to Rust")
    }
}
