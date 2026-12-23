//! The face beside a row or a message: a contact's photo first, then the
//! logo of the sender's domain. Rust finds both; Swift draws the bytes.
//!
//! A logo is looked up once per domain, for mail that passed DMARC on the
//! account's own server and only while Show Logos is on, as the GTK app
//! does ([`mailrs_client::logos`]). What is kept is the screened SVG, which
//! never leaves Rust unscreened.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use mailrs_client::assistant::sources::web::{Guard, page_client};
use mailrs_client::logos::{Cache, Entry, Fetched, fetch, wanted};
use mailrs_client::photos::{self, Files};
use mailrs_discover::RealNet;

use crate::PenguinMail;
use crate::error::FfiError;
use crate::owner::Owned;

/// How long the index of contact photos is trusted before the address
/// books are read again.
const INDEX_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// A picture to draw.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FaceData {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// What the owner remembers between faces.
#[derive(Default)]
pub(crate) struct Faces {
    files: RefCell<Option<(Instant, Rc<Files>)>>,
    /// Domains asked about this run, whatever the answer, so each is
    /// looked up at most once.
    settled: RefCell<HashSet<String>>,
}

impl Faces {
    /// An address book was read: the photo index is read again at the
    /// next face.
    pub(crate) fn stale(&self) {
        *self.files.borrow_mut() = None;
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The face for `email`: the contact's photo, else the sender's logo
    /// when `dmarc_passed` says the mail's own checks make one meaningful
    /// and Show Logos is on. None when there is no face to draw.
    pub async fn face(
        &self,
        email: String,
        dmarc_passed: bool,
    ) -> Result<Option<FaceData>, FfiError> {
        self.run(move |owned| Box::pin(async move { face(&owned, &email, dmarc_passed).await }))
            .await
    }
}

async fn face(owned: &Rc<Owned>, email: &str, dmarc_passed: bool) -> Option<FaceData> {
    let key = email.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    let core = &owned.core;
    if let Some(path) = index(owned).await.get(&key).cloned() {
        let photo = core
            .runtime()
            .spawn_blocking(move || photos::read(&path))
            .await
            .ok()
            .flatten();
        if let Some(photo) = photo {
            return Some(FaceData {
                mime: photo.mime.to_owned(),
                bytes: photo.bytes,
            });
        }
    }
    let settings = owned.settings.settings();
    let domain = wanted(
        settings.show_logos && settings.show_avatars,
        dmarc_passed,
        &key,
    )?;
    let cache = Cache::new(mailrs_client::core::logo_dir(core.demo_folder()));
    let kept = match cache.entry(&domain, SystemTime::now()) {
        Entry::Logo(path) => Some((path, "image/png")),
        Entry::Svg(path) => Some((path, "image/svg+xml")),
        Entry::None => return None,
        // Offline, or in the demo, nothing is asked and nothing is
        // remembered, so the next ask tries again.
        Entry::Unknown if core.demo || !core.network() => return None,
        Entry::Unknown => {
            if !owned.faces.settled.borrow_mut().insert(domain.clone()) {
                return None;
            }
            let asked = domain.clone();
            let fetched = core
                .call(async move {
                    let net = RealNet::new()?;
                    let client = page_client(Guard::system(false)).map_err(anyhow::Error::msg)?;
                    Ok::<_, anyhow::Error>(fetch(&net, &client, &asked).await)
                })
                .await;
            // A lookup that failed leaves what is kept as it is, so being
            // offline for a moment does not take a logo away.
            let svg = match fetched {
                Ok(Fetched::Logo(svg)) => Some(svg),
                Ok(Fetched::NoLogo) => None,
                Ok(Fetched::Failed) | Err(_) => return None,
            };
            let put = cache.clone();
            let kept = domain.clone();
            let stored = core
                .runtime()
                .spawn_blocking(move || put.put_svg(&kept, svg.as_deref()))
                .await;
            match stored {
                Ok(Ok(Some(path))) => Some((path, "image/svg+xml")),
                Ok(Ok(None)) => None,
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "could not keep a sender logo");
                    None
                }
                Err(_) => None,
            }
        }
    }?;
    let (path, mime) = kept;
    let bytes = core
        .runtime()
        .spawn_blocking(move || std::fs::read(path))
        .await
        .ok()?
        .ok()?;
    Some(FaceData {
        mime: mime.to_owned(),
        bytes,
    })
}

/// The contact photo files on disk, by address, read again when the last
/// reading is old.
async fn index(owned: &Rc<Owned>) -> Rc<Files> {
    if let Some((at, files)) = &*owned.faces.files.borrow()
        && at.elapsed() < INDEX_FOR
    {
        return Rc::clone(files);
    }
    let core = &owned.core;
    let found = core
        .read(mailrs_store::contacts::suggestions)
        .await
        .unwrap_or_default();
    let dir = core.contacts().photo_dir().to_path_buf();
    let named: Vec<(String, String)> = found
        .iter()
        .filter_map(|p| Some((p.email.clone(), p.photo_file.clone()?)))
        .collect();
    let files = core
        .runtime()
        .spawn_blocking(move || photos::on_disk(dir, named))
        .await
        .unwrap_or_default();
    let files = Rc::new(files);
    *owned.faces.files.borrow_mut() = Some((Instant::now(), Rc::clone(&files)));
    files
}
