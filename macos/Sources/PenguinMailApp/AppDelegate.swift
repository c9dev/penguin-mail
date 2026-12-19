import AppKit
import PenguinMailFFI
import PenguinMailModel
import UniformTypeIdentifiers
import UserNotifications

/// What SwiftUI's lifecycle leaves to AppKit: files and links opened with
/// the app, and quitting.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    /// Set by the main scene once the core is open or has failed.
    var start: Start? {
        didSet {
            guard case .running(let core) = start else { return }
            clicks.ready { id, action, target in
                await core.notices.picked(id: id, action: action, target: target)
            }
            // Files and links the app was launched on arrived first.
            let held = waiting
            waiting = []
            for url in held { open(url, in: core) }
        }
    }

    /// Files and links handed to the app before its core was open.
    private var waiting: [URL] = []

    /// Clicks that arrive before the core is open, such as the one that
    /// launched the app.
    let clicks = NoticeClicks()

    /// The center is given its delegate before the app finishes launching,
    /// or the click that launched it is delivered to nobody.
    func applicationWillFinishLaunching(_ notification: Notification) {
        if SystemCenter.available { UNUserNotificationCenter.current().delegate = self }
    }

    /// A banner shows even while the app is in front, as Mail's does.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completionHandler([.banner, .list, .sound])
    }

    /// A click on a notification or one of its buttons.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let id = response.notification.request.identifier
        let action = response.actionIdentifier
        // A reminder carries the target Rust gave it.
        let target = response.notification.request.content.userInfo["target"] as? String
        // The center calls this back on the main thread, as it asks us to.
        nonisolated(unsafe) let finish = completionHandler
        Task { @MainActor in
            // A click before the core is open waits for it.
            await self.clicks.clicked(
                id: id, action: action == UNNotificationDefaultActionIdentifier ? nil : action,
                target: target)
            finish()
        }
    }

    /// Like Mail, the app stays open with no windows.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        guard case .running(let core) = start else {
            waiting += urls
            return
        }
        for url in urls { open(url, in: core) }
    }

    /// A `mailto:` link, a mail file or a calendar file.
    private func open(_ url: URL, in core: AppCore) {
        if url.scheme == "mailto" {
            openMailto(url.absoluteString)
        } else if Self.isCalendar(url) {
            // Calendar files get their windows in their own task.
        } else {
            Task { await core.openMailFile(url) }
        }
    }

    /// Whether `url` is a calendar file, by its name's type.
    static func isCalendar(_ url: URL) -> Bool {
        UTType(filenameExtension: url.pathExtension)?.conforms(to: .calendarEvent) == true
    }

    /// Cmd-Q, the Dock's Quit, logout and restart. Composers keep their
    /// words and held messages go before the app does; if any could not be
    /// kept, the app stays and says so on screen.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard case .running(let core) = start else { return .terminateNow }
        Task {
            let leave = await core.prepareToQuit()
            if leave { core.close() }
            sender.reply(toApplicationShouldTerminate: leave)
        }
        return .terminateLater
    }

    /// The Dock menu: each inbox with unread mail, then the commands.
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        guard case .running(let core) = start else { return nil }
        return core.dockMenu()
    }

    private func openMailto(_ link: String) {
        Task {
            guard case .running(let core) = start else { return }
            do {
                core.openComposer(try await core.mail.mailto(account: nil, uri: link))
            } catch {
                core.main.say((error as? FfiError)?.reason ?? error.localizedDescription)
            }
        }
    }
}
