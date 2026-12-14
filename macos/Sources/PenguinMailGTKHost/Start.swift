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
    handed.registerNativeWindows(windows: HostWindows())
    MainActor.assumeIsolated {
        core = handed
    }
}

/// The windows the app opens through `ffi`. They open nothing yet: the
/// window shells arrive with the main window and the composer.
final class HostWindows: NativeWindows {
    func openMain() {}

    func openComposer(draft: DraftData) {}

    func bringForward() -> Bool {
        false
    }
}
