//! The band above the mail list for an account whose server is nearly
//! full. `client::storage::bands` decides which accounts have one, what it
//! says, where it shows and when a dismissal ends; this reads the settings
//! and the last answers, and writes the person's dismissal.

use mailrs_client::settings::Change;
use mailrs_client::storage::bands::{Bands, rebuild};

use crate::accounts::MailboxKey;
use crate::compose::accounts;
use crate::{FfiError, PenguinMail};

/// One account's band.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StorageBandData {
    pub account: i64,
    pub address: String,
    /// What it says: "{address} is 95% full", or that the account is full
    /// and may refuse new mail.
    pub line: String,
    /// Whether the account is full, rather than nearly.
    pub full: bool,
}

/// What the owner keeps of the bands: which the person closed.
pub(crate) type Closed = Bands;

#[uniffi::export]
impl PenguinMail {
    /// The bands that show over `shown`: All Inboxes and each account's own
    /// mailboxes, never a search. `EngineEvent::StorageChanged` says when to
    /// ask again, and a change of mailbox does too.
    pub async fn storage_bands(&self, shown: MailboxKey) -> Result<Vec<StorageBandData>, FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let all = accounts(&owned, &settings).await?;
                let rebuilt = rebuild(&all, &owned.storage.snapshot(), &settings.storage_dismissed);
                // A dismissal a new level ended is forgotten, so the level
                // after it is news again.
                for account in rebuilt.lapsed {
                    owned.change_settings(Change::StorageDismissed {
                        account,
                        full: None,
                    });
                }
                owned.bands.set(&rebuilt.bands);
                let mailbox = shown.mailbox(&[], &settings);
                Ok(owned
                    .bands
                    .visible(&rebuilt.bands, &mailbox)
                    .into_iter()
                    .map(|band| StorageBandData {
                        account: band.account,
                        address: band.email,
                        line: band.line,
                        full: band.full,
                    })
                    .collect())
            })
        })
        .await?
    }

    /// Review Storage: takes the account's band down at the level it is at,
    /// which the settings keep, so a restart does not bring it back. The
    /// frontend then opens Settings on the account. Fails for an account
    /// whose band is not up.
    pub async fn review_storage(&self, account: i64) -> Result<(), FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let all = accounts(&owned, &settings).await?;
                let rebuilt = rebuild(&all, &owned.storage.snapshot(), &settings.storage_dismissed);
                let Some(band) = rebuilt
                    .bands
                    .into_iter()
                    .find(|band| band.account == account)
                else {
                    return Err(FfiError::failed("that account has no storage warning"));
                };
                owned.change_settings(Change::StorageDismissed {
                    account: band.email,
                    full: Some(band.full),
                });
                Ok(())
            })
        })
        .await?
    }

    /// The band's close button: hides it until the next launch, or until
    /// the account's level changes.
    pub fn hide_storage_band(&self, account: i64) {
        self.post(move |owned| owned.bands.close(account));
    }
}
