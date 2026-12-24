//! A mail file opened from Files or the command line: the window that says
//! why a file will not open. Reading the file is `mailrs_client::mail_file`;
//! the message itself opens in a reading window.

use std::path::Path;

use adw::prelude::*;
use mailrs_domain::translate::gettext;

/// A small window saying the file could not be opened, with `why` under
/// the title, named after the file.
pub fn show_unreadable(path: &Path, why: &str) -> adw::Window {
    crate::ensure_gtk();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = if name.is_empty() {
        gettext("Message")
    } else {
        name
    };
    let (window, toasts) = crate::ui::file_window::shell(&title);
    toasts.set_child(Some(&crate::ui::file_window::status(
        "io.github.c9dev.PenguinMail-symbolic",
        &gettext("Could Not Open This File"),
        why,
    )));
    window.present();
    window
}
