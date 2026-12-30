//! The small pictures the All Attachments page stores and draws.

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib};
use mailrs_client::attachments::SHRINK_WAIT;
use mailrs_client::core::Core;
use mailrs_domain::AccountId;
use mailrs_store::files::THUMB_LIMIT;

/// The longest sides tried for a stored picture, longest first.
const EDGES: [i32; 5] = [320, 240, 200, 160, 128];

/// `data` as a PNG the store takes, or `None` when it is not a picture, or
/// too large a one to decode. Blocking: call it off the GTK thread.
pub fn make(data: &[u8]) -> Option<Vec<u8>> {
    encode(&decoded(data)?)
}

/// `data` decoded no larger than a stored picture can be.
pub fn decoded(data: &[u8]) -> Option<gdk_pixbuf::Pixbuf> {
    if !crate::ui::texture::small_enough(data) {
        return None;
    }
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        EDGES[0],
        EDGES[0],
        true,
        gio::Cancellable::NONE,
    )
    .ok()
}

/// The largest PNG of `pixbuf` that fits under [`THUMB_LIMIT`].
pub fn encode(pixbuf: &gdk_pixbuf::Pixbuf) -> Option<Vec<u8>> {
    EDGES.into_iter().find_map(|edge| {
        let png = png(&scaled(pixbuf, edge)?);
        (png.len() <= THUMB_LIMIT).then(|| png.to_vec())
    })
}

/// `pixbuf` with its longer side brought down to `edge`.
pub fn scaled(pixbuf: &gdk_pixbuf::Pixbuf, edge: i32) -> Option<gdk_pixbuf::Pixbuf> {
    let longest = pixbuf.width().max(pixbuf.height());
    if longest <= edge {
        return Some(pixbuf.clone());
    }
    let side = |length: i32| (length * edge / longest).max(1);
    pixbuf.scale_simple(
        side(pixbuf.width()),
        side(pixbuf.height()),
        gdk_pixbuf::InterpType::Bilinear,
    )
}

/// GDK writes the PNG in this process; gdk-pixbuf would start a sandboxed
/// glycin process to encode it.
pub fn png(pixbuf: &gdk_pixbuf::Pixbuf) -> glib::Bytes {
    #[allow(deprecated)]
    gdk::Texture::for_pixbuf(pixbuf).save_to_png_bytes()
}

/// Makes the small picture of a file whose bytes are already here and
/// keeps it in the store.
pub async fn keep(
    core: &Rc<Core>,
    account_id: AccountId,
    message_id: String,
    attachment_id: String,
    data: Vec<u8>,
) {
    let db = core.db.clone();
    let kept = core
        .call(async move {
            let made = tokio::time::timeout(
                SHRINK_WAIT,
                tokio::task::spawn_blocking(move || make(&data)),
            )
            .await??;
            if let Some(thumb) = made {
                db.write(move |c| {
                    mailrs_store::files::set_thumb(
                        c,
                        account_id,
                        &message_id,
                        &attachment_id,
                        &thumb,
                    )
                })
                .await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await;
    if let Err(err) = kept {
        tracing::warn!(%err, "could not keep a file's small picture");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A photo's worst case: a gradient under sensor noise.
    fn noisy(width: i32, height: i32) -> Vec<u8> {
        let mut seed = 0x2545_f491_u32;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 25) as i32 - 12
        };
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                for base in [x * 255 / width, y * 255 / height, 128] {
                    pixels.push((base + noise()).clamp(0, 255) as u8);
                }
            }
        }
        let texture = gdk::MemoryTexture::new(
            width,
            height,
            gdk::MemoryFormat::R8g8b8,
            &glib::Bytes::from_owned(pixels),
            width as usize * 3,
        );
        texture.save_to_png_bytes().to_vec()
    }

    #[test]
    fn a_noisy_photo_is_kept_as_a_png_at_240_pixels_or_more() {
        let thumb = make(&noisy(1600, 1200)).expect("a picture to keep");
        assert!(crate::ui::texture::decoded_in_process(&thumb));
        assert!(thumb.starts_with(b"\x89PNG"), "not a PNG");
        assert!(thumb.len() <= THUMB_LIMIT, "{}", thumb.len());
        let (width, _) = crate::ui::texture::declared_size(&thumb).expect("a header");
        assert!(width >= 240, "{width}");
    }
}
