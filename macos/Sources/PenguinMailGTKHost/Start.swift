import PenguinMailFFI
import PenguinMailModel
import PenguinMailUI

/// The core the app handed over at start, kept for the life of the process.
@MainActor private var core: PenguinMail?
/// What the core says of sent messages, and the panel that shows it.
@MainActor private var sending: (model: SendingModel, panel: SendingPanel)?

/// The app's way in. The Rust app calls this once, on GTK's main thread,
/// after `PenguinMail::hosted`, and hands over one strong reference to that
/// object as UniFFI's handle, which Swift then owns.
@_cdecl("penguin_mail_native_start")
public func start(_ mail: UnsafeRawPointer) {
    let handed = PenguinMail(unsafeFromHandle: UInt64(UInt(bitPattern: mail)))
    handed.registerNativeWindows(windows: HostWindows(mail: handed))
    handed.registerListener(listener: WindowListener())
    MainActor.assumeIsolated {
        core = handed
        let model = SendingModel(mail: handed)
        // A message Undo or a failure gave back is written again, unsaved.
        model.reopen = { draft in ComposerShell.show(mail: handed, draft: draft, unsaved: true) }
        sending = (model, SendingPanel(model: model))
    }
}

/// The windows the app opens through `ffi`.
final class HostWindows: NativeWindows {
    private let mail: PenguinMail

    init(mail: PenguinMail) {
        self.mail = mail
    }

    func openMain() {
        MainActor.assumeIsolated {
            MainWindowShell.show(mail: mail) { [weak self] draft in self?.openComposer(draft: draft) }
        }
    }

    func openThread(key: ThreadKey) {
        MainActor.assumeIsolated {
            MainWindowShell.show(mail: mail) { [weak self] draft in self?.openComposer(draft: draft) }
            MainWindowShell.reveal(key)
        }
    }

    func openComposer(draft: DraftData) {
        MainActor.assumeIsolated { ComposerShell.show(mail: mail, draft: draft) }
    }

    func bringForward() -> Bool {
        MainActor.assumeIsolated { MainWindowShell.bringForward() }
    }

    /// UniFFI runs this in a task of its own and hands the answer back to
    /// the app, which waits for it on GTK's loop.
    func saveAll() async -> Bool {
        await ComposerShell.saveAll()
    }
}

/// Tells the open main window what the engine says. The core calls it on
/// GTK's main thread; the model hears it on the main actor.
final class WindowListener: EngineListener {
    func changed(event: EngineEvent) {
        Task { @MainActor in MainWindowShell.engineChanged(event) }
    }
}
