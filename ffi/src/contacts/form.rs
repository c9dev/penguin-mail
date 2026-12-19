//! The contact form: opening it for a new contact or an existing one,
//! saving it, and the rules of the photo. The form's rules (what it
//! lists, what a save writes, what is refused) are the run's; this passes
//! the person's choices to it and sends what it draws.

use mailrs_client::contacts::form::Values;
use mailrs_client::photos;

use super::handle::{ContactsHandle, asked};
use super::records::{
    ContactKeyData, ContactValuesData, PhotoChangeData, PhotoRefusalData, SaveOutcome, SquareData,
};
use crate::{FfiError, PenguinMail};

#[uniffi::export]
impl ContactsHandle {
    /// Opens the form for a new contact. A form that holds typing asks
    /// first.
    pub async fn begin_new(&self) -> Result<(), FfiError> {
        self.on_open((), |run, sink| {
            Box::pin(async move { asked(&sink, run.begin_new().await) })
        })
        .await
    }

    /// Opens the form for `key`, or for the selected person's own contact
    /// when none is given. Choosing another of the person's contacts while
    /// the form holds typing asks first.
    pub async fn edit(&self, key: Option<ContactKeyData>) -> Result<(), FfiError> {
        let key = key.map(|k| (k.account, k.resource));
        self.on_open((), move |run, sink| {
            Box::pin(async move { asked(&sink, run.begin_edit(key).await) })
        })
        .await
    }

    /// Cancel on the form: back to the person. A form that holds typing
    /// asks first.
    pub async fn cancel_form(&self) -> Result<(), FfiError> {
        self.on_open((), |run, sink| {
            Box::pin(async move { asked(&sink, run.cancel_form().await) })
        })
        .await
    }

    /// Deletes the contact the form edits, which is not always the one its
    /// row shows. Say so in the lane, with an Undo.
    pub async fn delete_contact(&self, key: ContactKeyData) -> Result<(), FfiError> {
        let key = (key.account, key.resource);
        self.on_open((), move |run, _| {
            Box::pin(async move { run.delete(vec![key]).await })
        })
        .await
    }

    /// Show in Contacts: opens the person who holds `email` in the whole
    /// list. False when nobody does, and then nothing moves. A form that
    /// holds typing asks first.
    pub async fn show_contact(&self, email: String) -> Result<bool, FfiError> {
        self.on_open(false, move |run, sink| {
            Box::pin(async move {
                let shown = run.show_contact(&email).await;
                asked(&sink, shown.leave);
                shown.found
            })
        })
        .await
    }

    /// Says whether the form holds typing a move would lose.
    pub async fn form_changed(&self, dirty: bool) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.form_changed(dirty) })
        })
        .await
    }

    /// The form's Save. `target` is the account a new contact is saved to.
    pub async fn save(
        &self,
        values: ContactValuesData,
        target: i64,
        photo: PhotoChangeData,
    ) -> Result<SaveOutcome, FfiError> {
        let values: Values = values.into();
        self.on_open(SaveOutcome::Saved, move |run, _| {
            Box::pin(async move {
                match run.save_form(values, photo.into(), target).await {
                    mailrs_client::contacts::run::Saved::Done => SaveOutcome::Saved,
                    mailrs_client::contacts::run::Saved::Fail(words) => SaveOutcome::Said { words },
                }
            })
        })
        .await
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The square of a `width` by `height` picture a crop keeps, for a
    /// `zoom` of 1 or more and a place `x` and `y`, each from 0 to 1.
    pub fn photo_square(&self, width: u32, height: u32, zoom: f64, x: f64, y: f64) -> SquareData {
        let square = photos::square(width as usize, height as usize, zoom, x, y);
        SquareData {
            left: square.left,
            top: square.top,
            side: square.side,
            face: photos::FACE as u32,
        }
    }

    /// Whether a new contact can be saved: it has a name or an address,
    /// and some account keeps contacts.
    pub fn contact_can_save_new(&self, values: ContactValuesData, has_target: bool) -> bool {
        mailrs_client::contacts::form::can_save_new(&values.into(), has_target)
    }

    /// What to say about a photo that cannot be opened.
    pub fn photo_refusal(&self) -> PhotoRefusalData {
        let words = photos::refusal();
        PhotoRefusalData {
            heading: words.heading,
            body: words.body,
            close: words.close,
        }
    }

    /// Whether a picked photo of `bytes` that is `width` by `height` is
    /// small enough to open.
    pub fn photo_readable(&self, width: u32, height: u32, bytes: u64) -> bool {
        photos::readable(width, height, bytes)
    }
}
