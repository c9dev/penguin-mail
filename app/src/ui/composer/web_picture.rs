//! A copy of a picture that the body being written names only by its
//! address, fetched off the GTK thread.
//!
//! `mailrs_client::compose::web_picture` decides what may be fetched and
//! reads it. This runs that on a thread of its own and for
//! [`texture::WAIT`] at most, so a signature's logo draws without holding
//! the GTK thread.

use gtk::glib;
use mailrs_client::compose::web_picture::{drawable, fetch};

use crate::ui::texture;

/// Whether `src` names a picture that may be fetched and drawn.
pub fn is_drawable(src: &str) -> bool {
    drawable(src)
}

/// A copy of the picture at `url`, or `None` when there is no copy to have.
pub async fn pull(url: &str) -> Option<glib::Bytes> {
    let url = url.to_string();
    // A thread of its own, and a runtime on it, rather than the app's: the
    // GTK thread answers nothing while it waits, and the app's runtime is
    // busy fetching mail. `off_thread` gives up on `WAIT` and leaves this
    // thread to finish on its own, which is why the client bounds the ask.
    texture::off_thread(texture::WAIT, move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?
            .block_on(fetch(&url))
    })
    .await
    .flatten()
    .map(glib::Bytes::from_owned)
}
