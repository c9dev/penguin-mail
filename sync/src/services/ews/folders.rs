//! The account's folders and their roles.

use std::collections::HashMap;

use mailrs_domain::{MailboxKind, RemoteMailbox, Role};
use mailrs_ews::{FolderChange, FolderInfo};

use super::{Ews, backend};
use crate::BackendError;

const WELL_KNOWN: [(&str, Role); 6] = [
    ("inbox", Role::Inbox),
    ("sentitems", Role::Sent),
    ("drafts", Role::Drafts),
    ("deleteditems", Role::Trash),
    ("junkemail", Role::Junk),
    ("archive", Role::Archive),
];

const MOST_FOLDERS: usize = 1000;

/// `Parent/Child` for a folder, walking up through folders the listing holds.
fn path_of(id: &str, by_id: &HashMap<&str, &FolderInfo>) -> String {
    let mut parts = Vec::new();
    let mut at = by_id.get(id);
    // A parent cycle would never end; no mailbox nests this deep.
    for _ in 0..32 {
        let Some(folder) = at else { break };
        parts.push(folder.name.as_str());
        at = folder.parent_id.as_deref().and_then(|p| by_id.get(p));
    }
    parts.reverse();
    parts.join("/")
}

impl Ews {
    pub(super) async fn list_mailboxes(&self) -> Result<Vec<RemoteMailbox>, BackendError> {
        let names: Vec<&str> = WELL_KNOWN.iter().map(|(n, _)| *n).collect();
        let found = self
            .client()
            .distinguished_all(&names)
            .await
            .map_err(backend)?;
        let roles: Vec<(Role, String)> = WELL_KNOWN
            .iter()
            .zip(found)
            .filter_map(|((_, role), id)| id.map(|id| (*role, id)))
            .collect();
        // The whole hierarchy each time: a few hundred small entries, and
        // no state to lose.
        let (changes, _) = self
            .client()
            .sync_folder_hierarchy(None)
            .await
            .map_err(backend)?;
        let mut folders: Vec<FolderInfo> = changes
            .into_iter()
            .filter_map(|c| match c {
                FolderChange::Upsert(f) => Some(f),
                FolderChange::Deleted(_) => None,
            })
            .collect();
        if folders.len() > MOST_FOLDERS {
            tracing::warn!("the mailbox has more than {MOST_FOLDERS} folders; listing the first");
            folders.truncate(MOST_FOLDERS);
        }
        let by_id: HashMap<&str, &FolderInfo> =
            folders.iter().map(|f| (f.id.as_str(), f)).collect();
        let (mut paths, mut totals, mut unreads) = (HashMap::new(), HashMap::new(), HashMap::new());
        let mut listed = Vec::new();
        for folder in &folders {
            let name = path_of(&folder.id, &by_id);
            let role = roles
                .iter()
                .find(|(_, id)| *id == folder.id)
                .map(|(r, _)| *r);
            paths.insert(folder.id.clone(), name.clone());
            totals.insert(folder.id.clone(), u64::from(folder.total));
            unreads.insert(folder.id.clone(), u64::from(folder.unread));
            listed.push(RemoteMailbox {
                id: folder.id.clone(),
                name,
                kind: if role.is_some() {
                    MailboxKind::System
                } else {
                    MailboxKind::Folder
                },
                role,
                color: None,
                hidden: false,
            });
        }
        let mut known = self.known();
        known.roles = roles.into_iter().collect();
        known.names = paths;
        // A folder whose counts differ from the last listing got mail, or
        // lost it, without this client, and so did a new folder that holds
        // mail. A first listing has nothing to compare with, so it marks
        // none.
        let compared = !known.totals.is_empty();
        for id in totals.keys() {
            let changed = match known.totals.get(id) {
                Some(t) => {
                    *t != totals[id] || known.unreads.get(id).is_some_and(|u| *u != unreads[id])
                }
                None => compared && totals[id] > 0,
            };
            if changed {
                known.moved.insert(id.clone());
            }
        }
        known.moved.retain(|id| totals.contains_key(id));
        known.totals = totals;
        known.unreads = unreads;
        known.listed = true;
        known.last_listed = Some(tokio::time::Instant::now());
        Ok(listed)
    }

    /// The folders this account keeps in step: the role folders, the ones
    /// the person follows, and the ones that got mail on the server.
    pub(super) async fn synced(&self) -> Result<Vec<String>, BackendError> {
        if !self.known().listed {
            self.list_mailboxes().await?;
        }
        let known = self.known();
        let mut synced: Vec<String> = known.roles.values().cloned().collect();
        for folder in known.followed.iter().chain(&known.moved) {
            if !synced.contains(folder) {
                synced.push(folder.clone());
            }
        }
        Ok(synced)
    }

    pub(super) async fn inbox(&self) -> Result<String, BackendError> {
        self.synced().await?;
        self.known()
            .roles
            .get(&Role::Inbox)
            .cloned()
            .ok_or(BackendError::NotFound)
    }
}
