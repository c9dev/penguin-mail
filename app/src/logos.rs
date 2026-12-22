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
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_discover::{Net, RealNet};
use mailrs_domain::security::Security;
use url::Url;

use crate::photos::{ContactPhotos, shrunk_to};
use crate::ui::texture;
use mailrs_client::assistant::sources::web::{Guard, page_client};
use mailrs_client::core::Core;

/// How long a found logo is kept before it is looked up again.
const FOUND_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

/// How long a domain with no logo is left alone.
const NONE_FOR: Duration = Duration::from_secs(24 * 3600);

/// The most an SVG may weigh. BIMI itself asks for 32 KB at most.
const MOST_BYTES: usize = 32 * 1024;

/// The longest side the kept picture has: the 40 pixel face in a message
/// header at three times the scale, with room to spare.
const EDGE: usize = 128;

/// Whether the message's own checks make a logo meaningful: DMARC passed
/// on the account's server, which is what a BIMI logo stands on.
pub fn passed(security: Option<Security>) -> bool {
    security.is_some_and(|s| s.dmarc == Some(true))
}

/// The senders, in lower case, whose every message passed DMARC: one that
/// failed or went unchecked keeps the whole address from a logo, since a
/// sender's face is drawn once for all their messages in a thread.
pub fn checked_senders(messages: Vec<(String, Option<Security>)>) -> HashSet<String> {
    let mut checked = HashSet::new();
    let mut spoiled = HashSet::new();
    for (address, security) in messages {
        let address = address.trim().to_lowercase();
        if passed(security) {
            checked.insert(address);
        } else {
            spoiled.insert(address);
        }
    }
    checked.retain(|address| !spoiled.contains(address));
    checked
}

/// The From domain `address` names, which is the one looked up and the
/// one the cache is keyed by. `None` for an address with no registrable
/// domain, and for anything but a host name, since the name is a file below.
pub fn sender_domain(address: &str) -> Option<String> {
    let host = address.rsplit_once('@').map_or(address, |(_, host)| host);
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    mailrs_domain::booking::registrable(&host)?;
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        .then_some(host)
}

/// The domain whose logo `address` may show, or `None` when logos are off
/// or DMARC did not pass. The one gate in front of every lookup and every
/// logo drawn.
pub fn wanted(enabled: bool, dmarc_passed: bool, address: &str) -> Option<String> {
    if !enabled || !dmarc_passed {
        return None;
    }
    sender_domain(address)
}

/// Whether the message list shows its avatar column: Show Avatars is on and
/// some row has a face to put in it, a contact photo or a logo already
/// found. A list where nobody has either shows no column of initials.
pub fn column(show_avatars: bool, contact_photos: bool, logos: bool) -> bool {
    show_avatars && (contact_photos || logos)
}

/// The address a BIMI record names for the logo, when exactly one record
/// is valid: `v=BIMI1`, and an `l=` over https.
pub fn record_url(records: &[String]) -> Option<Url> {
    let mut found = records.iter().filter_map(|record| {
        let mut version = false;
        let mut location = None;
        for tag in record.split(';') {
            let Some((name, value)) = tag.split_once('=') else {
                continue;
            };
            match name.trim().to_ascii_lowercase().as_str() {
                "v" => version = value.trim().eq_ignore_ascii_case("BIMI1"),
                "l" => location = Some(value.trim()),
                _ => {}
            }
        }
        let url = Url::parse(location.filter(|_| version)?).ok()?;
        (url.scheme() == "https" && url.host_str().is_some()).then_some(url)
    });
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

/// Whether `svg` may be drawn: an SVG document without script, embedded
/// pictures or documents, event handlers, or a reference to anything
/// outside itself. BIMI's own profile, SVG Tiny PS, has none of these, so a
/// logo that does is not one.
pub fn screen(svg: &[u8]) -> bool {
    let Some(text) = std::str::from_utf8(svg)
        .ok()
        .filter(|_| svg.len() <= MOST_BYTES)
    else {
        return false;
    };
    let Ok(document) = roxmltree::Document::parse(text) else {
        return false;
    };
    if document.root_element().tag_name().name() != "svg" {
        return false;
    }
    let external = |value: &str| {
        let lower = value.to_ascii_lowercase();
        lower.contains("javascript:")
            || lower.match_indices("url(").any(|(at, _)| {
                !lower[at + 4..]
                    .trim_start_matches([' ', '\'', '"'])
                    .starts_with('#')
            })
            || lower.contains("@import")
    };
    document.descendants().all(|node| {
        if node.is_text() {
            return node.text().is_none_or(|text| !external(text));
        }
        if !node.is_element() {
            return true;
        }
        let banned = [
            "script",
            "foreignobject",
            "image",
            "iframe",
            "embed",
            "object",
            "audio",
            "video",
        ];
        !banned.contains(&node.tag_name().name().to_ascii_lowercase().as_str())
            && node.attributes().all(|a| {
                let name = a.name().to_ascii_lowercase();
                !name.starts_with("on")
                    && (name != "href" || a.value().starts_with('#'))
                    && !external(a.value())
            })
    })
}

/// Whether the answer holds a BIMI record at all, even one that names no
/// logo: a domain that publishes `l=` empty has declined, and says so.
fn has_record(records: &[String]) -> bool {
    records.iter().any(|record| {
        record
            .trim_start()
            .get(..2)
            .is_some_and(|v| v.eq_ignore_ascii_case("v="))
            && record.to_ascii_uppercase().contains("BIMI1")
    })
}

/// The logo address for mail from `domain`: the record at the From domain,
/// and only when it has no record, the one at its organisational domain.
async fn bimi_url(net: &impl Net, domain: &str) -> Option<Url> {
    let records = net.txt(&format!("default._bimi.{domain}")).await;
    if has_record(&records) {
        return record_url(&records);
    }
    let organisational = mailrs_domain::booking::registrable(domain).filter(|o| o != domain)?;
    record_url(&net.txt(&format!("default._bimi.{organisational}")).await)
}

/// What a lookup of a sender's logo came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    /// The screened SVG.
    Logo(Vec<u8>),
    /// The sender has none, or what it names is no logo.
    NoLogo,
    /// The server could not be reached or answered with an error, which
    /// says nothing about the logo: what is kept stays.
    Failed,
}

/// The SVG logo for mail from `domain`, screened: its BIMI record, then the
/// file the record names.
///
/// shortcut: a DNS answer that failed reads as "no record", since the
/// resolver gives back an empty list for both; move to a resolver that
/// tells them apart when a lookup that fails there costs a logo.
pub async fn fetch(net: &impl Net, client: &reqwest::Client, domain: &str) -> Fetched {
    let Some(url) = bimi_url(net, domain).await else {
        return Fetched::NoLogo;
    };
    match download(client, url).await {
        // A redirect may have led away from https.
        Ok(Some((url, bytes))) if url.scheme() == "https" && screen(&bytes) => Fetched::Logo(bytes),
        Ok(_) => Fetched::NoLogo,
        Err(_) => Fetched::Failed,
    }
}

/// The body at `url` and where it came from. `None` for an answer that
/// names no logo, such as a missing file or one over [`MOST_BYTES`], and an
/// error for a connection that failed or a server that is in trouble.
async fn download(
    client: &reqwest::Client,
    url: Url,
) -> Result<Option<(Url, Vec<u8>)>, reqwest::Error> {
    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "image/svg+xml")
        .send()
        .await?;
    let status = response.status();
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(response.error_for_status().unwrap_err());
    }
    if !status.is_success()
        || response
            .content_length()
            .is_some_and(|n| n > MOST_BYTES as u64)
    {
        return Ok(None);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > MOST_BYTES {
            return Ok(None);
        }
    }
    Ok(Some((response.url().clone(), body)))
}

/// What the cache knows about one domain.
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    /// The logo's PNG.
    Logo(PathBuf),
    /// Looked up lately, and there is none.
    None,
    /// Never looked up, or the answer has expired.
    Unknown,
}

/// The logos on disk: `<domain>.png` for a logo and `<domain>.none` for a
/// domain without one, each as old as its answer.
#[derive(Clone, Debug)]
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: PathBuf) -> Cache {
        Cache { dir }
    }

    /// What is kept for `domain` at `now`. Expiry is read from the file's
    /// age, so it holds across runs.
    pub fn entry(&self, domain: &str, now: SystemTime) -> Entry {
        let fresh = |path: &Path, keep: Duration| {
            std::fs::metadata(path)
                .and_then(|m| m.modified())
                .is_ok_and(|at| now.duration_since(at).unwrap_or_default() < keep)
        };
        let logo = self.dir.join(format!("{domain}.png"));
        if fresh(&logo, FOUND_FOR) {
            return Entry::Logo(logo);
        }
        if fresh(&self.dir.join(format!("{domain}.none")), NONE_FOR) {
            return Entry::None;
        }
        Entry::Unknown
    }

    /// Keeps the answer for `domain`: its logo, or that there is none. The
    /// other kind of file goes, so one answer stands at a time.
    pub fn put(&self, domain: &str, png: Option<&[u8]>) -> std::io::Result<Option<PathBuf>> {
        std::fs::create_dir_all(&self.dir)?;
        let (keep, drop) = match png {
            Some(_) => ("png", "none"),
            None => ("none", "png"),
        };
        let path = self.dir.join(format!("{domain}.{keep}"));
        std::fs::write(&path, png.unwrap_or_default())?;
        let _ = std::fs::remove_file(self.dir.join(format!("{domain}.{drop}")));
        Ok(png.map(|_| path))
    }
}

/// `svg` drawn by the sandboxed loader and kept as a small PNG on white,
/// since a logo is drawn for a light page and the avatar behind it has a
/// colour of its own.
async fn raster(svg: Vec<u8>) -> Option<Vec<u8>> {
    let picture = texture::decode(glib::Bytes::from_owned(svg)).await?;
    texture::off_thread(texture::WAIT, move || on_white(&shrunk_to(&picture, EDGE)))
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
            // remembered, so the next bind tries again.
            Entry::Unknown if self.core.demo || !self.core.network() => return Some(domain),
            Entry::Unknown => self.look_up(domain.clone()),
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

    fn records(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_bimi_record_names_its_logo() {
        let url = record_url(&records(&["v=BIMI1; l=https://example.com/logo.svg; a="]));
        assert_eq!(url.unwrap().as_str(), "https://example.com/logo.svg");
        let trailing = record_url(&records(&["v=BIMI1; l=https://example.com/t.svg;"]));
        assert_eq!(trailing.unwrap().as_str(), "https://example.com/t.svg");
        let spaced = record_url(&records(&[
            "v=BIMI1;l=https://example.com/a.svg;a=https://example.com/vmc.pem",
        ]));
        assert_eq!(spaced.unwrap().as_str(), "https://example.com/a.svg");
    }

    /// Records as four big senders publish them on 2026-11-30: a space
    /// after the semicolons or none, a trailing semicolon, and Google's own
    /// empty `l=`.
    #[test]
    fn real_records_read_as_their_domains_publish_them() {
        for (record, logo) in [
            (
                "v=BIMI1; l=https://media.licdn.com/media/AAYQAQQhAAgAAQAAAAAAABrLiVuNIZ3fRKGlFSn4hGZubg.svg; a=https://media.licdn.com/media/AAYABAQhAAgAAQAAAAAAAYFI0DP_wvHFSv6mYduMZuEwSA.pem;",
                true,
            ),
            (
                "v=BIMI1; l=https://www.paypalobjects.com/marketing/web/logos/paypal_ppe.svg; a=https://www.paypalobjects.com/marketing/web/logos/PPE_UK_DE_paypal_inc.pem",
                true,
            ),
            (
                "v=BIMI1;l=https://d3frv9g52qce38.cloudfront.net/amazondefault/order_1424920778_logo.svg;a=https://d3frv9g52qce38.cloudfront.net/amazondefault/amazon_web_services_inc_2026.pem",
                true,
            ),
            ("v=BIMI1; l=; a=; lps=googlewallet-noreply-bimi", false),
        ] {
            assert_eq!(record_url(&records(&[record])).is_some(), logo, "{record}");
        }
    }

    #[test]
    fn real_logos_pass_the_screen() {
        for svg in [
            &include_bytes!("logos_fixtures/linkedin.com.svg")[..],
            include_bytes!("logos_fixtures/paypal.com.svg"),
            include_bytes!("logos_fixtures/amazon.com.svg"),
            include_bytes!("logos_fixtures/ebay.com.svg"),
        ] {
            assert!(screen(svg), "{}", String::from_utf8_lossy(&svg[..80]));
        }
    }

    #[test]
    fn a_record_without_a_usable_logo_names_none() {
        for record in [
            "v=BIMI1; a=https://example.com/vmc.pem",
            "v=BIMI1; l=",
            "v=BIMI1; l=http://example.com/logo.svg",
            "v=BIMI1; l=data:image/svg+xml;base64,AAAA",
            "v=BIMI2; l=https://example.com/logo.svg",
            "l=https://example.com/logo.svg",
            "v=spf1 -all",
        ] {
            assert_eq!(record_url(&records(&[record])), None, "{record}");
        }
    }

    #[test]
    fn two_valid_records_name_none() {
        assert_eq!(
            record_url(&records(&[
                "v=BIMI1; l=https://a.example/logo.svg",
                "v=BIMI1; l=https://b.example/logo.svg",
            ])),
            None
        );
    }

    const TINY: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" version="1.2" baseProfile="tiny-ps" viewBox="0 0 96 96">
<title>Example</title><rect width="96" height="96" fill="#0a5"/><use href="#mark" fill="url(#g)"/></svg>"##;

    #[test]
    fn a_plain_svg_passes_the_screen() {
        assert!(screen(TINY.as_bytes()));
    }

    #[test]
    fn an_svg_with_script_or_outside_references_does_not() {
        let svg = |inner: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{inner}</svg>"#
            )
        };
        for inner in [
            "<script>alert(1)</script>",
            r#"<rect onload="x()" width="1" height="1"/>"#,
            r#"<image href="https://tracker.example/p.png"/>"#,
            r#"<a href="https://example.com"><rect width="1" height="1"/></a>"#,
            r#"<use xlink:href="https://example.com/x.svg#a"/>"#,
            r#"<foreignObject><div/></foreignObject>"#,
            r#"<rect style="fill:url(https://example.com/x)" width="1" height="1"/>"#,
            r#"<style>@import url(https://example.com/x.css);</style>"#,
            r#"<a href="javascript:alert(1)"/>"#,
        ] {
            assert!(!screen(svg(inner).as_bytes()), "{inner}");
        }
        assert!(!screen(b"<html><body/></html>"));
        assert!(!screen(b"not xml at all"));
        assert!(!screen(&[0xff, 0xfe, 0x00]));
    }

    #[test]
    fn an_svg_over_the_cap_does_not_pass() {
        let big = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><desc>{}</desc></svg>"#,
            "a".repeat(MOST_BYTES)
        );
        assert!(!screen(big.as_bytes()));
    }

    #[test]
    fn a_logo_is_wanted_only_when_on_and_dmarc_passed() {
        assert_eq!(
            wanted(true, true, "News@Mail.Example.co.uk").as_deref(),
            Some("mail.example.co.uk")
        );
        assert_eq!(wanted(false, true, "a@example.com"), None);
        assert_eq!(wanted(true, false, "a@example.com"), None);
        assert_eq!(wanted(true, true, "no-domain"), None);
        assert_eq!(wanted(true, true, "a@localhost"), None);
    }

    #[test]
    fn one_unchecked_message_keeps_a_sender_from_a_logo() {
        let pass = Some(Security {
            dmarc: Some(true),
            ..Security::default()
        });
        let fail = Some(Security {
            dmarc: Some(false),
            ..Security::default()
        });
        let checked = checked_senders(vec![
            ("Ann@Example.com".into(), pass),
            ("ann@example.com".into(), pass),
            ("bob@example.com".into(), pass),
            ("bob@example.com".into(), fail),
            ("cy@example.com".into(), None),
        ]);
        assert_eq!(checked, HashSet::from(["ann@example.com".to_string()]));
    }

    #[test]
    fn only_a_dmarc_pass_counts() {
        let pass = Security {
            dmarc: Some(true),
            ..Security::default()
        };
        let fail = Security {
            dmarc: Some(false),
            ..Security::default()
        };
        assert!(passed(Some(pass)));
        assert!(!passed(Some(fail)));
        assert!(!passed(Some(Security::default())));
        assert!(!passed(None));
    }

    #[test]
    fn the_cache_keys_by_domain_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let now = SystemTime::now();
        assert_eq!(cache.entry("example.com", now), Entry::Unknown);
        let path = cache.put("example.com", Some(b"png")).unwrap().unwrap();
        cache.put("nothing.example", None).unwrap();
        assert_eq!(cache.entry("example.com", now), Entry::Logo(path));
        assert_eq!(cache.entry("nothing.example", now), Entry::None);
        // Another domain, even a subdomain, shares neither.
        assert_eq!(cache.entry("other.example.com", now), Entry::Unknown);
        // A found logo outlives a miss.
        let later = now + NONE_FOR + Duration::from_secs(60);
        assert!(matches!(cache.entry("example.com", later), Entry::Logo(_)));
        assert_eq!(cache.entry("nothing.example", later), Entry::Unknown);
        let much_later = now + FOUND_FOR + Duration::from_secs(60);
        assert_eq!(cache.entry("example.com", much_later), Entry::Unknown);
    }

    #[test]
    fn a_new_answer_replaces_the_old_kind() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        cache.put("example.com", None).unwrap();
        cache.put("example.com", Some(b"png")).unwrap();
        assert!(matches!(
            cache.entry("example.com", SystemTime::now()),
            Entry::Logo(_)
        ));
        assert!(!dir.path().join("example.com.none").exists());
    }

    struct Dns(Vec<(String, Vec<String>)>, std::sync::Mutex<Vec<String>>);

    impl Dns {
        fn new(records: Vec<(String, Vec<String>)>) -> Dns {
            Dns(records, Default::default())
        }

        fn asked(&self) -> Vec<String> {
            self.1.lock().unwrap().clone()
        }
    }

    impl Net for Dns {
        async fn mx(&self, _: &str) -> Vec<String> {
            Vec::new()
        }
        async fn srv(&self, _: &str) -> Vec<mailrs_discover::SrvRecord> {
            Vec::new()
        }
        async fn txt(&self, name: &str) -> Vec<String> {
            self.1.lock().unwrap().push(name.to_string());
            self.0
                .iter()
                .find(|(asked, _)| asked == name)
                .map(|(_, answer)| answer.clone())
                .unwrap_or_default()
        }
        async fn get(&self, _: &str) -> Option<String> {
            None
        }
        async fn reaches(&self, _: &str, _: u16, _: mailrs_discover::Security) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn the_record_is_asked_for_at_the_domain_alone() {
        use wiremock::matchers::any;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_string(TINY))
            .mount(&server)
            .await;
        // The record names an http address, which the fetch refuses before
        // it asks the server anything.
        let dns = Dns::new(vec![(
            "default._bimi.example.com".into(),
            vec![format!("v=BIMI1; l={}/logo.svg", server.uri())],
        )]);
        assert_eq!(
            fetch(&dns, &reqwest::Client::new(), "example.com").await,
            Fetched::NoLogo
        );
        assert!(server.received_requests().await.unwrap().is_empty());
        // No record at all asks nobody.
        assert_eq!(
            fetch(&dns, &reqwest::Client::new(), "other.example").await,
            Fetched::NoLogo
        );
    }

    #[tokio::test]
    async fn a_server_that_cannot_be_reached_is_not_a_missing_logo() {
        // Nothing listens on port 1.
        let dns = Dns::new(vec![(
            "default._bimi.example.com".into(),
            vec!["v=BIMI1; l=https://127.0.0.1:1/logo.svg".into()],
        )]);
        let client = reqwest::Client::new();
        assert_eq!(fetch(&dns, &client, "example.com").await, Fetched::Failed);
    }

    #[tokio::test]
    async fn a_missing_file_is_a_missing_logo_and_a_server_error_is_not() {
        use wiremock::matchers::any;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let url = |server: &MockServer| Url::parse(&format!("{}/logo.svg", server.uri())).unwrap();
        for (status, missing) in [(404, true), (503, false)] {
            let server = MockServer::start().await;
            Mock::given(any())
                .respond_with(ResponseTemplate::new(status))
                .mount(&server)
                .await;
            let answer = download(&reqwest::Client::new(), url(&server)).await;
            match missing {
                true => assert!(matches!(answer, Ok(None)), "{status}"),
                false => assert!(answer.is_err(), "{status}"),
            }
        }
    }

    #[tokio::test]
    async fn a_subdomain_sender_tries_its_own_record_before_the_organisational_one() {
        let own = "v=BIMI1; l=https://mail.example.co.uk/own.svg";
        let parent = "v=BIMI1; l=https://example.co.uk/parent.svg";
        let records = |own_answer: Vec<String>| {
            Dns::new(vec![
                ("default._bimi.mail.example.co.uk".into(), own_answer),
                ("default._bimi.example.co.uk".into(), vec![parent.into()]),
            ])
        };
        // A record at the From domain is used, and the parent never asked.
        let dns = records(vec![own.into()]);
        let url = bimi_url(&dns, "mail.example.co.uk").await.unwrap();
        assert_eq!(url.path(), "/own.svg");
        assert_eq!(dns.asked(), ["default._bimi.mail.example.co.uk"]);
        // With none there, the organisational domain answers.
        let dns = records(Vec::new());
        let url = bimi_url(&dns, "mail.example.co.uk").await.unwrap();
        assert_eq!(url.path(), "/parent.svg");
        assert_eq!(
            dns.asked(),
            [
                "default._bimi.mail.example.co.uk",
                "default._bimi.example.co.uk"
            ]
        );
        // A record that declines is an answer: no fall back.
        let dns = records(vec!["v=BIMI1; l=; a=".into()]);
        assert_eq!(bimi_url(&dns, "mail.example.co.uk").await, None);
        assert_eq!(dns.asked().len(), 1);
        // The organisational domain itself is asked once.
        let dns = records(Vec::new());
        assert_eq!(
            bimi_url(&dns, "example.co.uk").await.unwrap().path(),
            "/parent.svg"
        );
        assert_eq!(dns.asked(), ["default._bimi.example.co.uk"]);
    }

    #[test]
    fn the_avatar_column_follows_what_there_is_to_show() {
        assert!(!column(true, false, false), "nothing to show, no column");
        assert!(column(true, true, false));
        assert!(column(true, false, true));
        assert!(!column(false, true, true), "Show Avatars off wins");
    }

    #[tokio::test]
    async fn a_logo_over_the_cap_is_dropped_while_it_downloads() {
        use wiremock::matchers::any;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; MOST_BYTES + 1]))
            .mount(&server)
            .await;
        let url = Url::parse(&format!("{}/logo.svg", server.uri())).unwrap();
        assert!(matches!(
            download(&reqwest::Client::new(), url).await,
            Ok(None)
        ));
    }

    #[tokio::test]
    async fn a_small_logo_downloads_with_its_address() {
        use wiremock::matchers::any;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_string(TINY))
            .mount(&server)
            .await;
        let url = Url::parse(&format!("{}/logo.svg", server.uri())).unwrap();
        let (from, body) = download(&reqwest::Client::new(), url)
            .await
            .unwrap()
            .unwrap();
        assert!(from.path().ends_with("logo.svg"));
        assert_eq!(body, TINY.as_bytes());
    }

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
