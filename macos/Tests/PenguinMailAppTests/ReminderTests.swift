import Foundation
import PenguinMailFFI
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// Event reminders: what is posted from Rust's words, what Rust hears back,
/// and what a click on one does.
@Suite(.serialized) @MainActor
struct ReminderTests {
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

    func reminder(_ id: String = "event-reminder/1/primary/call/0/10") -> ReminderNoticeData {
        ReminderNoticeData(
            id: id, target: "{\"call\":1}", title: "Call with Rita",
            body: "In 10 minutes, 14:00 to 14:30",
            buttons: [
                ReminderButtonData(kind: .join, title: "Join"),
                ReminderButtonData(kind: .snooze, title: "Snooze 5 Minutes"),
            ])
    }

    /// The answers Rust hears, in order.
    final class Heard: @unchecked Sendable {
        private let lock = NSLock()
        private var answers: [(String, Bool)] = []
        func say(_ id: String, _ taken: Bool) {
            lock.lock()
            answers.append((id, taken))
            lock.unlock()
        }
        var all: [(String, Bool)] {
            lock.lock()
            defer { lock.unlock() }
            return answers
        }
    }

    @Test func aReminderIsPostedWithRustsButtons() async throws {
        let center = FakeCenter()
        let heard = Heard()
        let reminders = MacReminders(desk: NoticeDesk(center: center)) { heard.say($0, $1) }
        reminders.post(notice: reminder())
        try await until("the reminder") { !center.added.isEmpty }
        let posted = try #require(center.added.first)
        #expect(posted.id == "event-reminder/1/primary/call/0/10")
        #expect(posted.title == "Call with Rita" && posted.body == "In 10 minutes, 14:00 to 14:30")
        #expect(posted.target == "{\"call\":1}", "the click gives Rust its target back")
        let category = try #require(center.categories.first { $0.id == posted.category })
        #expect(category.actions.map(\.id) == ["join", "snooze"])
        #expect(category.actions.map(\.title) == ["Join", "Snooze 5 Minutes"])
        // Join opens the call, so it brings the app forward; Snooze does not.
        #expect(category.actions.map(\.foreground) == [true, false])
    }

    @Test func rustHearsThatTheSystemTookIt() async throws {
        let center = FakeCenter()
        let heard = Heard()
        let reminders = MacReminders(desk: NoticeDesk(center: center)) { heard.say($0, $1) }
        reminders.post(notice: reminder("one"))
        try await until("the answer") { heard.all.count == 1 }
        #expect(heard.all[0].0 == "one" && heard.all[0].1)
        // A center that refuses is told to Rust as a refusal, so it is
        // posted again.
        center.takes = false
        reminders.post(notice: reminder("two"))
        try await until("the refusal") { heard.all.count == 2 }
        #expect(heard.all[1].0 == "two" && !heard.all[1].1)
        // So is a person who said no to notifications.
        center.takes = true
        center.grants = false
        let refused = FakeCenter()
        refused.grants = false
        let none = MacReminders(desk: NoticeDesk(center: refused)) { heard.say($0, $1) }
        none.post(notice: reminder("three"))
        try await until("the refusal of the prompt") { heard.all.count == 3 }
        #expect(!heard.all[2].1 && refused.added.isEmpty)
    }

    @Test func mailAndRemindersShareTheCentersCategoriesAndItsOnePrompt() async throws {
        let center = FakeCenter()
        let desk = NoticeDesk(center: center)
        let notifier = MacNotifier(center: center, desk: desk)
        let reminders = MacReminders(desk: desk) { _, _ in }
        notifier.post(
            notice: NoticeData(
                id: "mail", title: "Ada", subtitle: nil, body: "Notes",
                buttons: [NoticeButtonData(kind: .delete, title: "Delete")]))
        reminders.post(notice: reminder())
        try await until("both") { center.added.count == 2 }
        #expect(center.authorizations == 1)
        #expect(center.categories.count == 2, "registering one set does not drop the other")
    }

    @Test func joinOpensRustsLink() async throws {
        let responses = NoticeResponses()
        var asked: [(String, ReminderButtonKind?)] = []
        var opened: [URL] = []
        responses.chooseReminder = { target, button in
            asked.append((target, button))
            return .join(url: "https://meet.google.com/pmd-demo-call")
        }
        responses.open = { opened.append($0) }
        await responses.picked(id: "event-reminder/x", action: "join", target: "T")
        #expect(asked.count == 1 && asked[0].0 == "T" && asked[0].1 == .join)
        #expect(opened == [URL(string: "https://meet.google.com/pmd-demo-call")])
        // Only an https link is opened on a notification's say.
        responses.chooseReminder = { _, _ in .join(url: "file:///etc/hosts") }
        await responses.picked(id: "event-reminder/x", action: "join", target: "T")
        #expect(opened.count == 1)
    }

    @Test func aClickShowsTheEventInTheCalendar() async throws {
        let responses = NoticeResponses()
        let spot = EventSpotData(account: 1, calendar: "primary", id: "democallrita", start: 5)
        var shown: [EventSpotData] = []
        var asked: [ReminderButtonKind?] = []
        responses.chooseReminder = { _, button in
            asked.append(button)
            return .show(spot: spot)
        }
        responses.showEvent = { shown.append($0) }
        await responses.picked(id: "event-reminder/x", action: nil, target: "T")
        #expect(shown == [spot] && asked == [nil])
        // A reminder's click never goes down the mail path.
        responses.choose = { _, _ in
            Issue.record("a reminder was put to the mail rules")
            return .done
        }
        await responses.picked(id: "event-reminder/x", action: nil, target: "T")
        // A button this app did not register asks for nothing.
        await responses.picked(id: "x", action: "com.apple.UNNotificationDismissActionIdentifier", target: "T")
        #expect(asked == [nil, nil])
    }

    @Test func snoozeWithdrawsTheBanner() async throws {
        let center = FakeCenter()
        let reminders = MacReminders(desk: NoticeDesk(center: center)) { _, _ in }
        reminders.withdraw(ids: ["event-reminder/x"])
        try await until("the removal") { !center.removed.isEmpty }
        #expect(center.removed == ["event-reminder/x"])
        // The button itself is Rust's to answer, and leaves the app nothing
        // to open or show.
        let responses = NoticeResponses()
        var shown = 0
        responses.chooseReminder = { _, button in
            #expect(button == .snooze)
            return .snoozed
        }
        responses.showEvent = { _ in shown += 1 }
        responses.open = { _ in shown += 1 }
        await responses.picked(id: "event-reminder/x", action: "snooze", target: "T")
        #expect(shown == 0)
    }

    @Test func aReminderClickedBeforeTheCoreIsUpWaitsForIt() async throws {
        let clicks = NoticeClicks()
        var answered: [String] = []
        await clicks.clicked(id: "event-reminder/x", action: "snooze", target: "T")
        #expect(answered.isEmpty)
        clicks.ready { id, action, target in answered.append("\(id):\(action ?? "-"):\(target ?? "-")") }
        try await until("the held click") { answered.count == 1 }
        #expect(answered == ["event-reminder/x:snooze:T"], "its target comes with it")
    }

    @Test func aTasksReminderOpensItAndItsButtonsStayInTheBackground() async throws {
        let category = MacReminders.category(for: [
            ReminderButtonData(kind: .markDone, title: "Mark Done"),
            ReminderButtonData(kind: .snooze, title: "Snooze 5 Minutes"),
        ])
        #expect(category.actions.map(\.id) == ["done", "snooze"])
        #expect(category.actions.allSatisfy { !$0.foreground })
        let responses = NoticeResponses()
        var asked: [ReminderButtonKind?] = []
        var shown: [Int64] = []
        responses.chooseReminder = { _, button in
            asked.append(button)
            return button == nil ? .showTask(id: 7) : .done
        }
        responses.showTask = { shown.append($0) }
        await responses.picked(id: "task-7", action: nil, target: "task-7")
        await responses.picked(id: "task-7", action: "done", target: "task-7")
        #expect(asked == [nil, .markDone] && shown == [7])
    }
}
