//! Manage Folders without a window: the rows of an IMAP account's folder
//! tree, which of them take a subscription, and the one request per folder
//! that goes to the server at a time.

use std::collections::{HashMap, HashSet};

use mailrs_sync::services::imap::FolderSubscription;

/// What a row's check box can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// The person subscribes or not, and can change it.
    Toggle(bool),
    /// A role folder, which shows whatever its subscription.
    AlwaysShown,
    /// A parent that holds no mail, listed for the folders under it.
    None,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The server's name, which SUBSCRIBE takes.
    pub id: String,
    /// The full path, for a screen reader and for a search's results.
    pub path: String,
    /// What the row shows: the last part of the path in the tree, the
    /// whole path in a search, where rows lose their place in the tree.
    pub label: String,
    pub depth: usize,
    pub check: Check,
    /// Other folders sit under it, so it can open and close. Never in a
    /// search, whose rows are flat.
    pub children: bool,
    /// Its children show.
    pub expanded: bool,
}

/// The paths above `name`, nearest last: `a` and `a/b` for `a/b/c`.
fn ancestors(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(move |(at, _)| &name[..at])
}

/// The rows for `folders`: the tree, Inbox first and then by name, each
/// folder showing while every folder above it is in `expanded`; or with
/// a `query`, every folder whose path holds it, flat.
pub fn lines(folders: &[FolderSubscription], query: &str, expanded: &HashSet<String>) -> Vec<Line> {
    let names: HashSet<&str> = folders.iter().map(|f| f.name.as_str()).collect();
    let parents: HashSet<&str> = folders.iter().flat_map(|f| ancestors(&f.name)).collect();
    let mut sorted: Vec<&FolderSubscription> = folders.iter().collect();
    // By each part of the path, so a subtree stays together: as one
    // string, `a-b` would sort between `a` and `a/b`.
    sorted.sort_by_cached_key(|f| {
        let parts: Vec<String> = f.name.split('/').map(str::to_lowercase).collect();
        (!f.id.eq_ignore_ascii_case("INBOX"), parts)
    });
    let query = query.trim().to_lowercase();
    sorted
        .into_iter()
        .filter(|f| match query.is_empty() {
            true => ancestors(&f.name)
                .filter(|above| names.contains(above))
                .all(|above| expanded.contains(above)),
            false => f.name.to_lowercase().contains(&query),
        })
        .map(|f| {
            let (label, depth) = match query.is_empty() {
                true => (
                    f.name.rsplit('/').next().unwrap_or(&f.name).to_string(),
                    f.name.matches('/').count(),
                ),
                false => (f.name.clone(), 0),
            };
            let check = if f.parent_only {
                Check::None
            } else if f.always_shown {
                Check::AlwaysShown
            } else {
                Check::Toggle(f.subscribed)
            };
            let children = query.is_empty() && parents.contains(f.name.as_str());
            Line {
                id: f.id.clone(),
                path: f.name.clone(),
                label,
                depth,
                check,
                children,
                expanded: children && expanded.contains(&f.name),
            }
        })
        .collect()
}

/// The folders open when the dialog starts: every one above a folder the
/// person subscribes to, so the list opens on what they chose.
pub fn opened_for(folders: &[FolderSubscription]) -> HashSet<String> {
    folders
        .iter()
        .filter(|f| f.subscribed && !f.always_shown)
        .flat_map(|f| ancestors(&f.name).map(str::to_string))
        .collect()
}

/// Turns the subscription to `id` on or off in `folders`, as the server
/// now has it.
pub fn set(folders: &mut [FolderSubscription], id: &str, on: bool) {
    if let Some(folder) = folders.iter_mut().find(|f| f.id == id) {
        folder.subscribed = on;
    }
}

/// Subscription changes on their way to the server, one folder at a
/// time. The client spreads requests over several connections, so two
/// changes to one folder sent at once could arrive in either order: tick
/// then untick could leave the server subscribed under an unticked box.
/// Each folder has at most one request out; a change made meanwhile is
/// kept, and goes once that request ends if it still differs from what
/// the server has.
#[derive(Default)]
pub struct Sends {
    /// Each folder with a request out, and the newest change made since.
    out: HashMap<String, Option<bool>>,
}

impl Sends {
    /// The person set `id` to `on`: the value to send now, or `None`
    /// while a request for it is out, which then keeps `on` for later.
    pub fn want(&mut self, id: &str, on: bool) -> Option<bool> {
        match self.out.get_mut(id) {
            Some(next) => {
                *next = Some(on);
                None
            }
            None => {
                self.out.insert(id.to_string(), None);
                Some(on)
            }
        }
    }

    /// The request for `id` ended and the server now has `server`: the
    /// value to send next, or `None` when nothing differs and the folder
    /// is settled.
    pub fn done(&mut self, id: &str, server: bool) -> Option<bool> {
        match self.out.get_mut(id).and_then(Option::take) {
            Some(next) if next != server => Some(next),
            _ => {
                self.out.remove(id);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, subscribed: bool) -> FolderSubscription {
        FolderSubscription {
            id: name.into(),
            name: name.into(),
            subscribed,
            always_shown: false,
            parent_only: false,
        }
    }

    #[test]
    fn the_tree_puts_inbox_first_and_nests_by_path() {
        let mut sent = folder("Sent", false);
        sent.always_shown = true;
        let mut lists = folder("Lists", false);
        lists.parent_only = true;
        let folders = [
            folder("lists/zed", true),
            lists,
            folder("Lists/Rust", true),
            sent,
            folder("INBOX", true),
        ];

        let open = opened_for(&folders);
        let lines = lines(&folders, "", &open);

        let shown: Vec<_> = lines
            .iter()
            .map(|l| (l.label.as_str(), l.depth, l.check))
            .collect();
        assert_eq!(
            shown,
            [
                ("INBOX", 0, Check::Toggle(true)),
                ("Lists", 0, Check::None),
                ("Rust", 1, Check::Toggle(true)),
                ("zed", 1, Check::Toggle(true)),
                ("Sent", 0, Check::AlwaysShown),
            ]
        );
    }

    #[test]
    fn a_search_lists_matching_folders_flat_by_their_path() {
        let folders = [
            folder("Archive/2019", false),
            folder("Projects/Archive", true),
            folder("Projects/Plans", true),
        ];

        let lines = lines(&folders, "  archive ", &HashSet::new());

        let shown: Vec<_> = lines.iter().map(|l| (l.label.as_str(), l.depth)).collect();
        assert_eq!(shown, [("Archive/2019", 0), ("Projects/Archive", 0)]);
    }

    #[test]
    fn a_closed_folder_hides_its_subtree_and_a_subtree_stays_together() {
        let mut shared = folder("shared", false);
        shared.parent_only = true;
        let folders = [
            shared,
            folder("shared/lists", false),
            folder("shared/lists/dev", false),
            folder("shared/lists-old", false),
            folder("INBOX", true),
        ];

        let closed = lines(&folders, "", &HashSet::new());
        let shown: Vec<_> = closed
            .iter()
            .map(|l| (l.path.as_str(), l.children, l.expanded))
            .collect();
        assert_eq!(shown, [("INBOX", false, false), ("shared", true, false)]);

        let open = HashSet::from(["shared".to_string(), "shared/lists".to_string()]);
        let paths: Vec<_> = lines(&folders, "", &open)
            .into_iter()
            .map(|l| l.path)
            .collect();
        assert_eq!(
            paths,
            [
                "INBOX",
                "shared",
                "shared/lists",
                "shared/lists/dev",
                "shared/lists-old"
            ]
        );
    }

    #[test]
    fn the_dialog_opens_on_the_folders_subscribed_to() {
        let folders = [
            folder("a/b/c", true),
            folder("a/b", false),
            folder("a", false),
            folder("x/y", false),
        ];
        assert_eq!(
            opened_for(&folders),
            HashSet::from(["a".to_string(), "a/b".to_string()])
        );
    }

    /// Tick, then untick while the first request is still out: the
    /// untick waits for it, then goes, so the server ends unsubscribed.
    #[test]
    fn a_change_made_while_one_is_out_goes_after_it() {
        let mut sends = Sends::default();
        assert_eq!(sends.want("Old", true), Some(true));
        assert_eq!(sends.want("Old", false), None, "the first is still out");
        assert_eq!(sends.done("Old", true), Some(false));
        assert_eq!(sends.done("Old", false), None);
        assert_eq!(sends.want("Old", true), Some(true), "settled, so it sends");
    }

    #[test]
    fn changes_that_come_back_to_what_was_sent_send_nothing_more() {
        let mut sends = Sends::default();
        assert_eq!(sends.want("Old", true), Some(true));
        assert_eq!(sends.want("Old", false), None);
        assert_eq!(sends.want("Old", true), None);
        assert_eq!(sends.done("Old", true), None);
    }

    /// A refused change leaves the server as it was. A change made
    /// meanwhile that asks for that same value has nothing left to send.
    #[test]
    fn a_refused_change_settles_on_what_the_server_has() {
        let mut sends = Sends::default();
        assert_eq!(sends.want("Old", true), Some(true));
        assert_eq!(sends.want("Old", false), None);
        assert_eq!(sends.done("Old", false), None);
        assert_eq!(sends.want("Old", true), Some(true));
        assert_eq!(sends.want("Old", true), None);
        assert_eq!(
            sends.done("Old", false),
            Some(true),
            "the newest wish differs"
        );
    }

    #[test]
    fn folders_do_not_wait_for_each_other() {
        let mut sends = Sends::default();
        assert_eq!(sends.want("Old", true), Some(true));
        assert_eq!(sends.want("New", true), Some(true));
    }

    #[test]
    fn a_change_lands_on_its_folder_alone() {
        let mut folders = [folder("Old", false), folder("New", false)];
        set(&mut folders, "Old", true);
        assert!(folders[0].subscribed && !folders[1].subscribed);
    }
}
