//! The change feed: each synced folder's EWS sync state, as JSON in the
//! account's sync state. A changed item becomes a gain of every place and
//! mark it has and a loss of every mark it lacks. EWS reports a read change
//! on its own, without the item. A move is a deletion in one folder and a
//! new item, with a new id, in the other.

use std::collections::BTreeMap;

use mailrs_domain::mailbox::keyword::{FLAGGED, SEEN};
use mailrs_domain::{Membership, Role};
use mailrs_ews::{ItemChange, Message};
use serde::{Deserialize, Serialize};

use super::{Ews, backend};
use crate::BackendError;
use crate::services::{Changes, RemoteChange, SyncState};

/// Items a page asks for, and pages one look reads from one folder. A
/// folder with more waits for the next look, from the state it reached.
const PAGE: u16 = 256;
const PAGES_PER_LOOK: usize = 20;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct EwsState {
    /// A folder's id to its EWS sync state.
    #[serde(default)]
    folders: BTreeMap<String, String>,
    /// A folder's id to (messages, unread) as the last listing counted.
    #[serde(default)]
    counts: BTreeMap<String, (u64, u64)>,
}

impl EwsState {
    fn read(state: &SyncState) -> Result<EwsState, BackendError> {
        serde_json::from_str(state.as_str()).map_err(|_| BackendError::StateLost)
    }

    fn written(&self) -> SyncState {
        SyncState::new(serde_json::to_string(self).unwrap_or_default())
    }
}

fn id_of(message: &Message) -> Option<&str> {
    message.item_id.as_ref().map(|i| i.id.as_str())
}

pub(super) fn is_flagged(message: &Message) -> bool {
    message
        .flag
        .as_ref()
        .and_then(|f| f.flag_status.as_ref())
        .is_some_and(|s| *s == mailrs_ews::FlagStatus::Flagged)
}

/// The message as it stands: the gain of what it has and the loss of what
/// it lacks.
fn restated(message: &Message, folder: &str) -> Vec<RemoteChange> {
    let Some(id) = id_of(message) else {
        return Vec::new();
    };
    let mut gained = vec![Membership::Mailbox(folder.to_string())];
    let mut lost = Vec::new();
    let mut mark = |on: bool, keyword: &str| match on {
        true => gained.push(Membership::Keyword(keyword.into())),
        false => lost.push(Membership::Keyword(keyword.into())),
    };
    mark(message.is_read == Some(true), SEEN);
    mark(is_flagged(message), FLAGGED);
    let mut changes = vec![RemoteChange::Gained {
        id: id.to_string(),
        thread_id: id.to_string(),
        memberships: gained,
    }];
    if !lost.is_empty() {
        changes.push(RemoteChange::Lost {
            id: id.to_string(),
            memberships: lost,
        });
    }
    changes
}

fn change_of(change: ItemChange, folder: &str) -> Vec<RemoteChange> {
    match change {
        ItemChange::Created(m) | ItemChange::Updated(m) => restated(&m, folder),
        ItemChange::Deleted(id) => vec![RemoteChange::Deleted { id }],
        ItemChange::ReadChanged { id, is_read } => {
            let memberships = vec![Membership::Keyword(SEEN.into())];
            vec![match is_read {
                true => RemoteChange::Refresh { id, memberships },
                false => RemoteChange::Lost { id, memberships },
            }]
        }
    }
}

impl Ews {
    pub(super) async fn feed(&self, since: Option<&SyncState>) -> Result<Changes, BackendError> {
        let state = since.map(EwsState::read).transpose()?;
        if let Some(state) = &state {
            let listed = self.known().listed;
            if !listed {
                // After a restart the saved counts are what the first
                // listing compares with, so mail a rule filed while the app
                // was closed still arrives.
                let mut known = self.known();
                for (id, (total, unread)) in &state.counts {
                    known.totals.insert(id.clone(), *total);
                    known.unreads.insert(id.clone(), *unread);
                }
            } else if self.relist_due()
                && let Err(err) = self.list_mailboxes().await
            {
                tracing::warn!(%err, "listing the folders failed; using the last listing");
            }
        }
        let synced = self.synced().await?;
        let Some(mut state) = state else {
            return self.feed_start(synced).await;
        };
        let inbox = self.known().roles.get(&Role::Inbox).cloned();
        let (due, slow, requested) = self.due(synced);
        let mut changes = Vec::new();
        let mut read_to_the_end = Vec::new();
        for folder in due {
            match self.read_folder(&folder, state.folders.get(&folder)).await {
                Ok((got, next, done)) => {
                    changes.extend(got);
                    state.folders.insert(folder.clone(), next);
                    if done {
                        read_to_the_end.push(folder);
                    }
                }
                // A folder deleted elsewhere: stop following it and list the
                // folders again, so the store drops it.
                Err(BackendError::NotFound) if Some(&folder) != inbox.as_ref() => {
                    tracing::warn!("a synced folder is gone; no longer following it");
                    state.folders.remove(&folder);
                    {
                        let mut known = self.known();
                        known.followed.remove(&folder);
                        known.moved.remove(&folder);
                    }
                    self.list_mailboxes().await?;
                }
                Err(err) => return Err(err),
            }
        }
        if slow {
            self.slow_poll_done(requested);
        }
        // A folder marked by its counts is read once; a later change to
        // them marks it again.
        self.known().moved.retain(|f| !read_to_the_end.contains(f));
        state.counts = self.counts();
        Ok(Changes {
            changes,
            state: state.written(),
        })
    }

    fn counts(&self) -> BTreeMap<String, (u64, u64)> {
        let known = self.known();
        known
            .totals
            .iter()
            .map(|(id, total)| {
                (
                    id.clone(),
                    (*total, known.unreads.get(id).copied().unwrap_or(0)),
                )
            })
            .collect()
    }

    /// The first look: each folder's state at its end, with no changes. The
    /// window listing brings the mail in.
    async fn feed_start(&self, synced: Vec<String>) -> Result<Changes, BackendError> {
        let mut state = EwsState {
            counts: self.counts(),
            ..EwsState::default()
        };
        for folder in synced {
            let at = self.state_at_end(&folder).await?;
            state.folders.insert(folder, at);
        }
        Ok(Changes {
            changes: Vec::new(),
            state: state.written(),
        })
    }

    /// A folder's sync state at its end, read with the bare shape: only the
    /// state matters, not the history.
    async fn state_at_end(&self, folder: &str) -> Result<String, BackendError> {
        // shortcut: a very large folder takes many calls on the first
        // look; page by date if reports say it is too slow.
        let mut at: Option<String> = None;
        loop {
            let page = self
                .client()
                .sync_folder_items(folder, at.as_deref(), 512, true)
                .await
                .map_err(backend)?;
            at = Some(page.state);
            if page.done {
                return Ok(at.unwrap_or_default());
            }
        }
    }

    /// A folder with no usable state, new to the feed or dropped by the
    /// server: its state at the end, and the window's mail as gains. A read
    /// of the whole history would ignore the window.
    async fn resync_folder(
        &self,
        folder: &str,
    ) -> Result<(Vec<RemoteChange>, String, bool), BackendError> {
        let state = self.state_at_end(folder).await?;
        let ids = match self
            .ids_in(Some(self.settings.window_days), Some(folder.into()))
            .await
        {
            Ok(ids) => ids,
            // shortcut: a window too large to list whole brings in nothing
            // here, as the sweep of a relist cannot run; narrow the window.
            Err(BackendError::Unsupported) => {
                tracing::warn!("the window is too large to list; no mail brought in");
                Vec::new()
            }
            Err(err) => return Err(err),
        };
        let changes = ids
            .into_iter()
            .map(|r| RemoteChange::Gained {
                id: r.id,
                thread_id: r.thread_id,
                memberships: vec![Membership::Mailbox(folder.to_string())],
            })
            .collect();
        Ok((changes, state, true))
    }

    /// Up to a look's pages of one folder: the changes, the state to keep,
    /// and whether the folder is read to its end. A folder with no state,
    /// or one the server no longer knows, is synced again from its window.
    async fn read_folder(
        &self,
        folder: &str,
        start: Option<&String>,
    ) -> Result<(Vec<RemoteChange>, String, bool), BackendError> {
        let Some(start) = start else {
            return self.resync_folder(folder).await;
        };
        let mut at = Some(start.clone());
        let mut changes = Vec::new();
        let mut pages = 0;
        loop {
            match self
                .client()
                .sync_folder_items(folder, at.as_deref(), PAGE, false)
                .await
                .map_err(backend)
            {
                Ok(page) => {
                    changes.extend(
                        page.changes
                            .into_iter()
                            .flat_map(|change| change_of(change, folder)),
                    );
                    at = Some(page.state);
                    pages += 1;
                    if page.done || pages == PAGES_PER_LOOK {
                        return Ok((changes, at.unwrap_or_default(), page.done));
                    }
                }
                Err(BackendError::StateLost) => {
                    tracing::info!("the server dropped a folder's sync state; syncing it again");
                    return self.resync_folder(folder).await;
                }
                Err(err) => return Err(err),
            }
        }
    }
}
