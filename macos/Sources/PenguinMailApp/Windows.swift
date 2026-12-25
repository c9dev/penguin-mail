import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI
import SwiftUI

/// Gives the core the one way to open windows, which only a view can
/// reach. Every scene's root passes it on as it appears.
struct WindowOpener: ViewModifier {
    let core: AppCore
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @Environment(\.dismissWindow) private var dismissWindow

    func body(content: Content) -> some View {
        content.onAppear {
            core.opensWindows(openWindow, settings: openSettings, dismiss: dismissWindow)
        }
    }
}

extension AppCore {
    /// Takes the system's ways to open and close windows.
    func opensWindows(
        _ openWindow: OpenWindowAction, settings openSettings: OpenSettingsAction,
        dismiss dismissWindow: DismissWindowAction
    ) {
        showComposer = { openWindow(id: "composer", value: $0) }
        showConversation = { openWindow(id: "conversation", value: $0) }
        showSourceWindow = { openWindow(id: "source", value: $0) }
        showLooseWindow = { openWindow(id: "loose", value: $0) }
        showProblemWindow = { openWindow(id: "problem", value: $0) }
        showCalendarFileWindow = { openWindow(id: "calendar-file", value: $0) }
        showWindow = { openWindow(id: $0) }
        showSettings = { openSettings() }
        // The assistant's detached window: the one model shows in it
        // while it is open, and in the inspector otherwise.
        main.assistant.openDetached = { openWindow(id: "assistant") }
        main.assistant.closeDetached = { dismissWindow(id: "assistant") }
        windowsReady()
    }
}

/// A window's root while its model is not there yet. A window whose first
/// frame is empty never runs `.onAppear` or `.task` on macOS 27, so the
/// model that would fill it never came and the window stayed blank. Every
/// window that makes its model as it appears holds this, which always
/// draws something.
private struct Held<Model, Content: View>: View {
    let model: Model?
    @ViewBuilder let content: (Model) -> Content

    var body: some View {
        ZStack {
            if let model { content(model) } else { Color.clear }
        }
    }
}

/// The main window: Mail's three columns, or the welcome with no account.
struct MainWindow: View {
    let core: AppCore
    @State private var window: NSWindow?

    var body: some View {
        Group {
            if core.main.needsWelcome {
                Welcome(mail: core.mail) { core.addAccount($0) }
            } else {
                MainView(model: core.main)
            }
        }
        .frame(minWidth: 720, minHeight: 480)
        .modifier(WindowOpener(core: core))
        .background(
            CloseGuard(
                allowed: { !core.main.contacts.holdsTyping },
                ask: { Task { if await core.mayLeaveContact() { window?.close() } } },
                found: { window = $0 }))
        // Every way into Add Account, the welcome's tiles among them,
        // opens this one sheet.
        .sheet(
            isPresented: Binding(
                get: { core.setup != nil }, set: { if !$0 { core.sheetClosed() } })
        ) {
            if let setup = core.setup {
                AddAccountSheet(setup: setup, chooseKeyFile: { await FilePanels.keyFile() })
            }
        }
        // Switch to JMAP, from an account's menu in the sidebar.
        .sheet(
            isPresented: Binding(
                get: { core.switching != nil }, set: { if !$0 { core.switchingClosed() } })
        ) {
            if let sheet = core.switching {
                SwitchToJmapSheet(sheet: sheet) { core.switchingClosed() }
            }
        }
        // Add Shared Mailbox, from a Microsoft 365 account's menu.
        .sheet(
            isPresented: Binding(
                get: { core.sharing != nil }, set: { if !$0 { core.sharingClosed() } })
        ) {
            if let sheet = core.sharing {
                SharedMailboxSheet(sheet: sheet) { core.sharingClosed() }
            }
        }
        // Automatic Reply, from an account's menu.
        .sheet(
            isPresented: Binding(
                get: { core.autoReplying != nil }, set: { if !$0 { core.autoReplyClosed() } })
        ) {
            if let sheet = core.autoReplying {
                AutoReplySheet(model: sheet) { core.autoReplyClosed() }
            }
        }
        // Hide My Email, from the menu bar or an account's menu.
        .sheet(
            isPresented: Binding(
                get: { core.hiding != nil }, set: { if !$0 { core.hidingClosed() } })
        ) {
            if let sheet = core.hiding {
                HideMyEmailSheet(sheet: sheet) { core.hidingClosed() }
            }
        }
        // An account's certificate review shows over the window.
        .sheet(
            item: Binding(
                get: { core.main.certificate },
                set: { if $0 == nil { core.main.certificate?.cancel() } })
        ) { CertificateSheet(question: $0) }
        .task { await core.main.start() }
        // Sync looks at more than the inbox while a window is open.
        .onAppear { core.mail.mainWindowShown(shown: true) }
        .onDisappear {
            core.mail.mainWindowShown(shown: false)
            core.main.stop()
        }
    }
}

/// Shown in place of the mail when the core would not open.
struct StartFailure: View {
    let reason: String
    /// Go Back to the version an update just replaced, while it waits
    /// beside this one: a new version that cannot open the store stays
    /// here, and nothing else puts the old one back.
    @State private var goBack = goBackButton()

    var body: some View {
        ContentUnavailableView {
            Label(tr("Penguin Mail"), systemImage: "exclamationmark.triangle")
        } description: {
            Text(reason)
        } actions: {
            if let goBack {
                Button(goBack) {
                    // The earlier version opens once this one has quit.
                    if goBackToPrevious(arguments: Array(CommandLine.arguments.dropFirst())) {
                        NSApp.terminate(nil)
                    } else {
                        self.goBack = nil
                    }
                }
                .buttonStyle(.borderedProminent)
            }
            Button(tr("Quit")) { NSApp.terminate(nil) }
            Link(
                tr("Report a Problem"),
                destination: URL(string: "https://github.com/c9dev/penguin-mail/issues/new/choose")!)
        }
        .frame(minWidth: 420, minHeight: 240)
    }
}

/// One composer window.
struct ComposerWindow: View {
    let core: AppCore
    let id: UInt64
    @State private var model: ComposeModel?
    @State private var window: NSWindow?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: model) { model in
            ComposeView(model: model)
                .background(
                    CloseGuard(
                        allowed: { model.isFinished }, ask: { Task { await model.closeRequested() } },
                        found: { window = $0 }))
        }
        .frame(minWidth: ComposeView.least.width, minHeight: ComposeView.least.height)
        .modifier(WindowOpener(core: core))
        .onAppear {
            guard model == nil else { return }
            // A window restored without its draft has nothing to show.
            guard let pending = core.take(composer: id) else {
                dismiss()
                return
            }
            let made = ComposeModel(mail: core.mail, draft: pending.draft, unsaved: pending.unsaved)
            made.show(problem: pending.problem)
            made.closeWindow = { dismiss() }
            made.told = { core.main.say($0) }
            made.reopen = { core.openComposer($0, unsaved: true) }
            made.chooseFiles = { await FilePanels.attach() }
            made.choosePictures = { await FilePanels.pictures() }
            made.quickLook = { url, closed in QuickLook.shared.show(url, closed: closed) }
            core.composers.add(made, reveal: {
                NSApp.activate()
                window?.makeKeyAndOrderFront(nil)
            })
            model = made
            core.sceneReady("composer")
        }
        .onDisappear {
            guard let model else { return }
            model.stop()
            core.composers.remove(model)
        }
    }
}

/// A conversation in a window of its own.
struct ConversationWindow: View {
    let core: AppCore
    let key: ThreadKey
    @State private var model: MessageModel?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: model) { MessageView(model: $0) }
        .frame(minWidth: 480, minHeight: 360)
        .modifier(WindowOpener(core: core))
        .onAppear {
            guard model == nil else { return }
            let made = core.conversation(key)
            made.closeWindow = { dismiss() }
            made.chooseFile = { await FilePanels.save(named: $0) }
            made.start()
            model = made
            core.sceneReady("conversation")
        }
        .onDisappear {
            if let model {
                model.stop()
                core.conversations.closed(model)
            }
        }
    }
}

/// The assistant in a window of its own. Closing it hides the assistant,
/// which Dock instead moves back into the main window.
struct AssistantWindow: View {
    let core: AppCore

    var body: some View {
        AssistantPane(model: core.main.assistant)
            .frame(minWidth: 360, minHeight: 420)
            .modifier(WindowOpener(core: core))
            .onDisappear { core.main.assistant.detachedWindowClosed() }
    }
}

/// A message's source in a window of its own.
struct SourceWindowScene: View {
    let core: AppCore
    let id: UInt64
    @State private var model: SourceModel?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: model) { SourceWindow(model: $0) }
        .onAppear {
            guard model == nil else { return }
            // A window restored without its text has nothing to show.
            guard let found = core.take(source: id) else {
                dismiss()
                return
            }
            model = found
        }
    }
}

/// A message read from a file, or attached to another, in a window of
/// its own.
struct LooseWindowScene: View {
    let core: AppCore
    let id: UInt64
    @State private var model: LooseModel?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: model) { LooseView(model: $0) }
        .frame(minWidth: 480, minHeight: 360)
        .modifier(WindowOpener(core: core))
        .onAppear {
            guard model == nil else { return }
            // A window restored without its message has nothing to show.
            guard let found = core.take(loose: id) else {
                dismiss()
                return
            }
            found.start()
            model = found
        }
        .onDisappear { model?.stop() }
    }
}

/// The window a file that would not open gets.
struct FileProblemScene: View {
    let core: AppCore
    let id: UInt64
    @State private var problem: AppCore.FileProblem?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: problem) { FileProblemView(name: $0.name, reason: $0.reason) }
        .onAppear {
            guard problem == nil else { return }
            guard let found = core.take(problem: id) else {
                dismiss()
                return
            }
            problem = found
            core.sceneReady("problem")
        }
    }
}

/// A calendar file in a window of its own.
struct CalendarFileScene: View {
    let core: AppCore
    let id: UInt64
    @State private var model: CalendarFileModel?
    @State private var key: String?
    @State private var window: NSWindow?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Held(model: model) { CalendarFileView(model: $0) }
        .background(CloseGuard(allowed: { true }, ask: {}, found: { window = $0 }))
        .modifier(WindowOpener(core: core))
        .onAppear {
            guard model == nil else { return }
            // A window restored without its file has nothing to show.
            guard let found = core.take(calendarFile: id) else {
                dismiss()
                return
            }
            found.model.closeWindow = { dismiss() }
            core.calendarFile(found.key, model: found.model) {
                NSApp.activate()
                window?.makeKeyAndOrderFront(nil)
            }
            found.model.start()
            model = found.model
            key = found.key
        }
        .onDisappear {
            guard let model, let key else { return }
            model.stop()
            core.calendarFileClosed(key, model: model)
        }
    }
}
