//! Messages waiting to go out, for Swift: the card above a queued message
//! and Send Now, Edit, Delete and Cancel Send. The words are
//! `mailrs_client::queued`; the sends and the drops are the outbox's.

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use mailrs_client::queued::{self, Button};
use mailrs_domain::Target;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_sync::outbox_id;

use crate::compose::DraftData;
use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::thread::ThreadHandle;
use crate::{FfiError, PenguinMail};

/// A button of the queued card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum QueuedButtonKind {
    Edit,
    SendNow,
    Delete,
    CancelSend,
}

/// The card above a queued message.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueuedCardData {
    pub title: String,
    pub detail: String,
    pub buttons: Vec<QueuedButtonData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueuedButtonData {
    pub kind: QueuedButtonKind,
    pub title: String,
}

/// What Cancel Send did: the lines to say, and the messages the server
/// could not take, which Swift opens in composers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CancelData {
    pub lines: Vec<String>,
    pub reopen: Vec<DraftData>,
}

impl From<Button> for QueuedButtonKind {
    fn from(button: Button) -> QueuedButtonKind {
        match button {
            Button::Edit => QueuedButtonKind::Edit,
            Button::SendNow => QueuedButtonKind::SendNow,
            Button::Delete => QueuedButtonKind::Delete,
            Button::CancelSend => QueuedButtonKind::CancelSend,
        }
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// The card above the queued message on screen, or none when the
    /// conversation is no queued message.
    pub async fn queued_card(&self) -> Result<Option<QueuedCardData>, FfiError> {
        let found = self.read_open(|open| open.queued.clone()).await?;
        Ok(found.flatten().map(|unsent| {
            let card = queued::card(&unsent);
            QueuedCardData {
                title: card.title,
                detail: card.detail,
                buttons: card
                    .buttons
                    .into_iter()
                    .map(|button| QueuedButtonData {
                        kind: button.into(),
                        title: button.title(),
                    })
                    .collect(),
            }
        }))
    }
}

fn ids(keys: &[ThreadKey]) -> Vec<i64> {
    keys.iter()
        .filter_map(|key| outbox_id(&key.thread_id))
        .collect()
}

#[uniffi::export]
impl PenguinMail {
    /// Sends the waiting messages `keys` name now, rather than at the end
    /// of their wait. One line each, for toasts.
    pub async fn send_queued(&self, keys: Vec<ThreadKey>) -> Result<Vec<String>, FfiError> {
        let waiting = ids(&keys);
        self.run(move |owned| -> LocalBoxFuture<'static, Vec<String>> {
            Box::pin(async move {
                let mut lines = Vec::new();
                for id in waiting {
                    let outbox = owned.core.outbox();
                    let posted = owned
                        .core
                        .call(async move { outbox.send_one(id).await })
                        .await;
                    lines.push(queued::posted_line(&posted));
                }
                changed(&owned);
                lines
            })
        })
        .await
    }

    /// Takes the waiting message `key` names out of the outbox and gives
    /// its draft, for a composer, so the writer decides again when it goes.
    pub async fn edit_queued(&self, key: ThreadKey) -> Result<DraftData, FfiError> {
        let Some(id) = outbox_id(&key.thread_id) else {
            return Err(FfiError::failed(gettext(
                "That message is no longer waiting.",
            )));
        };
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<DraftData, FfiError>> {
                Box::pin(async move {
                    let outbox = owned.core.outbox();
                    let found = owned.core.call(async move { outbox.find(id).await }).await;
                    let Ok(Some(message)) = found else {
                        return Err(FfiError::failed(gettext(
                            "That message is no longer waiting.",
                        )));
                    };
                    if message.composer.is_empty() {
                        return Err(FfiError::failed(queued::cannot_edit_line()));
                    }
                    let Some(draft) = queued::draft_of(&message) else {
                        return Err(FfiError::failed(gettext(
                            "Penguin Mail cannot reopen this message. Send it as it is.",
                        )));
                    };
                    let outbox = owned.core.outbox();
                    if let Err(err) = owned
                        .core
                        .call(async move { outbox.take_for_edit(id).await })
                        .await
                    {
                        return Err(FfiError::failed(with_reason(
                            &gettext("Could not open it: {reason}"),
                            &err,
                            &[],
                        )));
                    }
                    changed(&owned);
                    let reply_to = draft.thread_id.clone().map(|thread_id| ThreadKey {
                        account: draft.account_id,
                        thread_id,
                        message_id: None,
                    });
                    Ok(owned.composing.open(draft, reply_to))
                })
            },
        )
        .await?
    }

    /// Drops the waiting messages `keys` name: nothing goes out and
    /// nothing is kept. Says so in a line.
    pub async fn drop_queued(&self, keys: Vec<ThreadKey>) -> Result<String, FfiError> {
        let waiting = ids(&keys);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<String, FfiError>> {
                Box::pin(async move {
                    let count = waiting.len();
                    for id in waiting {
                        let outbox = owned.core.outbox();
                        if let Err(err) = owned
                            .core
                            .call(async move { outbox.drop_one(id).await })
                            .await
                        {
                            return Err(FfiError::failed(with_reason(
                                &gettext("Could not delete: {reason}"),
                                &err,
                                &[],
                            )));
                        }
                    }
                    changed(&owned);
                    Ok(queued::dropped_line(count))
                })
            },
        )
        .await?
    }

    /// Stops the scheduled sends `keys` name. Each message ends up in the
    /// server's Drafts; one the server could not take comes back as a
    /// draft for a composer, since its bytes here are the only copy.
    pub async fn cancel_scheduled(&self, keys: Vec<ThreadKey>) -> Result<CancelData, FfiError> {
        let targets: Vec<Target> = keys
            .iter()
            .map(|key| Target {
                account_id: key.account,
                thread_id: key.thread_id.clone(),
                message_id: key.message_id.clone(),
            })
            .collect();
        self.run(move |owned| -> LocalBoxFuture<'static, Result<CancelData, FfiError>> {
            Box::pin(async move {
                let outbox = owned.core.outbox();
                let removed = owned
                    .core
                    .call(async move { outbox.cancel_scheduled(&targets).await })
                    .await;
                let cancelled = match removed {
                    Ok(cancelled) => cancelled,
                    Err(err) => {
                        return Err(FfiError::failed(with_reason(
                            &gettext("Could not cancel: {reason}"),
                            &err,
                            &[],
                        )));
                    }
                };
                let mut reopen = Vec::new();
                for message in &cancelled.unsaved {
                    let Some(draft) = queued::draft_of(message) else {
                        continue;
                    };
                    let (outbox, id) = (owned.core.outbox(), message.id);
                    if let Err(err) = owned.core.call(async move { outbox.drop_one(id).await }).await {
                        tracing::warn!(error = %err, "could not drop a cancelled message after reopening it");
                    }
                    reopen.push(owned.composing.open(draft, None));
                }
                changed(&owned);
                Ok(CancelData {
                    lines: queued::cancel_lines(&cancelled, reopen.len()),
                    reopen,
                })
            })
        })
        .await?
    }
}

/// The outbox changed: counts and the open lists read it again.
pub(crate) fn changed(owned: &Rc<Owned>) {
    owned
        .listener
        .changed(crate::events::EngineEvent::CountsStale);
    let lists: Vec<_> = owned.lists.borrow().values().cloned().collect();
    for list in lists {
        list.everything();
    }
}
