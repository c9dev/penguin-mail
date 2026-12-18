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
}

/// What the app needs of the notification center, so a test can stand in
/// for it: the real one needs an app bundle.
@MainActor
protocol NoticeCenter: AnyObject {
    func authorize() async
    func register(_ categories: [NoticeCategory])
    func add(_ notice: PostedNotice)
    func remove(_ ids: [String])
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
    private let center: NoticeCenter
    @MainActor private var categories: [String: NoticeCategory] = [:]
    @MainActor private var authorized = false

    init(center: NoticeCenter) { self.center = center }

    func post(notice: NoticeData) {
        Task { @MainActor in await self.show(notice) }
    }

    func withdraw(ids: [String]) {
        Task { @MainActor in self.center.remove(ids) }
    }

    /// Asks for permission the first time, once.
    @MainActor private func show(_ notice: NoticeData) async {
        if !authorized {
            authorized = true
            await center.authorize()
        }
        let category = Self.category(for: notice.buttons)
        if categories[category.id] == nil {
            categories[category.id] = category
            center.register(Array(categories.values))
        }
        center.add(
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

/// What a pick on a notification does in the app, once Rust has said what
/// it means.
@MainActor
final class NoticeResponses {
    /// Asks Rust what the pick means: `PenguinMail.notificationChosen`.
    var choose: (String, NoticeButtonKind?) async -> NoticeOutcome = { _, _ in .done }
    var reveal: (ThreadKey) -> Void = { _ in }
    var reply: (ThreadKey) async -> Void = { _ in }
    var copy: (String) -> Void = { _ in }

    /// `action` is the center's action id: nil for a click on the notice
    /// itself.
    func picked(id: String, action: String?) async {
        let kind = action.flatMap { NoticeButtonKind(action: $0) }
        // An action this app did not register asks for nothing.
        if action != nil, kind == nil { return }
        switch await choose(id, kind) {
        case .open(let key): reveal(key)
        case .reply(let key):
            reveal(key)
            await reply(key)
        case .copied(let code): copy(code)
        case .done: break
        }
    }
}

/// Clicks on notifications that reach the app before its core is open, which
/// is how a click that launched the app arrives. They wait and are answered,
/// in order, once the core is up.
@MainActor
final class NoticeClicks {
    private var waiting: [(id: String, action: String?)] = []
    private var answer: ((String, String?) async -> Void)?

    /// A click: answered now when the core is up, else when it is.
    func clicked(id: String, action: String?) async {
        guard let answer else {
            waiting.append((id, action))
            return
        }
        await answer(id, action)
    }

    /// The core is up and `answer` is what a click does. Clicks that came
    /// first are answered now.
    func ready(_ answer: @escaping (String, String?) async -> Void) {
        self.answer = answer
        let held = waiting
        waiting = []
        for click in held {
            Task { await answer(click.id, click.action) }
        }
    }
}

/// The real notification center. It needs an app bundle, so a command-line
/// process, such as the tests, never makes one.
@MainActor
final class SystemCenter: NoticeCenter {
    private let center = UNUserNotificationCenter.current()

    static var available: Bool { Bundle.main.bundleURL.pathExtension == "app" }

    func authorize() async {
        _ = try? await center.requestAuthorization(options: [.alert, .sound, .badge])
    }

    func register(_ categories: [NoticeCategory]) {
        center.setNotificationCategories(
            Set(
                categories.map { category in
                    UNNotificationCategory(
                        identifier: category.id,
                        actions: category.actions.map {
                            UNNotificationAction(
                                identifier: $0.id, title: $0.title,
                                options: $0.foreground ? [.foreground] : [])
                        },
                        intentIdentifiers: [])
                }))
    }

    func add(_ notice: PostedNotice) {
        let content = UNMutableNotificationContent()
        content.title = notice.title
        if let subtitle = notice.subtitle { content.subtitle = subtitle }
        content.body = notice.body
        content.categoryIdentifier = notice.category
        content.sound = .default
        center.add(UNNotificationRequest(identifier: notice.id, content: content, trigger: nil))
    }

    func remove(_ ids: [String]) {
        center.removeDeliveredNotifications(withIdentifiers: ids)
        center.removePendingNotificationRequests(withIdentifiers: ids)
    }
}
