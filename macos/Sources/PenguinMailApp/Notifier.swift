import AppKit
import PenguinMailFFI
import PenguinMailModel
import UserNotifications

/// One kind of notification, by the buttons it carries. The center keeps a
/// category for each set of buttons, as the GTK app registers its own.
struct NoticeCategory: Equatable {
    struct Action: Equatable {
        let id: String
        let title: String
        /// Reply and Copy Code bring the app forward; the rest work in the
        /// background.
        let foreground: Bool
    }
    let id: String
    let actions: [Action]
}

/// A notification as the center takes it.
struct PostedNotice: Equatable {
    let id: String
    let title: String
    let subtitle: String?
    let body: String
    let category: String
    /// The reminder Rust sends back with a click on it. Nil for mail.
    var target: String? = nil
}

/// What the app needs of the notification center, so a test can stand in
/// for it: the real one needs an app bundle.
@MainActor
protocol NoticeCenter: AnyObject {
    /// Asks for permission and answers whether the person gave it.
    func authorize() async -> Bool
    /// Adds `categories` to the ones the center has.
    func register(_ categories: [NoticeCategory]) async
    /// Adds the notice and answers whether the center took it.
    func add(_ notice: PostedNotice) async -> Bool
    func remove(_ ids: [String])
}

/// The one center and its one authorization, shared by the mail notices and
/// the reminders. The center keeps one set of categories for the whole
/// app, so both register theirs here.
@MainActor
final class NoticeDesk {
    let center: NoticeCenter
    private var categories: [String: NoticeCategory] = [:]
    private var registering: Task<Void, Never>?
    private var granted = false
    private var asking: Task<Bool, Never>?

    init(center: NoticeCenter) { self.center = center }

    /// Whether notices may go up. The prompt is asked once: a notice that
    /// comes while it is open waits for the answer rather than going ahead
    /// of it. A refusal is asked again at the next notice, which the system
    /// answers without a prompt, so turning notifications on in System
    /// Settings later takes effect without a restart.
    func authorized() async -> Bool {
        if granted { return true }
        if let asking { return await asking.value }
        let question = Task { @MainActor in await center.authorize() }
        asking = question
        let answer = await question.value
        asking = nil
        granted = answer
        return answer
    }

    /// Puts `category` among the center's, once. Whoever asks waits until the
    /// center has it: a notice that goes up before its category has no
    /// buttons.
    func register(_ category: NoticeCategory) async {
        if categories[category.id] == nil {
            categories[category.id] = category
            let (all, before) = (Array(categories.values), registering)
            registering = Task { @MainActor [center] in
                await before?.value
                await center.register(all)
            }
        }
        await registering?.value
    }
}

extension NoticeButtonKind {
    /// The name the center's actions carry, which `init(action:)` reads
    /// back.
    var action: String {
        switch self {
        case .archive: "archive"
        case .markRead: "mark-read"
        case .delete: "delete"
        case .reply: "reply"
        case .copyCode: "copy-code"
        }
    }

    init?(action: String) {
        guard let kind = Self.all.first(where: { $0.action == action }) else { return nil }
        self = kind
    }

    private static let all: [NoticeButtonKind] = [.archive, .markRead, .delete, .reply, .copyCode]

    var foreground: Bool { self == .reply || self == .copyCode }
}

/// Posts what Rust says new mail deserves. Rust decides which mail, which
/// buttons and when a notice goes; this hands them to the center.
final class MacNotifier: PenguinMailFFI.Notifier, @unchecked Sendable {
    private let desk: NoticeDesk

    @MainActor init(center: NoticeCenter, desk: NoticeDesk? = nil) {
        self.desk = desk ?? NoticeDesk(center: center)
    }

    func post(notice: NoticeData) {
        Task { @MainActor in await self.show(notice) }
    }

    func withdraw(ids: [String]) {
        Task { @MainActor in self.desk.center.remove(ids) }
    }

    @MainActor private func show(_ notice: NoticeData) async {
        guard await desk.authorized() else { return }
        let category = Self.category(for: notice.buttons)
        await desk.register(category)
        _ = await desk.center.add(
            PostedNotice(
                id: notice.id, title: notice.title, subtitle: notice.subtitle, body: notice.body,
                category: category.id))
    }

    /// The category for a set of buttons.
    static func category(for buttons: [NoticeButtonData]) -> NoticeCategory {
        NoticeCategory(
            id: "mail." + buttons.map(\.kind.action).joined(separator: "+"),
            actions: buttons.map {
                .init(id: $0.kind.action, title: $0.title, foreground: $0.kind.foreground)
            })
    }
}

extension ReminderButtonKind {
    /// The name the center's actions carry.
    var action: String {
        switch self {
        case .join: "join"
        case .snooze: "snooze"
        case .markDone: "done"
        }
    }

    init?(action: String) {
        switch action {
        case "join": self = .join
        case "snooze": self = .snooze
        case "done": self = .markDone
        default: return nil
        }
    }

    /// Join opens the call, so the app comes forward with it; Snooze and Mark
    /// Done work in the background.
    var foreground: Bool { self == .join }
}

/// Says a newer release is out. A click opens the About window, which
/// installs it.
@MainActor
enum UpdateNotice {
    /// What a click on it carries, which no reminder does.
    static let target = "penguin-mail-update"

    /// True when the notification center took it.
    static func post(title: String, body: String, on desk: NoticeDesk) async -> Bool {
        guard await desk.authorized() else { return false }
        let category = NoticeCategory(id: "update", actions: [])
        await desk.register(category)
        // One id, so a second release takes the place of the first.
        return await desk.center.add(
            PostedNotice(
                id: target, title: title, subtitle: nil, body: body, category: category.id, target: target))
    }
}

/// Posts the reminders Rust plans for events and tasks, and tells Rust whether the system
/// took each one, so one it refused is posted again.
final class MacReminders: PenguinMailFFI.ReminderPoster, @unchecked Sendable {
    private let desk: NoticeDesk
    private let heard: @Sendable (String, Bool) -> Void

    /// `heard` is `PenguinMail.reminderPosted`.
    @MainActor init(desk: NoticeDesk, heard: @escaping @Sendable (String, Bool) -> Void) {
        self.desk = desk
        self.heard = heard
    }

    func post(notice: ReminderNoticeData) {
        Task { @MainActor in
            let taken = await self.show(notice)
            self.heard(notice.id, taken)
        }
    }

    func withdraw(ids: [String]) {
        Task { @MainActor in self.desk.center.remove(ids) }
    }

    /// A reminder posted again goes up under the same id, which replaces the
    /// one before.
    @MainActor private func show(_ notice: ReminderNoticeData) async -> Bool {
        guard await desk.authorized() else { return false }
        let category = Self.category(for: notice.buttons)
        await desk.register(category)
        return await desk.center.add(
            PostedNotice(
                id: notice.id, title: notice.title, subtitle: nil, body: notice.body,
                category: category.id, target: notice.target))
    }

    /// The category for a reminder's buttons, apart from mail's.
    static func category(for buttons: [ReminderButtonData]) -> NoticeCategory {
        NoticeCategory(
            id: "reminder." + buttons.map(\.kind.action).joined(separator: "+"),
            actions: buttons.map {
                .init(id: $0.kind.action, title: $0.title, foreground: $0.kind.foreground)
            })
    }
}

/// What a pick on a notification does in the app, once Rust has said what
/// it means.
@MainActor
final class NoticeResponses {
    /// Asks Rust what the pick means: `PenguinMail.notificationChosen`.
    var choose: (String, NoticeButtonKind?) async -> NoticeOutcome = { _, _ in .done }
    var reveal: (ThreadKey) async -> Void = { _ in }
    var reply: (ThreadKey) async -> Void = { _ in }
    var copy: (String) -> Void = { _ in }
    /// Asks Rust what a pick on a reminder means: `PenguinMail.reminderChosen`.
    var chooseReminder: (String, ReminderButtonKind?) async -> ReminderOutcome = { _, _ in .done }
    var showEvent: (EventSpotData) async -> Void = { _ in }
    var showTask: (Int64) async -> Void = { _ in }
    var open: (URL) -> Void = { _ in }
    /// Shows the release a notification was about.
    var showUpdate: () -> Void = {}

    /// `action` is the center's action id: nil for a click on the notice
    /// itself. A reminder carries the `target` Rust gave it.
    func picked(id: String, action: String?, target: String? = nil) async {
        if target == UpdateNotice.target {
            showUpdate()
            return
        }
        if let target {
            await pickedReminder(target: target, action: action)
            return
        }
        let kind = action.flatMap { NoticeButtonKind(action: $0) }
        // An action this app did not register asks for nothing.
        if action != nil, kind == nil { return }
        switch await choose(id, kind) {
        case .open(let key): await reveal(key)
        case .reply(let key):
            await reveal(key)
            await reply(key)
        case .copied(let code): copy(code)
        case .done: break
        }
    }

    private func pickedReminder(target: String, action: String?) async {
        let kind = action.flatMap { ReminderButtonKind(action: $0) }
        if action != nil, kind == nil { return }
        switch await chooseReminder(target, kind) {
        case .show(let spot): await showEvent(spot)
        case .showTask(let id): await showTask(id)
        case .join(let url):
            // Rust gives an https link from the event itself; nothing else
            // is opened on the strength of a notification.
            if let link = URL(string: url), link.scheme == "https" { open(link) }
        case .snoozed, .done: break
        }
    }
}

/// Clicks on notifications that reach the app before its core is open, which
/// is how a click that launched the app arrives. They wait and are answered,
/// in order, once the core is up.
@MainActor
final class NoticeClicks {
    private var waiting: [(id: String, action: String?, target: String?)] = []
    private var answer: ((String, String?, String?) async -> Void)?

    /// A click: answered now when the core is up, else when it is. A
    /// reminder's click carries its `target`.
    func clicked(id: String, action: String?, target: String? = nil) async {
        guard let answer else {
            waiting.append((id, action, target))
            return
        }
        await answer(id, action, target)
    }

    /// The core is up and `answer` is what a click does. Clicks that came
    /// first are answered now.
    func ready(_ answer: @escaping (String, String?, String?) async -> Void) {
        self.answer = answer
        let held = waiting
        waiting = []
        for click in held {
            Task { await answer(click.id, click.action, click.target) }
        }
    }
}

/// The real notification center. It needs an app bundle, so a command-line
/// process, such as the tests, never makes one.
@MainActor
final class SystemCenter: NoticeCenter {
    private let center = UNUserNotificationCenter.current()

    static var available: Bool { Bundle.main.bundleURL.pathExtension == "app" }

    func authorize() async -> Bool {
        (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
    }

    /// The categories the center has, the ones of the last run among them.
    private var known: Set<UNNotificationCategory>?

    /// The center takes a whole set and drops what is not in it, and a
    /// notice still up from before a restart loses the buttons of a category
    /// that went. So the ones it has are read first and stay.
    func register(_ categories: [NoticeCategory]) async {
        if known == nil {
            let before = await center.notificationCategories()
            if known == nil { known = before }
        }
        let all = Self.adding(categories, to: known ?? [])
        known = all
        center.setNotificationCategories(all)
    }

    /// `known` with `categories` in it, each in place of an older one of its
    /// name, whose titles may be in another language.
    nonisolated static func adding(
        _ categories: [NoticeCategory], to known: Set<UNNotificationCategory>
    ) -> Set<UNNotificationCategory> {
        let names = Set(categories.map(\.id))
        return known.filter { !names.contains($0.identifier) }.union(
            categories.map { category in
                UNNotificationCategory(
                    identifier: category.id,
                    actions: category.actions.map {
                        UNNotificationAction(
                            identifier: $0.id, title: $0.title,
                            options: $0.foreground ? [.foreground] : [])
                    },
                    intentIdentifiers: [])
            })
    }

    func add(_ notice: PostedNotice) async -> Bool {
        let content = UNMutableNotificationContent()
        content.title = notice.title
        if let subtitle = notice.subtitle { content.subtitle = subtitle }
        content.body = notice.body
        content.categoryIdentifier = notice.category
        content.sound = .default
        if let target = notice.target { content.userInfo = ["target": target] }
        do {
            try await center.add(
                UNNotificationRequest(identifier: notice.id, content: content, trigger: nil))
            return true
        } catch {
            return false
        }
    }

    func remove(_ ids: [String]) {
        center.removeDeliveredNotifications(withIdentifiers: ids)
        center.removePendingNotificationRequests(withIdentifiers: ids)
    }
}
