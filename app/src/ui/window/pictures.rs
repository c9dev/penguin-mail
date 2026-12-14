//! The pictures a conversation shows out of its attachments, as the
//! window keeps them: the inline images through `client`'s
//! [`Inline`], which `ffi` shares, and the small pictures on the
//! attachment rows, which this shrinks with GDK.
//!
//! A row's picture is kept as a small PNG `data:` URI. It is shrunk on a
//! worker thread, since a 24 megapixel JPEG takes the GTK thread 130 to
//! 175 ms to decode.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_domain::{AccountId, MessageBody};

use mailrs_client::core::{Core, Sync};
use mailrs_client::open_thread::pictures::{Inline, Picture, Recent, gather, thumbnails_wanted};
use mailrs_client::open_thread::run::InlinePictures as Found;

/// How wide the picture on a row is drawn, in pixels of the stored copy.
/// Twice the 32 the page shows, so it stays sharp on a HiDPI screen.
const THUMBNAIL_EDGE: i32 = 64;

/// Bytes of row pictures kept, which is several hundred of them.
const THUMBNAIL_BYTES: usize = 4 * 1024 * 1024;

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
            thumbnails: RefCell::new(Recent::new(THUMBNAIL_BYTES)),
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
        let fetch = |picture: Picture| -> LocalBoxFuture<'static, Option<String>> {
            let (core, sync) = (Rc::clone(&self.core), Arc::clone(sync));
            Box::pin(async move {
                let made = core
                    .call(async move {
                        let bytes = mailrs_sync::background(async move {
                            sync.attachment(&picture.message_id, &picture.attachment_id)
                                .await
                        })
                        .await?;
                        // gdk-pixbuf decodes through glycin's sandboxed
                        // loader, which can leave a caller waiting for
                        // good. The row keeps its paperclip then.
                        let shrunk = tokio::time::timeout(
                            crate::ui::texture::WAIT,
                            tokio::task::spawn_blocking(move || shrink(&bytes)),
                        )
                        .await??;
                        Ok::<_, anyhow::Error>(shrunk)
                    })
                    .await;
                made.ok().flatten()
            })
        };
        gather(
            &self.thumbnails,
            account_id,
            thumbnails_wanted(bodies),
            fetch,
        )
        .await
        .into_iter()
        .map(|(picture, uri)| (picture.attachment_id, uri))
        .collect()
    }
}

/// `bytes` as a `data:` URI of type `mime`.
fn data_uri(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{encoded}")
}

/// A picture small enough to sit in the page, as a PNG `data:` URI, or
/// `None` when the bytes are not a picture this machine can read. Runs on
/// a worker thread: GdkPixbuf needs no GTK thread, and a large photo
/// takes long enough to decode to hold up everything drawn on that one.
fn shrink(data: &[u8]) -> Option<String> {
    use gtk::prelude::TextureExt;
    use gtk::{gio, glib};
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        THUMBNAIL_EDGE,
        THUMBNAIL_EDGE,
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
