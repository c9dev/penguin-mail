//! Opening a draft from Drafts, and giving back one that was called back
//! from the server's hold and closed as it opened.

use mailrs_client::drafts::editing::{self, Ask};
use mailrs_domain::Role;
use mailrs_domain::translate::gettext;
use mailrs_sync::outbox::Reheld;

use crate::compose::{Answer, DraftData, EditedDraft, accounts, with_outgoing};
use crate::listing::ThreadKey;
use crate::{FfiError, PenguinMail};

impl PenguinMail {
    /// Makes the composer of `draft` read-only under `notice`, and have it
    /// opened from the Send Later row `row`, as a draft called back from
    /// the server would be. The demo has no server that holds messages.
    #[cfg(feature = "fake")]
    pub async fn pretend_reopened(
        &self,
        draft: DraftData,
        notice: Option<String>,
        row: Option<i64>,
    ) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned.composing.pretend_reopened(&draft, notice, row)?;
                Ok(())
            })
        })
        .await?
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The draft of the conversation `key` in a composer, as it was
    /// written, Bcc and all. A message the server still holds for its hour
    /// is called back first, or opens read-only under its notice. A draft
    /// another composer has opens no second one.
    pub async fn edit_draft(&self, key: ThreadKey) -> Result<EditedDraft, FfiError> {
        self.run(move |owned| -> Answer<EditedDraft> {
            Box::pin(async move {
                let (account, thread) = (key.account, key.thread_id.clone());
                let messages = owned
                    .core
                    .read(move |c| mailrs_store::messages::thread_messages(c, account, &thread))
                    .await
                    .map_err(|err| FfiError::failed(err.to_string()))?;
                let in_draft = |m: &&mailrs_domain::MessageMeta| m.in_role(Role::Drafts);
                let message = key
                    .message_id
                    .as_deref()
                    .and_then(|id| messages.iter().filter(in_draft).find(|m| m.id == id))
                    .or_else(|| messages.iter().rev().find(in_draft))
                    .cloned()
                    .ok_or_else(|| FfiError::Failed {
                        reason: gettext("This conversation has no draft."),
                    })?;
                let asked = owned
                    .composing
                    .editing
                    .ask(editing::key(account, &message.id));
                let claim = match asked {
                    Ask::Free(claim) => claim,
                    Ask::Open(composer) => {
                        return Ok(EditedDraft::Open {
                            composer: composer.id,
                        });
                    }
                    Ask::Loading => return Ok(EditedDraft::Loading),
                };
                let settings = owned.settings.settings();
                let known = accounts(&owned, &settings).await?;
                let blank = with_outgoing(&owned.core, &*owned.settings, &settings, &known, |o| {
                    o.blank(account)
                });
                let reopened = mailrs_client::drafts::reopen(
                    &owned.core,
                    blank,
                    &key.thread_id,
                    messages.len() > 1,
                    &message,
                )
                .await;
                match reopened {
                    Ok(reopening) => {
                        if reopening.scheduled_changed {
                            crate::queued::changed(&owned);
                        }
                        Ok(EditedDraft::Opened {
                            draft: owned.composing.open_reopened(reopening, claim),
                        })
                    }
                    Err(refused) => {
                        if refused.scheduled_changed {
                            crate::queued::changed(&owned);
                        }
                        Err(FfiError::Failed {
                            reason: refused.words,
                        })
                    }
                }
            })
        })
        .await?
    }

    /// The writer closed a reopened draft as it opened. A message called
    /// back from the server goes back for its hour; its words, when the
    /// server would not take it, say it goes from this computer instead.
    /// Nothing for a draft that was never held.
    pub async fn hold_unchanged(&self, draft: DraftData) -> Result<Option<String>, FfiError> {
        self.run(move |owned| -> Answer<Option<String>> {
            Box::pin(async move {
                let Some(id) = owned.composing.take_reopened(&draft) else {
                    return Ok(None);
                };
                let outbox = owned.core.outbox();
                let reheld = owned
                    .core
                    .call(async move { outbox.hold_unchanged(id).await })
                    .await;
                crate::queued::changed(&owned);
                Ok(match reheld {
                    Ok(Reheld::Held) => None,
                    _ => Some(gettext(
                        "The server would not take this message back, so Penguin Mail sends it at its hour while it runs.",
                    )),
                })
            })
        })
        .await?
    }
}
