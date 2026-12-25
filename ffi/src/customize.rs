//! Customize Mailboxes for Swift: what the sheet shows and the edits it
//! makes. The rules are `mailrs_client::sidebar::customize`.

use futures::future::LocalBoxFuture;
use mailrs_client::sidebar::customize::{self, Edit};

use crate::accounts;
use crate::{FfiError, PenguinMail};

/// A mailbox that may be a favorite.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomizeChoiceData {
    pub key: String,
    pub title: String,
    /// The account's address, to tell same-named rows apart.
    pub account: String,
}

/// A row with its box and arrows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomizeRowData {
    pub key: String,
    pub title: String,
    pub shown: bool,
    pub can_up: bool,
    pub can_down: bool,
}

/// A group of rows with its own box.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomizeGroupData {
    pub title: String,
    pub key: String,
    pub shown: bool,
    pub rows: Vec<CustomizeRowData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomizeFavoriteData {
    pub key: String,
    pub title: String,
    pub account: String,
    pub name: String,
    pub can_up: bool,
    pub can_down: bool,
}

/// What the sheet shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomizeData {
    pub favorites_shown: bool,
    pub favorites: Vec<CustomizeFavoriteData>,
    pub available: Vec<CustomizeChoiceData>,
    pub groups: Vec<CustomizeGroupData>,
}

/// What a person can do in the sheet.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CustomizeChange {
    Show { key: String, shown: bool },
    MoveMailbox { key: String, up: bool },
    MoveSmart { id: String, up: bool },
    MoveAccount { email: String, up: bool },
    Favorite { key: String },
    Unfavorite { key: String },
    RenameFavorite { key: String, name: String },
    MoveFavorite { key: String, up: bool },
    Restore,
}

impl From<CustomizeChange> for Edit {
    fn from(change: CustomizeChange) -> Edit {
        match change {
            CustomizeChange::Show { key, shown } => Edit::Show(key, shown),
            CustomizeChange::MoveMailbox { key, up } => Edit::MoveMailbox(key, up),
            CustomizeChange::MoveSmart { id, up } => Edit::MoveSmart(id, up),
            CustomizeChange::MoveAccount { email, up } => Edit::MoveAccount(email, up),
            CustomizeChange::Favorite { key } => Edit::Favorite(key),
            CustomizeChange::Unfavorite { key } => Edit::Unfavorite(key),
            CustomizeChange::RenameFavorite { key, name } => Edit::RenameFavorite(key, name),
            CustomizeChange::MoveFavorite { key, up } => Edit::MoveFavorite(key, up),
            CustomizeChange::Restore => Edit::Restore,
        }
    }
}

fn data(sheet: customize::Sheet) -> CustomizeData {
    CustomizeData {
        favorites_shown: sheet.favorites_shown,
        favorites: sheet
            .favorites
            .into_iter()
            .map(|f| CustomizeFavoriteData {
                key: f.key,
                title: f.title,
                account: f.account.unwrap_or_default(),
                name: f.name,
                can_up: f.can_up,
                can_down: f.can_down,
            })
            .collect(),
        available: sheet
            .available
            .into_iter()
            .map(|c| CustomizeChoiceData {
                key: c.key,
                title: c.name,
                account: c.account.unwrap_or_default(),
            })
            .collect(),
        groups: sheet
            .groups
            .into_iter()
            .map(|g| CustomizeGroupData {
                title: g.title,
                key: g.key,
                shown: g.shown,
                rows: g
                    .rows
                    .into_iter()
                    .map(|r| CustomizeRowData {
                        key: r.key,
                        title: r.title,
                        shown: r.shown,
                        can_up: r.can_up,
                        can_down: r.can_down,
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[uniffi::export]
impl PenguinMail {
    /// What the Customize Mailboxes sheet shows now.
    pub async fn customize_sidebar(&self) -> Result<CustomizeData, FfiError> {
        self.run(
            |owned| -> LocalBoxFuture<'static, Result<CustomizeData, FfiError>> {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let read = accounts::read(&owned.core, &settings)
                        .await
                        .map_err(FfiError::failed)?;
                    Ok(data(customize::sheet(&read.mail, &settings)))
                })
            },
        )
        .await?
    }

    /// Makes one edit of the sheet and answers the sheet as it is after.
    pub async fn customize(&self, change: CustomizeChange) -> Result<CustomizeData, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<CustomizeData, FfiError>> {
                Box::pin(async move {
                    let first = owned.settings.settings();
                    let read = accounts::read(&owned.core, &first)
                        .await
                        .map_err(FfiError::failed)?;
                    // Read after the wait: an edit sent just before this one
                    // lands while the accounts are read, and the layout
                    // this one changes must hold it.
                    let settings = owned.settings.settings();
                    if let Some(change) = customize::apply(&settings, &read.mail, change.into()) {
                        owned.change_settings(change);
                    }
                    let settings = owned.settings.settings();
                    Ok(data(customize::sheet(&read.mail, &settings)))
                })
            },
        )
        .await?
    }
}
