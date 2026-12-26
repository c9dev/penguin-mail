//! Mail files and attached messages, opened from their own bytes.
//!
//! A loose message is in no store and has no thread, so Swift cannot name
//! it with a `ThreadKey`. It is read once, held here under an id, and
//! shown by a conversation of its own with `ThreadHandle::show_loose`,
//! which takes it: an id shows once. `client` decides what a file may be
//! (`mail_file`), the title and what the window may do with the message
//! (`open_thread::loose`); this holds the bytes between the two calls.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use mailrs_client::open_thread::Loose;
use mailrs_client::open_thread::Origin;
use mailrs_client::settings::AccountUse;
use mailrs_domain::AccountId;

use crate::compose::{accounts, with_outgoing};
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// A loose message held for the window that shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LooseFileData {
    /// What `ThreadHandle::show_loose` takes. Valid until it does, or
    /// until `PenguinMail::forget_loose_file`.
    pub id: u64,
    /// False when the app has no account to answer from, so Reply and
    /// Forward are off.
    pub answerable: bool,
}

/// The window's title and the line under it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TitleData {
    /// The subject, or "Message" when it has none.
    pub title: String,
    /// The file's name, or the message it was attached to.
    pub subtitle: String,
    /// The thread the message is shown as, which Reply and Forward name.
    pub key: crate::ThreadKey,
}

/// The loose messages read and not yet shown, by id.
#[derive(Default)]
pub(crate) struct Stash {
    next: Cell<u64>,
    held: RefCell<HashMap<u64, Loose>>,
}

impl Stash {
    pub(crate) fn put(&self, loose: Loose) -> LooseFileData {
        let id = self.next.get() + 1;
        self.next.set(id);
        let answerable = loose.has_account;
        self.held.borrow_mut().insert(id, loose);
        LooseFileData { id, answerable }
    }

    pub(crate) fn take(&self, id: u64) -> Option<Loose> {
        self.held.borrow_mut().remove(&id)
    }
}

/// The account a file acts as: the one Preferences sets for new messages,
/// else the first. `None` when the app has no account at all.
async fn default_account(owned: &Owned) -> Result<Option<AccountId>, FfiError> {
    let settings = owned.settings.settings();
    let accounts = accounts(owned, &settings).await?;
    Ok(with_outgoing(
        &owned.core,
        &*owned.settings,
        &settings,
        &accounts,
        |outgoing| outgoing.account_for(AccountUse::NewMessages, None),
    ))
}

#[uniffi::export]
impl PenguinMail {
    /// Reads the mail file at `path` and holds it as a loose message that
    /// acts as the default account. Fails with the words for the window
    /// that says why a file will not open.
    pub async fn read_mail_file(&self, path: String) -> Result<LooseFileData, FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                let path = std::path::PathBuf::from(path);
                let reading = path.clone();
                let raw = owned
                    .core
                    .runtime()
                    .spawn_blocking(move || mailrs_client::mail_file::read_message(&reading))
                    .await
                    .map_err(FfiError::failed)?
                    .map_err(|reason| FfiError::Failed { reason })?;
                let account = default_account(&owned).await?;
                Ok(owned.loose.put(Loose {
                    raw: std::sync::Arc::new(raw),
                    account_id: account.unwrap_or_default(),
                    has_account: account.is_some(),
                    origin: Origin::File(path),
                }))
            })
        })
        .await?
    }

    /// Lets go of a loose message no window will show, as when its window
    /// closed before it opened.
    pub fn forget_loose_file(&self, id: u64) {
        self.post(move |owned| {
            owned.loose.take(id);
        });
    }
}
