//! The pictures a conversation shows out of its attachments, as the
//! window keeps them: the inline images through `client`'s
//! [`Inline`], which the Mac app shares, and the small pictures on the
//! attachment rows, which this shrinks with GDK.
//!
//! A row's picture is kept as a small PNG `data:` URI. It is shrunk on a
//! worker thread, since a 24 megapixel JPEG takes the GTK thread 130 to
//! 175 ms to decode.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::attachments::{THUMBNAIL_EDGE, data_uri, thumbnail_cache};
use mailrs_client::core::{Core, Sync};
use mailrs_client::open_thread::pictures::{Inline, Recent};
use mailrs_client::open_thread::run::InlinePictures as Found;
use mailrs_domain::{AccountId, MessageBody};

/// What the window keeps of the pictures it fetched.
pub(super) struct Pictures {
    core: Rc<Core>,
    inline: Inline,
    thumbnails: RefCell<Recent>,
}

impl Pictures {
    pub(super) fn new(core: Rc<Core>) -> Pictures {
        Pictures {
            inline: Inline::new(Rc::clone(&core)),
            core,
            thumbnails: thumbnail_cache(),
        }
    }

    /// The `cid:` images the bodies name, by message and then by content
    /// id. Every body asked about is in the answer, with nothing for one
    /// whose pictures would not come, so the page stops waiting for them.
    pub(super) async fn inline(
        &self,
        account_id: AccountId,
        sync: &Arc<Sync>,
        bodies: &[(String, Arc<MessageBody>)],
    ) -> Found {
        self.inline.fetch(account_id, sync, bodies).await
    }

    /// Small pictures for the attachment rows of `bodies`, by Gmail's
    /// attachment id. They come from the background share of the quota,
    /// since the message is already on screen without them.
    pub(super) async fn thumbnails(
        &self,
        account_id: AccountId,
        sync: &Arc<Sync>,
        bodies: &[(String, Arc<MessageBody>)],
    ) -> HashMap<String, String> {
        mailrs_client::attachments::thumbnails(
            &self.core,
            &self.thumbnails,
            account_id,
            sync,
            bodies,
            Arc::new(|bytes| shrink(&bytes)),
        )
        .await
    }
}

/// A picture small enough to sit in the page, as a PNG `data:` URI, or
/// `None` when the bytes are too large a picture to decode, or not one this
/// machine can read. Runs on
/// a worker thread: GdkPixbuf needs no GTK thread, and a large photo
/// takes long enough to decode to hold up everything drawn on that one.
fn shrink(data: &[u8]) -> Option<String> {
    use gtk::prelude::TextureExt;
    use gtk::{gio, glib};
    if !crate::ui::texture::small_enough(data) {
        return None;
    }
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        THUMBNAIL_EDGE as i32,
        THUMBNAIL_EDGE as i32,
        true,
        gio::Cancellable::NONE,
    )
    .ok()?;
    // GDK writes the PNG in this process; gdk-pixbuf would start a
    // second sandboxed glycin process just to encode 64 pixels.
    #[allow(deprecated)]
    let png = gtk::gdk::Texture::for_pixbuf(&pixbuf).save_to_png_bytes();
    Some(data_uri("image/png", &png))
}
