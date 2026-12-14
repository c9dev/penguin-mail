//! The macOS host's side of the SwiftUI windows, built with the
//! `native-mac` feature. `ffi` serves the core to Swift and never names
//! GTK; what Swift asks of GTK arrives here.

pub(crate) mod handover;
