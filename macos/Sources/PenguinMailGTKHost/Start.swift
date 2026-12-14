import PenguinMailFFI
import PenguinMailUI

/// The core the app handed over at start, kept for the life of the process.
@MainActor private var core: PenguinMail?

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
    }
}

/// The windows the app opens through `ffi`. The composer's window arrives
/// with the composer.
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

    func openComposer(draft: DraftData) {}

    func bringForward() -> Bool {
        MainActor.assumeIsolated { MainWindowShell.bringForward() }
    }
}

/// Tells the open main window what the engine says. The core calls it on
/// GTK's main thread; the model hears it on the main actor.
final class WindowListener: EngineListener {
    func changed(event: EngineEvent) {
        Task { @MainActor in MainWindowShell.engineChanged(event) }
    }
}
