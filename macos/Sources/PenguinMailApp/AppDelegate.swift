import AppKit
import PenguinMailFFI
import PenguinMailModel

/// What SwiftUI's lifecycle leaves to AppKit: files and links opened with
/// the app, and, from Task A2 on, quitting.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    /// Set by the main scene once the core is open or has failed.
    var start: Start?

    /// Like Mail, the app stays open with no windows.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls {
            if url.scheme == "mailto" {
                openMailto(url.absoluteString)
            } else {
                // `.eml` and `.ics` files get their windows in Phase J.
                openFile(url)
            }
        }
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

    private func openFile(_ url: URL) {}
}
