//! What Contacts writes, as the windows ask for it. The rules live in
//! `mailrs_client::contacts::ops`; these take the app and hand its core on.

use std::rc::Rc;

use anyhow::Result;
use mailrs_client::contacts::ops::{self, CoreWriter};
use mailrs_gmail::ContactFields;
use mailrs_store::address_book::{Contact, Link};

use crate::app::App;

pub use mailrs_client::contacts::ops::merge_into;

/// Writes a new contact into `account`, or the changes to `original`, and
/// answers the contact as saved.
pub async fn save(
    app: &Rc<App>,
    account: mailrs_domain::AccountId,
    original: Option<Contact>,
    fields: ContactFields,
    demo: Contact,
) -> Result<Contact> {
    ops::save(&CoreWriter(&app.core), account, original, fields, demo).await
}

/// Deletes `contact` from its account.
pub async fn delete(app: &Rc<App>, contact: Contact) -> Result<()> {
    ops::delete(&CoreWriter(&app.core), contact).await
}

/// Deletes `contacts` one after another. When the account refuses some, the
/// answer says how many and why.
pub async fn delete_all(app: &Rc<App>, contacts: Vec<Contact>) -> Option<String> {
    ops::delete_all(&CoreWriter(&app.core), contacts).await
}

/// Allows or blocks remote images for each of `emails`, and answers the
/// list as it stands.
pub async fn set_images(
    app: &Rc<App>,
    emails: Vec<String>,
    on: bool,
) -> Result<Vec<mailrs_store::image_senders::ImageSender>> {
    let now = chrono::Utc::now().timestamp_millis();
    ops::set_images(&CoreWriter(&app.core), emails, on, now).await
}

/// Links two contacts, neither of which changes.
pub async fn link_pair(app: &Rc<App>, link: Link) -> Result<()> {
    ops::link_pair(&CoreWriter(&app.core), link).await
}

/// Takes a link away again.
pub async fn unlink(app: &Rc<App>, link: Link) -> Result<()> {
    ops::unlink(&CoreWriter(&app.core), link).await
}

/// Saves someone from mail as a contact of `account`.
pub async fn save_correspondent(
    app: &Rc<App>,
    account: mailrs_domain::AccountId,
    name: &str,
    email: &str,
) -> Result<Contact> {
    ops::save_correspondent(&CoreWriter(&app.core), account, name, email).await
}
