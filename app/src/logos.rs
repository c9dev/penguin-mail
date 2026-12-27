//! Sender logos, from the BIMI record a sender's domain publishes.
//!
//! A logo is looked up once per registrable domain, for a message whose
//! sender passed DMARC on the account's own server, and never per message:
//! the request names the domain and nothing about any mail, so it tells the
//! sender nothing about who read what. The record comes from DNS, the SVG
//! from the address the record names through the assistant's guarded client
//! (no local addresses, no proxy), under a size cap and a time limit. The
//! SVG is screened, drawn once through the sandboxed loader into a small
//! opaque PNG, and only that PNG is kept, on disk, one file per domain with
//! an expiry. A domain with no usable logo leaves an empty marker file, so
//! it is not asked again for a day.
//!
//! The rows and the conversation show the PNG like a contact photo, which
//! comes first: [`Logos`] is a second [`ContactPhotos`] keyed by domain.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_discover::RealNet;

use crate::photos::ContactPhotos;
use crate::ui::texture;
use mailrs_client::assistant::sources::web::{Guard, page_client};
use mailrs_client::core::Core;
use mailrs_client::logos::{Cache, EDGE, Entry, Fetched, fetch};
pub use mailrs_client::logos::{checked_senders, column, passed, wanted};

/// `svg` drawn by the sandboxed loader and kept as a small PNG on white,
/// since a logo is drawn for a light page and the avatar behind it has a
/// colour of its own.
async fn raster(svg: Vec<u8>) -> Option<Vec<u8>> {
    texture::off_thread(texture::WAIT, move || {
        // Drawn at the size it is kept at: an SVG can ask for any size.
        let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
            &gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(svg)),
            EDGE as i32,
            EDGE as i32,
            true,
            gio::Cancellable::NONE,
        )
        .ok()?;
        #[allow(deprecated)]
        on_white(&gdk::Texture::for_pixbuf(&pixbuf))
    })
    .await
    .flatten()
}

fn on_white(picture: &gdk::Texture) -> Option<Vec<u8>> {
    let (width, height) = (picture.width(), picture.height());
    if width < 1 || height < 1 {
        return None;
    }
    let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
    let mut downloader = gdk::TextureDownloader::new(picture);
    downloader.set_format(format);
    let (pixels, stride) = downloader.download_bytes();
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for row in 0..height as usize {
        for pixel in pixels[row * stride..][..width as usize * 4]
            .as_chunks::<4>()
            .0
        {
            // Premultiplied: white behind is what the pixel lacks of its alpha.
            let behind = 255 - pixel[3];
            out.extend([
                pixel[0].saturating_add(behind),
                pixel[1].saturating_add(behind),
                pixel[2].saturating_add(behind),
                255,
            ]);
        }
    }
    let opaque = gdk::MemoryTexture::new(
        width,
        height,
        format,
        &glib::Bytes::from_owned(out),
        width as usize * 4,
    );
    Some(opaque.save_to_png_bytes().to_vec())
}

/// Every sender logo the app draws, by registrable domain.
pub struct Logos {
    photos: ContactPhotos,
    cache: Cache,
    core: Rc<Core>,
    enabled: Cell<bool>,
    /// Domains asked about this run, whatever the answer, so each is
    /// looked up at most once.
    settled: RefCell<HashSet<String>>,
}

impl Logos {
    pub fn new(dir: PathBuf, core: Rc<Core>, enabled: bool) -> Logos {
        Logos {
            photos: ContactPhotos::new(),
            cache: Cache::new(dir),
            core,
            enabled: Cell::new(enabled),
            settled: RefCell::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.get()
    }

    /// Whether any logo has been found, which is what brings the avatar
    /// column to a list with no contact photos.
    pub fn any(&self) -> bool {
        self.photos.any()
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }

    /// The logo of `address` for a row, once read from disk. A domain not
    /// asked about yet is looked up first, when that is allowed.
    pub fn texture(self: &Rc<Self>, address: &str, dmarc_passed: bool) -> Option<gdk::Texture> {
        let domain = self.known(address, dmarc_passed)?;
        self.photos.texture(&domain)
    }

    /// The logo of `address` as a `data:` URI for the conversation page.
    pub fn uri(self: &Rc<Self>, address: &str, dmarc_passed: bool) -> Option<Rc<str>> {
        let domain = self.known(address, dmarc_passed)?;
        self.photos.uri(&domain)
    }

    /// Calls `listener` with the domains whose row logos arrived.
    pub fn on_texture(&self, listener: impl Fn(&[String]) -> bool + 'static) {
        self.photos.on_texture(listener);
    }

    /// Calls `listener` with the domains whose page logos arrived.
    pub fn on_uri(&self, listener: impl Fn(&[String]) -> bool + 'static) {
        self.photos.on_uri(listener);
    }

    /// The domain of `address` once the cache has been read for it, which
    /// starts the lookup when the cache has nothing and the network is up.
    fn known(self: &Rc<Self>, address: &str, dmarc_passed: bool) -> Option<String> {
        let domain = wanted(self.enabled.get(), dmarc_passed, address)?;
        if self.settled.borrow().contains(&domain) {
            return Some(domain);
        }
        match self.cache.entry(&domain, SystemTime::now()) {
            Entry::Logo(path) => self.photos.add_file(&domain, path),
            Entry::None => {}
            // Offline, or in the demo, nothing is asked and nothing is
            // remembered, so the next bind tries again. The Mac app keeps
            // an SVG this app does not draw, so it is looked up again and
            // kept as a PNG.
            Entry::Unknown | Entry::Svg(_) if self.core.demo || !self.core.network() => {
                return Some(domain);
            }
            Entry::Unknown | Entry::Svg(_) => self.look_up(domain.clone()),
        }
        self.settled.borrow_mut().insert(domain.clone());
        Some(domain)
    }

    fn look_up(self: &Rc<Self>, domain: String) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let asked = domain.clone();
            let fetched = this
                .core
                .call(async move {
                    let net = RealNet::new()?;
                    let client = page_client(Guard::system(false)).map_err(anyhow::Error::msg)?;
                    Ok::<_, anyhow::Error>(fetch(&net, &client, &asked).await)
                })
                .await;
            // A lookup that failed leaves the logo on disk as it is, so
            // being offline for a moment does not take it away.
            let png = match fetched {
                Ok(Fetched::Logo(svg)) => raster(svg).await,
                Ok(Fetched::NoLogo) => None,
                Ok(Fetched::Failed) | Err(_) => return,
            };
            let (cache, kept) = (this.cache.clone(), domain.clone());
            let stored = gio::spawn_blocking(move || cache.put(&kept, png.as_deref())).await;
            match stored {
                Ok(Ok(Some(path))) => {
                    this.photos.add_file(&domain, path);
                    // Asking starts the read, and the readers' listeners
                    // hear when it arrives.
                    let _ = this.photos.texture(&domain);
                    let _ = this.photos.uri(&domain);
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => tracing::warn!(error = %err, "could not keep a sender logo"),
                Err(_) => tracing::warn!("keeping a sender logo failed"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks up, downloads, screens and draws the logos of the domains in
    /// `LOGO_DOMAINS`, writing each SVG and PNG into `LOGO_OUT`. Needs the
    /// network and a display: `cargo test -p mailrs --bin penguin-mail
    /// live_logos -- --ignored`, headless under xvfb-run.
    #[test]
    #[ignore = "reads real DNS and web servers"]
    fn live_logos() {
        let domains = std::env::var("LOGO_DOMAINS").expect("LOGO_DOMAINS");
        let out = PathBuf::from(std::env::var("LOGO_OUT").expect("LOGO_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        gtk::init().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for domain in domains.split(',') {
            let svg = runtime.block_on(async {
                let net = RealNet::new().unwrap();
                let client = page_client(Guard::system(false)).unwrap();
                fetch(&net, &client, domain).await
            });
            let Fetched::Logo(svg) = svg else {
                panic!("no logo for {domain}: {svg:?}");
            };
            std::fs::write(out.join(format!("{domain}.svg")), &svg).unwrap();
            let png = glib::MainContext::default()
                .block_on(raster(svg.clone()))
                .unwrap_or_else(|| panic!("{domain}'s logo did not draw"));
            let size = texture::declared_size(&png).unwrap();
            println!(
                "[live] {domain}: svg {} bytes, png {} bytes, {size:?}",
                svg.len(),
                png.len()
            );
            assert!(size.0 > 0 && size.1 > 0);
            std::fs::write(out.join(format!("{domain}.png")), png).unwrap();
        }
    }
}
