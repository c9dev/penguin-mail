//! Which folder or label the mail of a row is in, for the lists that mix
//! them. The store gives each row the ids alone; the names are looked up
//! here, in a table built once for each account whenever its labels
//! change, so an account with hundreds of folders is read once and not for
//! every row.

use std::collections::HashMap;

use mailrs_domain::{AccountId, Folder, Label, LabelKind, Role, ThreadSummary};
use mailrs_sync::mailbox::{Standard, folder_icon, folder_name};

/// One folder a row names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub icon: &'static str,
    /// Its own name, after its parent's when the account has two by that
    /// name.
    pub name: String,
    /// Its own name alone, for a compact row.
    pub leaf: String,
    /// Every folder down to it.
    pub path: String,
    rank: Rank,
}

impl Place {
    /// The Inbox or a folder mail is filed in. Mail in the Trash is not all
    /// of a conversation that a list without the Trash still shows.
    fn is_home(&self) -> bool {
        matches!(self.rank, Rank::Inbox | Rank::Filed)
    }
}

/// How a place stands among the others of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rank {
    Inbox,
    Filed,
    /// The Trash and Junk.
    Bin,
    /// Sent and Drafts, which give way to the Inbox and to folders.
    Written,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Account {
    by_id: HashMap<String, Place>,
    /// The account files mail under labels. Its Archive is the mail that
    /// sits in none of the Inbox, Sent, Drafts, Junk or Trash, with no
    /// mailbox of its own to name it.
    labels: bool,
}

/// Every account's folders by id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Folders(HashMap<AccountId, Account>);

/// The most folders a row names; it counts the rest.
pub const NAMED: usize = 2;

impl Folders {
    /// Builds the table from each account's labels, and whether it files
    /// mail under labels rather than in folders.
    pub fn new<'a>(accounts: impl IntoIterator<Item = (AccountId, &'a [Label], bool)>) -> Folders {
        Folders(
            accounts
                .into_iter()
                .map(|(id, listed, labels)| (id, account(listed, labels)))
                .collect(),
        )
    }

    /// The folders `thread`'s row names: the Inbox first, then by name.
    /// None for mail waiting to go out, and none when nothing is known.
    pub fn of(&self, thread: &ThreadSummary) -> Vec<Place> {
        let waiting = thread.scheduled
            || thread.held
            || mailrs_sync::mailbox::outbox_id(&thread.id).is_some();
        let Some(account) = self.0.get(&thread.account_id).filter(|_| !waiting) else {
            return Vec::new();
        };
        let mut places: Vec<Place> = thread
            .mailboxes
            .iter()
            .filter_map(|id| account.by_id.get(id))
            .cloned()
            .collect();
        // One message in the Trash is in the Trash, whatever it was filed
        // under before. A conversation's list is settled by the store.
        if thread.message_id.is_some() && places.iter().any(|p| p.rank == Rank::Bin) {
            places.retain(|p| p.rank == Rank::Bin);
        }
        // The empty id: see `ThreadSummary::mailboxes`.
        let archived = account.labels
            && thread.mailboxes.iter().any(|id| id.is_empty())
            && !places.iter().any(Place::is_home);
        if archived {
            places.push(role_place(Role::Archive).expect("Archive has a name"));
        }
        if places.iter().any(Place::is_home) {
            places.retain(|p| p.rank != Rank::Written);
        }
        places.sort_by_cached_key(|p| (p.rank != Rank::Inbox, p.name.to_lowercase()));
        places.dedup_by(|a, b| a.path == b.path);
        places
    }
}

/// The place a role names, as the sidebar names it. `None` for the roles
/// that are no folder to a person.
fn role_place(role: Role) -> Option<Place> {
    let (icon, name, rank) = match role {
        Role::Inbox => (Standard::Inbox.icon(), Standard::Inbox.name(), Rank::Inbox),
        Role::Sent => (Standard::Sent.icon(), Standard::Sent.name(), Rank::Written),
        Role::Drafts => (
            Standard::Drafts.icon(),
            Standard::Drafts.name(),
            Rank::Written,
        ),
        Role::Archive => (
            folder_icon(Folder::Archive),
            folder_name(Folder::Archive),
            Rank::Filed,
        ),
        Role::Junk => (
            folder_icon(Folder::Junk),
            folder_name(Folder::Junk),
            Rank::Bin,
        ),
        Role::Trash => (
            folder_icon(Folder::Trash),
            folder_name(Folder::Trash),
            Rank::Bin,
        ),
        Role::All | Role::Important => return None,
    };
    Some(Place {
        icon,
        leaf: name.clone(),
        path: name.clone(),
        name,
        rank,
    })
}

/// A label's name with the case of a leading "Inbox" set aside, which
/// IMAP ignores there.
fn key(name: &str) -> String {
    match name.split_once('/') {
        Some((root, rest)) if root.eq_ignore_ascii_case("inbox") => format!("INBOX/{rest}"),
        None if name.eq_ignore_ascii_case("inbox") => "INBOX".to_string(),
        _ => name.to_string(),
    }
}

fn account(listed: &[Label], labels: bool) -> Account {
    // The folders a role names go by the role's name in a path too.
    let roles: HashMap<String, Place> = listed
        .iter()
        .filter_map(|l| Some((key(&l.name), role_place(l.role?)?)))
        .collect();
    let icon = match labels {
        true => "penguin-mail-tag-symbolic",
        false => "folder-symbolic",
    };
    let mut by_id = HashMap::new();
    // Each place with its parent's name, for the ones that need it.
    let mut filed: Vec<(String, Option<String>, Place)> = Vec::new();
    for label in listed {
        if let Some(place) = label.role.and_then(role_place) {
            by_id.insert(label.id.clone(), place);
            continue;
        }
        if label.role.is_some() || label.kind != LabelKind::User {
            continue;
        }
        let mut parts = Vec::new();
        let ends = label.name.match_indices('/').map(|(at, _)| at);
        let mut from = 0;
        for end in ends.chain([label.name.len()]) {
            parts.push(match roles.get(&key(&label.name[..end])) {
                Some(role) => role.name.clone(),
                None => label.name[from..end].to_string(),
            });
            from = end + 1;
        }
        let leaf = parts.pop().unwrap_or_default();
        let parent = parts.last().cloned();
        parts.push(leaf.clone());
        let place = Place {
            icon,
            name: leaf.clone(),
            leaf,
            path: parts.join(" › "),
            rank: Rank::Filed,
        };
        filed.push((label.id.clone(), parent, place));
    }
    let mut names: HashMap<String, usize> = HashMap::new();
    let others = filed.iter().map(|(_, _, place)| place);
    for place in by_id.values().chain(others) {
        *names.entry(place.leaf.to_lowercase()).or_default() += 1;
    }
    for (id, parent, mut place) in filed {
        if let Some(parent) = parent.filter(|_| names[&place.leaf.to_lowercase()] > 1) {
            place.name = format!("{parent} › {}", place.leaf);
        }
        by_id.insert(id, place);
    }
    Account { by_id, labels }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
