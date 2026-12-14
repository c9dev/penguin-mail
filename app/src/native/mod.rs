//! The macOS host's side of the SwiftUI windows, built with the
//! `native-mac` feature. `ffi` serves the core to Swift and never names
//! GTK; what Swift asks of GTK arrives here.

pub(crate) mod handover;

use std::ffi::c_void;

unsafe extern "C" {
    /// Swift's start, in macos/Sources/PenguinMailGTKHost/Start.swift. It
    /// takes one strong reference to a `PenguinMail` as UniFFI's handle.
    fn penguin_mail_native_start(mail: *const c_void);
}

/// Keeps the Swift library in the binary until the app calls its start:
/// the linker takes from a static library only what something refers to.
#[used]
static NATIVE_START: unsafe extern "C" fn(*const c_void) = penguin_mail_native_start;
