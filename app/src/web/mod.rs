//! The one way to a web engine, for the conversation and for the
//! composer's Preview and forwarded message.
//!
//! [`WebView`] is a handle on one page drawn from HTML the app wrote
//! itself. Two adapters stand behind it, chosen when the app is built:
//! WebKitGTK on Linux, where the page is a GTK widget, and WKWebView on
//! macOS, where WebKitGTK does not exist and the page is a native view laid
//! over an empty GTK widget that holds its place.
//!
//! Each adapter offers the same names: [`WebView`] with its two kinds,
//! `reading` for the conversation and `sealed` for a page that runs no
//! script; [`WeakWebView`]; [`Request`], a picture the page asks for at an
//! address of the app's own scheme; [`Filter`] and [`compile_filter`], the
//! rules that block remote content; [`Finder`], which finds text;
//! [`holds_focus`]; and [`prepare`], which `main` calls before anything
//! else. A caller never names the engine beneath.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "linux")]
mod webkitgtk;
#[cfg(target_os = "linux")]
pub use webkitgtk::*;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(any(target_os = "macos", target_os = "windows", test))]
pub(crate) mod frame;

#[cfg(windows)]
pub(crate) mod owned_text;

#[cfg(any(target_os = "windows", test))]
mod windows_rules;
