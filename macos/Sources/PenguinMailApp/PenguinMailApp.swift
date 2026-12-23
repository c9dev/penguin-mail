import Foundation
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// What opening the core came to: the running core, or the words to show
/// when it would not open, as when another copy holds the folder.
enum Start {
    case running(AppCore)
    case failed(String)

    @MainActor static func open() -> Start {
        // `--demo` opens three sample accounts in a throwaway store, as
        // the GTK app does.
        let demo = CommandLine.arguments.contains("--demo")
        do {
            let core = try AppCore.open(demo: demo)
            // The first line of log, for scripts/build-macos-app.sh
            // --demo-check and the CI job that waits for it.
            FileHandle.standardError.write(Data("penguin-mail: core open\n".utf8))
            return .running(core)
        } catch {
            return .failed((error as? FfiError)?.reason ?? error.localizedDescription)
        }
    }
}

/// The program's entry. Claude Code and other MCP apps start this
/// executable with `--mcp-bridge <socket>` or `--mcp` to reach the running
/// app's tools, which wants a relay on standard input and output and no
/// window. It is answered here, before any SwiftUI type exists, as the
/// GTK build answers it before GTK starts. So is `--put-back`.
@main
enum Launcher {
    static func main() {
        let arguments = CommandLine.arguments
        if isMcpRelay(args: arguments) {
            exit(runMcpRelay(args: arguments))
        }
        // The script that watches a new version asks this older one's
        // program to take the app's place again when the new one did not
        // come up.
        if let at = arguments.firstIndex(of: "--put-back"), arguments.indices.contains(at + 1) {
            exit(putBackUpdate(app: arguments[at + 1]) ? 0 : 1)
        }
        PenguinMailApp.main()
    }
}

struct PenguinMailApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var start = Start.open()
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @Environment(\.dismissWindow) private var dismissWindow

    private var core: AppCore? {
        if case .running(let core) = start { core } else { nil }
    }

    private var holdsFirstWindow: Bool { core?.holdsFirstWindow ?? false }

    var body: some Scene {
        Window(tr("Penguin Mail"), id: "main") {
            Group {
                switch start {
                case .running(let core):
                    MainWindow(core: core)
                case .failed(let reason):
                    StartFailure(reason: reason)
                }
            }
            .onAppear { delegate.start = start }
        }
        .defaultSize(width: 1180, height: 760)
        .windowToolbarStyle(.unified)
        // With the icon in the menu bar the delegate opens it, once it knows
        // whether macOS started the app at login.
        .defaultLaunchBehavior(holdsFirstWindow ? .suppressed : .automatic)
        .restorationBehavior(holdsFirstWindow ? .disabled : .automatic)
        // A launch that holds its window has no view to do this, and macOS
        // may leave no room for the menu bar icon, so it is the app's to do.
        .onChange(of: holdsFirstWindow, initial: true) {
            guard holdsFirstWindow else { return }
            core?.opensWindows(openWindow, settings: openSettings, dismiss: dismissWindow)
            delegate.start = start
        }
        .commands {
            MenuBar(core: { if case .running(let core) = start { core } else { nil } }())
            // About is a window of Rust's words, which has the links and,
            // for a POP3 account, the file to back up.
            CommandGroup(replacing: .appInfo) {
                Button(tr("About Penguin Mail")) {
                    if case .running(let core) = start { core.showWindow("about") }
                }
                .disabled({ if case .running = start { false } else { true } }())
                Button(core?.update.menuTitle ?? tr("Check for Updates")) {
                    if let step = core?.update.menuStep { core?.takeUpdate(step) }
                }
                .disabled(core?.update.menuStep == nil)
            }
            // Mail keeps Add Account beside its Settings.
            CommandGroup(after: .appSettings) {
                Button(tr("Add Account…")) {
                    if case .running(let core) = start { core.addAccount() }
                }
                .disabled({ if case .running = start { false } else { true } }())
                Button(tr("New Smart Mailbox…")) {
                    if case .running(let core) = start { Task { await core.main.beginSmartEditor() } }
                }
                .disabled({ if case .running = start { false } else { true } }())
            }
            CommandGroup(after: .sidebar) {
                Button(tr("Customize Mailboxes…")) {
                    if case .running(let core) = start { Task { await core.main.beginCustomize() } }
                }
                .disabled({ if case .running = start { false } else { true } }())
            }
            CommandGroup(after: .newItem) {
                Button(tr("Hide My Email…")) {
                    if case .running(let core) = start { core.hideMyEmail() }
                }
                .disabled({ if case .running = start { false } else { true } }())
            }
        }

        MenuBarExtra(
            isInserted: Binding(
                get: { core?.menuBarIcon.shown ?? false }, set: { core?.menuBarIcon.show($0) })
        ) {
            if let core {
                MenuBarIconMenu(rows: core.menuBarIcon.menu?.rows ?? []) { core.menuBarChosen($0) }
            }
        } label: {
            if let core {
                MenuBarIconLabel(menu: core.menuBarIcon.menu)
            }
        }

        WindowGroup(id: "composer", for: UInt64.self) { $id in
            if case .running(let core) = start, let id {
                ComposerWindow(core: core, id: id)
            }
        }
        .defaultSize(width: 640, height: 560)
        .restorationBehavior(.disabled)

        WindowGroup(id: "conversation", for: ThreadKey.self) { $key in
            if case .running(let core) = start, let key {
                ConversationWindow(core: core, key: key)
            }
        }
        .defaultSize(width: 820, height: 760)
        .restorationBehavior(.disabled)

        WindowGroup(id: "loose", for: UInt64.self) { $id in
            if case .running(let core) = start, let id {
                LooseWindowScene(core: core, id: id)
            }
        }
        .defaultSize(width: 820, height: 760)
        .restorationBehavior(.disabled)

        WindowGroup(id: "calendar-file", for: UInt64.self) { $id in
            if case .running(let core) = start, let id {
                CalendarFileScene(core: core, id: id)
            }
        }
        .defaultSize(width: 520, height: 360)
        .restorationBehavior(.disabled)

        WindowGroup(id: "problem", for: UInt64.self) { $id in
            if case .running(let core) = start, let id {
                FileProblemScene(core: core, id: id)
            }
        }
        .defaultSize(width: 520, height: 300)
        .restorationBehavior(.disabled)

        Window(tr("Assistant"), id: "assistant") {
            if case .running(let core) = start {
                AssistantWindow(core: core)
            }
        }
        .defaultSize(width: 420, height: 640)
        .restorationBehavior(.disabled)

        Window(tr("About Penguin Mail"), id: "about") {
            if case .running(let core) = start {
                AboutView(model: core.about, update: core.update)
            }
        }
        .windowResizability(.contentSize)
        .restorationBehavior(.disabled)

        WindowGroup(id: "source", for: UInt64.self) { $id in
            if case .running(let core) = start, let id {
                SourceWindowScene(core: core, id: id)
            }
        }
        .defaultSize(width: 760, height: 640)
        .restorationBehavior(.disabled)

        Settings {
            if case .running(let core) = start {
                SettingsWindow(model: core.settings)
                    .task { await core.settingsAppeared() }
                    .onDisappear { core.settingsClosed() }
            }
        }
    }
}
