//! Scratch copies of attachments, which Quick Look and the desktop's own
//! programs open.
//!
//! A copy can hold what an encrypted message kept from Gmail, so only the
//! person may read it: the folder is 0700 and every file in it 0600. A
//! copy goes when its Quick Look window closes. One handed to another
//! program has no window to wait on, so the copies left from an earlier
//! run go when the next one starts, and a copy of a decrypted file goes
//! when the main window closes, whatever still has it open.

use std::path::PathBuf;

pub(crate) use mailrs_client::attachments::scratch::{
    Scratch as Previews, mark_from_internet, sweep, write,
};

/// The folder under the cache the copies go in.
pub(crate) fn folder() -> PathBuf {
    // GLib's cache folder on Windows is INetCache, which the system cleans
    // and scans on its own terms.
    #[cfg(windows)]
    if let Some(local) = mailrs_client::exe::local_data() {
        return local.join("previews");
    }
    gtk::glib::user_cache_dir()
        .join("penguin-mail")
        .join("previews")
}
