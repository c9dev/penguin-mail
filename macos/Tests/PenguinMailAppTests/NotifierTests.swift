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
    /// What the person answers the prompt, and whether the center takes what
    /// is added.
    var grants = true
    var takes = true
    /// While set, the prompt stays open until `answer()`.
    var holdsPrompt = false
    private var open: [CheckedContinuation<Void, Never>] = []

    func authorize() async -> Bool {
        authorizations += 1
        if holdsPrompt { await withCheckedContinuation { open.append($0) } }
        return grants
    }

    func answer() {
        holdsPrompt = false
        let waiting = open
        open = []
        for one in waiting { one.resume() }
    }

    func register(_ categories: [NoticeCategory]) { self.categories = categories }

    func add(_ notice: PostedNotice) async -> Bool {
        guard takes else { return false }
        added.append(notice)
        return true
    }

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

    /// Two mails at once: the second notice waits until the center knows the
    /// category too, or it goes up without its buttons.
    @Test func aSecondNoticeWaitsForTheCategoryOfTheFirst() async throws {
        final class SlowCenter: NoticeCenter {
            var order: [String] = []
            var held: CheckedContinuation<Void, Never>?
            func authorize() async -> Bool { true }
            func register(_ categories: [NoticeCategory]) async {
                order.append("asked")
                await withCheckedContinuation { held = $0 }
                order.append("registered")
            }
            func add(_ notice: PostedNotice) async -> Bool {
                order.append(notice.id)
                return true
            }
            func remove(_ ids: [String]) {}
        }
        let center = SlowCenter()
        let notifier = MacNotifier(center: center)
        notifier.post(notice: notice("one"))
        notifier.post(notice: notice("two"))
        try await until("the first registration") { center.held != nil }
        for _ in 0..<50 { await Task.yield() }
        #expect(center.order == ["asked"], "neither is up yet")
        center.held?.resume()
        try await until("both notices") { center.order.count == 4 }
        #expect(center.order.prefix(2) == ["asked", "registered"])
        #expect(Set(center.order.suffix(2)) == ["one", "two"])
    }

    /// The center replaces its whole set, and a notice from before a restart
    /// keeps its buttons only while its category is in it.
    @Test func aNewRunKeepsTheCategoriesOfTheLastOne() throws {
        func kind(_ id: String, _ title: String) -> NoticeCategory {
            NoticeCategory(id: id, actions: [.init(id: "archive", title: title, foreground: false)])
        }
        let last = SystemCenter.adding([kind("mail.archive", "Archive"), kind("mail.reply", "Reply")], to: [])
        let now = SystemCenter.adding([kind("mail.archive", "Arquivar"), kind("update", "")], to: last)
        #expect(Set(now.map(\.identifier)) == ["mail.archive", "mail.reply", "update"])
        let archive = try #require(now.first { $0.identifier == "mail.archive" })
        #expect(archive.actions.map(\.title) == ["Arquivar"], "a new title takes the place of the old one")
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

    /// Phase D review M2: a notice that comes while the prompt is open waits
    /// for the answer, and the prompt is asked once.
    @Test func aNoticeWaitsForTheAuthorizationAnswer() async throws {
        let center = FakeCenter()
        center.holdsPrompt = true
        let notifier = MacNotifier(center: center)
        notifier.post(notice: notice("first"))
        try await until("the prompt") { center.authorizations == 1 }
        notifier.post(notice: notice("second"))
        try await Task.sleep(for: .milliseconds(100))
        #expect(center.added.isEmpty, "nothing goes up before the person answers")
        center.answer()
        try await until("both notices") { center.added.count == 2 }
        #expect(Set(center.added.map(\.id)) == ["first", "second"])
        #expect(center.authorizations == 1)
    }

    @Test func aRefusalPostsNothingAndIsAskedAgainNextTime() async throws {
        let center = FakeCenter()
        center.grants = false
        let notifier = MacNotifier(center: center)
        notifier.post(notice: notice("first"))
        try await until("the first answer") { center.authorizations == 1 }
        try await Task.sleep(for: .milliseconds(50))
        #expect(center.added.isEmpty)
        // The person turns notifications on in System Settings.
        center.grants = true
        notifier.post(notice: notice("second"))
        try await until("the second notice") { !center.added.isEmpty }
        #expect(center.added.map(\.id) == ["second"])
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
        clicks.ready { id, action, _ in answered.append("\(id):\(action ?? "-")") }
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
