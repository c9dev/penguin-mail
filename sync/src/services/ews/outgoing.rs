//! Sending and drafts. A message goes to Exchange as the MIME the composer
//! wrote, so OpenPGP and S/MIME reach the recipient untouched, and the
//! server files the copy in Sent Items. A draft is a message in Drafts;
//! saving it again makes the new one before deleting the old, so a failure
//! never leaves the person without their draft.

use mailrs_domain::Role;
use mailrs_domain::translate::gettext;
use mailrs_ews::{EwsError, Listing};

use super::{Ews, backend};
use crate::BackendError;
use crate::api::{DraftRef, SavedDraft};

fn message_id_of(raw: &[u8]) -> Result<String, BackendError> {
    mailrs_mime::head::message_id(raw)
        .ok_or_else(|| BackendError::Refused(gettext("The message has no Message-ID.")))
}

fn gone(err: &EwsError) -> bool {
    matches!(err, EwsError::Server { code, .. } if code == "ErrorItemNotFound")
}

impl Ews {
    pub(super) async fn send_raw(&self, raw: &[u8]) -> Result<String, BackendError> {
        let id = message_id_of(raw)?;
        self.client().send_mime(raw).await.map_err(backend)?;
        Ok(id)
    }

    pub(super) async fn save(
        &self,
        old: Option<&str>,
        raw: &[u8],
    ) -> Result<SavedDraft, BackendError> {
        let made = self.client().save_draft(raw).await.map_err(backend)?;
        if let Some(old) = old {
            match self.client().delete_draft(old).await {
                Ok(()) => {}
                Err(err) if gone(&err) => {}
                Err(err) => tracing::warn!(%err, "the draft before this one stays in Drafts"),
            }
        }
        Ok(SavedDraft {
            draft_id: made.clone(),
            message_id: made.clone(),
            thread_id: made,
        })
    }

    /// Sends the draft the server holds. Its MIME from the server is not
    /// sure to carry the Bcc header, so the server sends the draft itself
    /// to the recipients it lists, and files the copy in Sent Items.
    pub(super) async fn send_saved(&self, draft: &str) -> Result<String, BackendError> {
        let held = self
            .client()
            .get_meta(&[draft.to_string()])
            .await
            .map_err(backend)?
            .into_iter()
            .next()
            .ok_or(BackendError::NotFound)?;
        let message_id = held
            .internet_message_id
            .map(|m| m.trim().trim_matches(['<', '>']).to_string())
            .unwrap_or_else(|| draft.to_string());
        match self.client().send_item(draft).await {
            Ok(()) => Ok(message_id),
            Err(err) if gone(&err) => Err(BackendError::NotFound),
            Err(err) => Err(backend(err)),
        }
    }

    pub(super) async fn drop_draft(&self, draft: &str) -> Result<(), BackendError> {
        match self.client().delete_draft(draft).await {
            Ok(()) => Ok(()),
            Err(err) if gone(&err) => Ok(()),
            Err(err) => Err(backend(err)),
        }
    }

    pub(super) async fn drafts(&self) -> Result<Vec<DraftRef>, BackendError> {
        self.synced().await?;
        let Some(drafts) = self.known().roles.get(&Role::Drafts).cloned() else {
            return Ok(Vec::new());
        };
        let page = self
            .client()
            .list(&Listing {
                folder: &drafts,
                since: None,
                unread: false,
                query: None,
                offset: 0,
                max: 100,
            })
            .await
            .map_err(backend)?;
        Ok(page
            .ids
            .into_iter()
            .map(|id| DraftRef {
                draft_id: id.clone(),
                message_id: id,
            })
            .collect())
    }
}
