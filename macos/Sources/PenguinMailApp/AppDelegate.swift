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
            openFirstWindow()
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

    /// Set once the app has launched: whether macOS did it at login. The
    /// event that says so is gone after the launch.
    private var atLogin: Bool?
    private var firstWindowDone = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        atLogin = LoginItem.startedThisCopy
        openFirstWindow()
    }

    /// The core and the launch arrive in either order.
    private func openFirstWindow() {
        guard !firstWindowDone, let atLogin, case .running(let core) = start else { return }
        firstWindowDone = true
        core.firstWindow(atLogin: atLogin)
    }

    /// A click on the Dock icon, or the app opened again, with no window
    /// open.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        guard !hasVisibleWindows, case .running(let core) = start, core.holdsFirstWindow else { return true }
        core.showMain()
        return false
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
            core.openCalendarFile(url)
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
        Quit.waits = true
        Task {
            let leave = await core.prepareToQuit()
            if leave {
                core.close()
                Relaunch.leaving()
            } else {
                // A composer kept the app open: Restart waits for the next ask.
                Relaunch.wanted = nil
            }
            Quit.waits = false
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

/// Restart, which a new language and a new version wait for: the app quits the usual way,
/// with every composer kept, and a small shell starts it again once this
/// process has ended, so the two copies never open the store together.
@MainActor
enum Relaunch {
    enum Kind { case sameVersion, update }

    /// Restart asked the app to quit.
    static var wanted: Kind?

    /// Quits, and starts again after.
    static func now() { quit(.sameVersion) }

    /// Quits, puts the new version in and starts that.
    static func intoUpdate() { quit(.update) }

    private static func quit(_ kind: Kind) {
        wanted = kind
        // The quit waits in a run loop of its own while a task keeps the
        // composers. Started from inside a task, it would hold the main
        // queue that task needs, and never end.
        RunLoop.main.perform {
            MainActor.assumeIsolated { Quit.now() }
        }
    }

    /// The last step before the app goes, with its core closed.
    static func leaving() {
        switch wanted {
        case .sameVersion: afterThisCopyEnds()
        case .update:
            if !finishUpdate(arguments: Array(CommandLine.arguments.dropFirst())) { afterThisCopyEnds() }
        case nil: break
        }
    }

    /// Starts a shell that waits for this process to end and opens the
    /// bundle again with the same arguments, such as `--demo`. Outside a
    /// bundle, as in tests, there is nothing to open.
    static func afterThisCopyEnds() {
        let bundle = Bundle.main.bundleURL
        guard bundle.pathExtension == "app" else { return }
        let shell = Process()
        shell.executableURL = URL(fileURLWithPath: "/bin/sh")
        shell.arguments = [
            "-c",
            "pid=$0; app=$1; shift; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$app\" --args \"$@\"",
            String(ProcessInfo.processInfo.processIdentifier), bundle.path,
        ] + CommandLine.arguments.dropFirst()
        try? shell.run()
    }
}

/// Quits, for the app's own buttons. AppKit holds a second Cmd-Q while the
/// first waits for composers to save, but a second `terminate` from code ends
/// the app there and then, with the words unsaved.
@MainActor
enum Quit {
    /// A quit is waiting for what it has to keep.
    static var waits = false

    static func now() {
        guard !waits else { return }
        NSApp.terminate(nil)
    }
}
