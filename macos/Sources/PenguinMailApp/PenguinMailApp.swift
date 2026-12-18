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

@main
struct PenguinMailApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var start = Start.open()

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
        .commands {
            MenuBar(core: { if case .running(let core) = start { core } else { nil } }())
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
            // Undo goes to a text field that has something to take back, as
            // in any Mac app, and otherwise takes back the last mail action,
            // as its toast's Undo does.
            CommandGroup(replacing: .undoRedo) {
                Button(tr("Undo")) {
                    if let manager = NSApp.keyWindow?.firstResponder?.undoManager, manager.canUndo {
                        manager.undo()
                    } else if case .running(let core) = start {
                        Task { await core.main.undo() }
                    }
                }
                .keyboardShortcut("z", modifiers: .command)
                Button(tr("Redo")) {
                    if let manager = NSApp.keyWindow?.firstResponder?.undoManager, manager.canRedo {
                        manager.redo()
                    }
                }
                .keyboardShortcut("z", modifiers: [.command, .shift])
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
