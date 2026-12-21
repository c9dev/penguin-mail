//! The change feed: each synced folder's delta link, as JSON in the
//! account's sync state. A delta entry is the message as it stands, so each
//! becomes a gain of every place and mark it has and a loss of every mark it
//! lacks. A move shows as a removal in one folder and an addition in
//! another under the same id; a removal with no addition beside it is
//! asked about, since the message may have moved to a folder this look did
//! not read.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use mailrs_domain::mailbox::keyword::{FLAGGED, SEEN};
use mailrs_domain::{Membership, Role, category};
use mailrs_graph::{GraphError, Message};
use serde::{Deserialize, Serialize};

use super::{GraphApi, Microsoft, backend, tag_id, window_since};
use crate::BackendError;
use crate::services::{Changes, RemoteChange, SyncState};

/// The most delta pages one look reads from one folder: a thousand
/// messages, after which the next look carries on from the link.
const PAGES_PER_LOOK: usize = 20;

/// Where each synced folder's delta stands.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct MicrosoftState {
    #[serde(default)]
    pub folders: BTreeMap<String, String>,
    /// The window, in days, the folders' rounds started over. A delta
    /// link keeps the window it began with, so a round started for 30 days
    /// never reports a change to older mail; `None` in a state from before
    /// this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<i64>,
    /// The Inbox cursor has no date filter. Older states lack this flag
    /// and need a fresh round to repair the marks of retained old mail.
    #[serde(default)]
    pub whole_inbox: bool,
    /// The unfiltered repair runs beside the old live feed, so pending
    /// removals and arrivals still reach the store while it pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_repair: Option<Left>,
    /// Each folder's total and unread count at the last listing, kept so a
    /// restart can tell which folders changed while the app was closed.
    #[serde(default)]
    pub counts: BTreeMap<String, (u64, u64)>,
}

impl MicrosoftState {
    fn read(state: &SyncState) -> Result<MicrosoftState, BackendError> {
        serde_json::from_str(state.as_str()).map_err(|_| BackendError::StateLost)
    }

    fn written(&self) -> SyncState {
        SyncState::new(serde_json::to_string(self).unwrap_or_default())
    }
}

/// Where a folder's read stopped.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) enum Left {
    /// The round ended; the next look starts a new one from here.
    Delta(String),
    /// Pages remain; the next look carries on from here.
    Next(String),
}

impl Left {
    fn link(self) -> String {
        match self {
            Left::Delta(link) | Left::Next(link) => link,
        }
    }
}

impl<G: GraphApi> Microsoft<G> {
    /// The window's start as Graph reads a time. All mail starts at the
    /// epoch, since a delta round needs a start to filter on.
    pub(super) fn window_start(&self) -> String {
        window_since(self.settings().window_days).unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
    }

    pub(super) async fn feed(&self, since: Option<&SyncState>) -> Result<Changes, BackendError> {
        let state = since.map(MicrosoftState::read).transpose()?;
        if let Some(state) = &state {
            let listed = self.known().listed;
            if !listed {
                // After a restart the saved counts are what the first
                // listing compares with, so mail a rule filed while the
                // app was closed still arrives.
                let mut known = self.known();
                for (id, (total, unread)) in &state.counts {
                    known.totals.insert(id.clone(), *total);
                    known.unreads.insert(id.clone(), *unread);
                }
            } else if self.relist_due() {
                // The folder counts say which other folders got mail. A
                // failed listing leaves the last known folders and counts,
                // so the Inbox and the role folders are still read.
                if let Err(err) = self.list_mailboxes().await {
                    tracing::warn!(%err, "listing the folders failed; using the last listing");
                }
            }
        }
        let synced = self.synced().await?;
        let Some(mut state) = state else {
            return self.feed_start(synced).await;
        };
        let inbox = self.known().roles.get(&Role::Inbox).cloned();
        let repairing = inbox.as_deref().filter(|_| !state.whole_inbox);
        let mut repair_changes = Vec::new();
        let repaired = if let Some(folder) = repairing {
            let (mut removed, mut present) = (Vec::new(), Vec::new());
            let left = self
                .read_folder(
                    folder,
                    state.inbox_repair.take().map(Left::link),
                    &mut removed,
                    &mut present,
                )
                .await?;
            repair_changes = self
                .changes_from(removed, present)
                .await?
                .into_iter()
                .map(|change| match change {
                    RemoteChange::Gained {
                        id, memberships, ..
                    } => RemoteChange::Refresh { id, memberships },
                    other => other,
                })
                .collect();
            Some(left)
        } else {
            None
        };
        // The window changed since the rounds began: they start again over
        // the window now kept, so later looks report changes to the mail it
        // newly reaches. They start before this look reads the old rounds,
        // so mail arriving meanwhile is in the old rounds' changes or the
        // new rounds' next ones. The windowed folders' old rounds are
        // read to their ends before their links go. The Inbox keeps its
        // unfiltered round.
        let days = self.settings().window_days;
        let restarted = match state.days {
            Some(began) if crate::window_reach(began) != crate::window_reach(days) => {
                tracing::info!("the window changed; starting each folder's delta again");
                let windowed = synced
                    .iter()
                    .filter(|folder| Some(*folder) != inbox.as_ref())
                    .cloned()
                    .collect();
                Some(self.feed_start(windowed).await?.state)
            }
            _ => None,
        };
        let (due, slow, requested) = match restarted {
            Some(_) => (synced, true, self.known().full_check_requested),
            None => self.due(synced),
        };
        let (mut removed, mut present) = (Vec::new(), Vec::new());
        let mut inbox_caught_up = false;
        let mut read_to_the_end = Vec::new();
        for folder in due {
            let mut start = state.folders.get(&folder).cloned();
            if repairing.is_some() && Some(&folder) == inbox.as_ref() && start.is_none() {
                inbox_caught_up = true;
                continue;
            }
            let to_the_end =
                restarted.is_some() && start.is_some() && Some(&folder) != inbox.as_ref();
            loop {
                match self
                    .read_folder(&folder, start, &mut removed, &mut present)
                    .await
                {
                    Ok(Left::Next(next)) if to_the_end => start = Some(next),
                    Ok(left) => {
                        if Some(&folder) == inbox.as_ref() {
                            inbox_caught_up = matches!(left, Left::Delta(_));
                        }
                        if matches!(left, Left::Delta(_)) {
                            read_to_the_end.push(folder.clone());
                        }
                        state.folders.insert(folder, left.link());
                        break;
                    }
                    // A folder deleted elsewhere: stop following it and
                    // list the folders again, so the store drops it.
                    Err(BackendError::NotFound) if Some(&folder) != inbox.as_ref() => {
                        tracing::warn!("a synced folder is gone; no longer following it");
                        state.folders.remove(&folder);
                        {
                            let mut known = self.known();
                            known.followed.remove(&folder);
                            known.moved.remove(&folder);
                        }
                        self.list_mailboxes().await?;
                        break;
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        if let Some(repaired) = repaired {
            match repaired {
                Left::Delta(link) if inbox_caught_up => {
                    if let Some(inbox) = &inbox {
                        state.folders.insert(inbox.clone(), link);
                    }
                    state.whole_inbox = true;
                }
                left => state.inbox_repair = Some(left),
            }
        }
        if slow {
            self.slow_poll_done(requested);
        }
        // Replay the live feed after the repair, so a newer mark or move
        // takes precedence over the snapshot on the same look.
        let mut changes = repair_changes;
        changes.extend(self.changes_from(removed, present).await?);
        // A folder marked by its counts is read once; a later change to
        // them marks it again.
        self.known().moved.retain(|f| !read_to_the_end.contains(f));
        let state = match restarted {
            Some(restarted) => {
                let mut restarted = MicrosoftState::read(&restarted)?;
                // The Inbox has no window filter. Keep its progress,
                // including a repair round that still has pages to read.
                if let Some(inbox) = inbox
                    && let Some(link) = state.folders.remove(&inbox)
                {
                    restarted.folders.insert(inbox, link);
                }
                restarted.whole_inbox = state.whole_inbox;
                restarted.inbox_repair = state.inbox_repair;
                restarted.counts = self.counts();
                restarted.written()
            }
            None => {
                state.days = Some(days);
                state.counts = self.counts();
                state.written()
            }
        };
        Ok(Changes { changes, state })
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

    /// Where every synced folder stands now, with no changes: each first
    /// round read to its end and thrown away but its link.
    async fn feed_start(&self, synced: Vec<String>) -> Result<Changes, BackendError> {
        let mut state = MicrosoftState {
            days: Some(self.settings().window_days),
            whole_inbox: true,
            counts: self.counts(),
            ..MicrosoftState::default()
        };
        for folder in synced {
            let mut link = None;
            loop {
                let (mut removed, mut present) = (Vec::new(), Vec::new());
                match self
                    .read_folder(&folder, link, &mut removed, &mut present)
                    .await?
                {
                    Left::Delta(end) => {
                        state.folders.insert(folder, end);
                        break;
                    }
                    Left::Next(next) => link = Some(next),
                }
            }
        }
        Ok(Changes {
            changes: Vec::new(),
            state: state.written(),
        })
    }

    /// Reads `folder` from `start` for at most [`PAGES_PER_LOOK`] pages.
    /// `None` starts a first round, whose window comes back as present
    /// messages: that is how a folder a person just opened brings its mail.
    async fn read_folder(
        &self,
        folder: &str,
        start: Option<String>,
        removed: &mut Vec<(String, String)>,
        present: &mut Vec<(String, Message)>,
    ) -> Result<Left, BackendError> {
        let since = self.window_start();
        let is_inbox = self
            .known()
            .roles
            .get(&Role::Inbox)
            .is_some_and(|id| id == folder);
        let received_since = (!is_inbox).then_some(since.as_str());
        let mut link = start;
        for _ in 0..PAGES_PER_LOOK {
            let page = self
                .graph()
                .message_delta(folder, link.as_deref(), received_since)
                .await
                .map_err(backend)?;
            for message in page.value {
                match message.removed.is_some() {
                    true => removed.push((folder.to_string(), message.id)),
                    false => present.push((folder.to_string(), message)),
                }
            }
            match (page.next_link, page.delta_link) {
                (Some(next), _) => link = Some(next),
                (None, Some(delta)) => return Ok(Left::Delta(delta)),
                (None, None) => return Err(BackendError::StateLost),
            }
        }
        link.map(Left::Next).ok_or(BackendError::StateLost)
    }

    async fn changes_from(
        &self,
        removed: Vec<(String, String)>,
        present: Vec<(String, Message)>,
    ) -> Result<Vec<RemoteChange>, BackendError> {
        let here: HashSet<&str> = present.iter().map(|(_, m)| m.id.as_str()).collect();
        let mut changes = Vec::new();
        let mut unpaired = Vec::new();
        for (folder, id) in removed {
            match here.contains(id.as_str()) {
                // Moved between two folders this look read.
                true => changes.push(RemoteChange::Lost {
                    id,
                    memberships: vec![Membership::Mailbox(folder)],
                }),
                false => unpaired.push((folder, id)),
            }
        }
        for (folder, message) in &present {
            changes.extend(self.restated(message, folder));
        }
        if unpaired.is_empty() {
            return Ok(changes);
        }
        let ids: Vec<String> = unpaired.iter().map(|(_, id)| id.clone()).collect();
        let answers = self.graph().messages(&ids).await.map_err(backend)?;
        for ((folder, id), answer) in unpaired.into_iter().zip(answers) {
            match answer {
                Ok(message) => {
                    let now_in = message.parent_folder_id.clone().unwrap_or_default();
                    // Still here: it left the round's window, nothing more.
                    if now_in == folder {
                        continue;
                    }
                    // Exchange Online keeps a deleted message in Recoverable
                    // Items, outside the folder tree, and still answers for
                    // it. Nothing reads that folder, so a move there is a
                    // delete. A folder made since the last listing gets its
                    // mail back once a listing names it.
                    if !self.known().names.contains_key(&now_in) {
                        changes.push(RemoteChange::Deleted { id });
                        continue;
                    }
                    changes.push(RemoteChange::Lost {
                        id,
                        memberships: vec![Membership::Mailbox(folder)],
                    });
                    changes.extend(self.restated(&message, &now_in));
                }
                Err(GraphError::NotFound) => changes.push(RemoteChange::Deleted { id }),
                // Quarantined after it was stored: it left the folder that
                // reported it and cannot be read, so the store drops it.
                Err(GraphError::AccessDenied { code }) => {
                    super::fetch::skipped(&code);
                    changes.push(RemoteChange::Deleted { id });
                }
                Err(err) => return Err(backend(err)),
            }
        }
        Ok(changes)
    }

    /// `message` as it stands in `folder`: a gain of the folder and of each
    /// mark it carries, a loss of each mark it lacks.
    fn restated(&self, message: &Message, folder: &str) -> Vec<RemoteChange> {
        let known = self.known();
        let thread_id = message
            .conversation_id
            .clone()
            .unwrap_or_else(|| message.id.clone());
        let mut gained = vec![Membership::Mailbox(folder.to_string())];
        let mut lost = Vec::new();
        let mut mark = |on: bool, membership: Membership| match on {
            true => gained.push(membership),
            false => lost.push(membership),
        };
        mark(
            message.is_read == Some(true),
            Membership::Keyword(SEEN.into()),
        );
        mark(message.is_flagged(), Membership::Keyword(FLAGGED.into()));
        mark(
            message.is_other(),
            Membership::Category(category::OTHER.into()),
        );
        let carried: BTreeSet<&str> = message
            .categories
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        for (name, id) in &known.tags {
            mark(
                carried.contains(name.as_str()),
                Membership::Mailbox(id.clone()),
            );
        }
        // A category made since the last listing: the engine sees a
        // mailbox it has not listed and lists them again.
        for name in carried.iter().filter(|n| !known.tags.contains_key(**n)) {
            gained.push(Membership::Mailbox(tag_id(name)));
        }
        let mut changes = vec![RemoteChange::Gained {
            id: message.id.clone(),
            thread_id,
            memberships: gained,
        }];
        if !lost.is_empty() {
            changes.push(RemoteChange::Lost {
                id: message.id.clone(),
                memberships: lost,
            });
        }
        changes
    }
}
