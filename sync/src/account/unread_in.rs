//! A folder's unread mail, listed whole into a disk-backed snapshot
//! before Mark All as Read changes any of it.

use mailrs_domain::MailSet;
use mailrs_store::threads;

use super::{AccountSync, Snapshot};
use crate::{BackendError, RemoteRef, SyncError};

const PAGE: usize = 500;

impl AccountSync {
    /// Every unread message in `folder`, older mail than the store keeps
    /// among it. The server lists it, following its cursor to the end,
    /// unless the account's mailboxes live on this computer. Listing all of
    /// it first means a message the run fails to change cannot hide the
    /// mail behind it.
    pub(crate) async fn unread_in(&self, folder: &MailSet) -> Result<Snapshot, SyncError> {
        let snapshot = Snapshot::new()?;
        if self.services.capabilities().local_mailboxes {
            let mut after = String::new();
            loop {
                let (account_id, from, folder) = (self.account_id, after.clone(), folder.clone());
                let page = self
                    .db
                    .read(move |c| threads::unread_ids(c, account_id, &folder, &from, PAGE as i64))
                    .await?;
                let Some((_, last)) = page.last() else { break };
                after = last.clone();
                let refs: Vec<RemoteRef> = page
                    .into_iter()
                    .map(|(thread_id, id)| RemoteRef { id, thread_id })
                    .collect();
                snapshot.append(&refs)?;
            }
            return Ok(snapshot);
        }
        let mailbox = match folder {
            MailSet::Role(role) => self.mail.mailbox_for(*role),
            MailSet::Mailbox(id) => Some(id.clone()),
            _ => None,
        };
        let Some(mailbox) = mailbox else {
            return Ok(snapshot);
        };
        let mut cursor = None;
        loop {
            let page = self
                .mail
                .unread_page(&mailbox, cursor.as_deref(), PAGE)
                .await?;
            snapshot.append(&page.refs)?;
            let Some(next) = page.next else { break };
            if !snapshot.cursor(&next)? {
                return Err(BackendError::StateLost.into());
            }
            cursor = Some(next);
        }
        Ok(snapshot)
    }
}
