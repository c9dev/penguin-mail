//! What a person does in Contacts that changes the book: delete, Undo,
//! turn contacts on or off for an account, merge, link, save from mail,
//! the VIP button and the remote images switch. Each call goes to the
//! run, which writes, reads the book again and says what happened in the
//! lane; a call that comes after the space closed does nothing.

use super::handle::ContactsHandle;
use super::records::ContactAskData;
use crate::FfiError;

#[uniffi::export]
impl ContactsHandle {
    /// Takes the contact each of the rows `ids` shows off the screen, and
    /// says what went in the lane with an Undo. The delete goes to the
    /// account when the lane closes.
    pub async fn delete(&self, ids: Vec<String>) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.delete_rows(ids).await })
        })
        .await
    }

    /// Takes back what the lane offers, if it still does.
    pub async fn undo(&self) -> Result<(), FfiError> {
        self.on_open((), |run, _| Box::pin(async move { run.undo().await }))
            .await
    }

    /// The lane `token` ran out of time, and a delete it held goes. Only
    /// the newest lane goes.
    pub async fn lane_ended(&self, token: u64) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.lane_ended(token).await })
        })
        .await
    }

    /// Turns contacts on for `account`.
    pub async fn turn_on(&self, account: i64) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.turn_on(account).await })
        })
        .await
    }

    /// The question before contacts are turned off for `account`.
    pub async fn turn_off_question(
        &self,
        account: i64,
    ) -> Result<Option<ContactAskData>, FfiError> {
        self.on_open(None, move |run, _| {
            Box::pin(async move { Some(run.turn_off_question(account).into()) })
        })
        .await
    }

    /// Turns contacts off for `account`, which forgets the copy on this
    /// computer. Undo turns them on again.
    pub async fn turn_off(&self, account: i64) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.turn_off(account).await })
        })
        .await
    }

    /// Chooses which of the two contacts of a merge row is kept: the
    /// page draws again.
    pub async fn keep_contact(&self, row: String, index: u32) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.keep_contact(&row, index as usize).await })
        })
        .await
    }

    /// Merges the two contacts of a merge row: the one kept takes what only
    /// the other holds, and the other is deleted once the lane closes.
    pub async fn merge(&self, row: String) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.merge(&row).await })
        })
        .await
    }

    /// Chooses whose name a link row shows: the page draws again.
    pub async fn show_name_of(&self, row: String, first: bool) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.show_name_of(&row, first).await })
        })
        .await
    }

    /// Links the two contacts of a link row as one person.
    pub async fn link(&self, row: String) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.link(&row).await })
        })
        .await
    }

    /// Saves the correspondent of a From mail row as a contact of
    /// `account`.
    pub async fn save_from_mail(&self, row: String, account: i64) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.save_from_mail(&row, account).await })
        })
        .await
    }

    /// The VIP button of the person a row shows.
    pub async fn toggle_vip(&self, row: String) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.toggle_vip(&row).await })
        })
        .await
    }

    /// Allows or blocks remote images for every address of the person a
    /// row shows.
    pub async fn set_images(&self, row: String, on: bool) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.set_images(&row, on).await })
        })
        .await
    }
}
