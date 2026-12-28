//! Customize Mailboxes: which rows the sidebar shows, in what order, and
//! which mailboxes are favorites. The Mac sheet shows what [`sheet`] says
//! and sends what [`apply`] turns into a change. The GTK dialog still
//! decides both for itself.

use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, Folder, Label, LabelKind, SmartMailbox};
use mailrs_sync::mailbox::{Standard, folder_name};

use crate::settings::{Change, FavoriteMailbox, Settings, SidebarLayout};
use crate::sidebar::sections::{LAYOUT, Place};

/// A mailbox a person may put among the favorites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub key: String,
    pub name: String,
    /// The account it belongs to, for a row that needs telling apart.
    pub account: Option<String>,
}

/// Every mailbox a person may put among the favorites. Account addresses
/// make the keys stable if the local account numbers change.
pub fn choices(
    accounts: &[(Account, Vec<Label>)],
    smart: &[SmartMailbox],
    vips: bool,
) -> Vec<Choice> {
    let mut found = Vec::new();
    let mut add = |key: String, name: String, account: Option<String>| {
        found.push(Choice { key, name, account });
    };
    for which in Standard::ALL {
        add(format!("all:{}", which.key()), which.unified_name(), None);
    }
    for folder in Folder::ALL {
        add(format!("all:{folder:?}"), folder_name(folder), None);
    }
    add("outbox".into(), gettext("Outbox"), None);
    add("scheduled".into(), gettext("Send Later"), None);
    add("reminders".into(), gettext("Remind Me"), None);
    add("follow-up".into(), gettext("Follow Up"), None);
    if vips {
        add("vips".into(), gettext("VIPs"), None);
    }
    for folder in smart {
        add(format!("smart:{}", folder.id), folder.name.clone(), None);
    }
    for (account, labels) in accounts {
        let root = format!("account:{}", account.email.to_ascii_lowercase());
        let of = Some(account.email.clone());
        for which in Standard::ALL {
            add(format!("{root}:{}", which.key()), which.name(), of.clone());
        }
        for folder in Folder::ALL {
            add(
                format!("{root}:{folder:?}"),
                folder_name(folder),
                of.clone(),
            );
        }
        for label in labels.iter().filter(|label| {
            matches!(
                label.kind,
                LabelKind::User | LabelKind::Group | LabelKind::Tag
            )
        }) {
            add(
                format!("{root}:label:{}", label.id),
                label.name.clone(),
                of.clone(),
            );
        }
    }
    found
}

/// One row of a group: a mailbox with its box and arrows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub title: String,
    pub shown: bool,
    pub can_up: bool,
    pub can_down: bool,
}

/// One group of rows under a heading, with its own box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub key: String,
    pub shown: bool,
    pub rows: Vec<Row>,
}

/// A favorite, as the list of favorites shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorite {
    pub key: String,
    pub title: String,
    pub account: Option<String>,
    /// The name the person gave it, or empty.
    pub name: String,
    pub can_up: bool,
    pub can_down: bool,
}

/// What the sheet shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub favorites_shown: bool,
    pub favorites: Vec<Favorite>,
    pub available: Vec<Choice>,
    pub groups: Vec<Group>,
}

/// The places the Mailboxes group lists, in the order the person set.
fn places(layout: &SidebarLayout) -> Vec<Place> {
    let mut places: Vec<Place> = [
        Place::Unified(Standard::Inbox),
        Place::Unified(Standard::Flagged),
        Place::FollowUp,
    ]
    .into_iter()
    .chain(LAYOUT[1].1.iter().copied())
    .collect();
    places.sort_by_key(|place| layout.mailboxes.iter().position(|key| key == &place.key()));
    places
}

/// Whether a place shows before the person chooses: the three that are
/// favorites already do not show a second time in Mailboxes.
fn shown_by_default(place: Place) -> bool {
    !matches!(
        place,
        Place::Unified(Standard::Inbox | Standard::Flagged) | Place::FollowUp
    )
}

fn row(key: String, title: String, shown: bool, at: usize, of: usize) -> Row {
    Row {
        key,
        title,
        shown,
        can_up: at > 0,
        can_down: at + 1 < of,
    }
}

/// What the sheet shows for `settings` and these accounts.
pub fn sheet(accounts: &[(Account, Vec<Label>)], settings: &Settings) -> Sheet {
    let layout = &settings.sidebar;
    let all = choices(
        accounts,
        &settings.smart_mailboxes,
        !settings.vips.is_empty(),
    );
    let chosen = layout.favorites();
    // A favorite with no mailbox behind it, such as VIPs before there is a
    // VIP, has no row, so the arrows skip it.
    let visible: Vec<&FavoriteMailbox> = chosen
        .iter()
        .filter(|favorite| all.iter().any(|c| c.key == favorite.key))
        .collect();
    let favorites: Vec<Favorite> = visible
        .iter()
        .enumerate()
        .filter_map(|(at, favorite)| {
            let choice = all.iter().find(|c| c.key == favorite.key)?;
            Some(Favorite {
                key: favorite.key.clone(),
                title: choice.name.clone(),
                account: choice.account.clone(),
                name: favorite.name.clone(),
                can_up: at > 0,
                can_down: at + 1 < visible.len(),
            })
        })
        .collect();
    let available = all
        .iter()
        .filter(|c| !chosen.iter().any(|f| f.key == c.key))
        .cloned()
        .collect();
    let mut groups = Vec::new();
    let places = places(layout);
    let rows = places
        .iter()
        .enumerate()
        .filter_map(|(at, place)| {
            let key = place.key();
            let choice = all.iter().find(|c| c.key == key)?;
            let shown = layout.visible(&key, shown_by_default(*place));
            Some(row(key, choice.name.clone(), shown, at, places.len()))
        })
        .collect();
    groups.push(Group {
        title: gettext("Mailboxes"),
        key: "section:mailboxes".into(),
        shown: layout.visible("section:mailboxes", true),
        rows,
    });
    if !settings.smart_mailboxes.is_empty() {
        let count = settings.smart_mailboxes.len();
        groups.push(Group {
            title: gettext("Smart Mailboxes"),
            key: "section:smart".into(),
            shown: layout.visible("section:smart", true),
            rows: settings
                .smart_mailboxes
                .iter()
                .enumerate()
                .map(|(at, smart)| {
                    let key = format!("smart:{}", smart.id);
                    let shown = layout.visible(&key, true);
                    row(key, smart.name.clone(), shown, at, count)
                })
                .collect(),
        });
    }
    let emails: Vec<&str> = accounts.iter().map(|(a, _)| a.email.as_str()).collect();
    let ordered = settings.ordered(&emails);
    groups.push(Group {
        title: gettext("Accounts"),
        key: "section:accounts".into(),
        shown: layout.visible("section:accounts", true),
        rows: ordered
            .iter()
            .enumerate()
            .map(|(at, email)| {
                let key = format!("account:{}", email.to_ascii_lowercase());
                let title = settings
                    .account_names
                    .get(*email)
                    .cloned()
                    .unwrap_or_else(|| email.to_string());
                let shown = layout.visible(&key, true);
                row(key, title, shown, at, ordered.len())
            })
            .collect(),
    });
    Sheet {
        favorites_shown: layout.visible("section:favorites", true),
        favorites,
        available,
        groups,
    }
}

/// What a person can do in the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Shows or hides a row, or a whole group by its `section:` key.
    Show(String, bool),
    /// Moves a row of the Mailboxes group.
    MoveMailbox(String, bool),
    MoveSmart(String, bool),
    MoveAccount(String, bool),
    Favorite(String),
    Unfavorite(String),
    RenameFavorite(String, String),
    MoveFavorite(String, bool),
    /// Back to the sidebar as it came.
    Restore,
}

fn step(up: bool) -> isize {
    if up { -1 } else { 1 }
}

/// The change an edit comes to, for the accounts `emails`, or none when it
/// would change nothing.
pub fn apply(
    settings: &Settings,
    accounts: &[(Account, Vec<Label>)],
    edit: Edit,
) -> Option<Change> {
    let emails: Vec<String> = accounts.iter().map(|(a, _)| a.email.clone()).collect();
    let all = choices(
        accounts,
        &settings.smart_mailboxes,
        !settings.vips.is_empty(),
    );
    let mut layout = settings.sidebar.clone();
    match edit {
        Edit::Show(key, shown) => {
            layout.hidden.retain(|item| item != &key);
            layout.shown.retain(|item| item != &key);
            match shown {
                true => layout.shown.push(key),
                false => layout.hidden.push(key),
            }
        }
        Edit::MoveMailbox(key, up) => {
            let defaults: Vec<String> = places(&layout).iter().map(|p| p.key()).collect();
            let mut ordered = defaults.clone();
            let at = ordered.iter().position(|k| *k == key)?;
            let to = at.checked_add_signed(step(up))?;
            if to >= ordered.len() {
                return None;
            }
            ordered.swap(at, to);
            layout.mailboxes = ordered;
        }
        Edit::MoveSmart(id, up) => {
            return Some(Change::MoveSmartMailbox { id, step: step(up) });
        }
        Edit::MoveAccount(email, up) => {
            return Some(Change::MoveAccount {
                emails,
                email,
                step: step(up),
            });
        }
        Edit::Favorite(key) => {
            let mut favorites = layout.favorites();
            if favorites.iter().any(|f| f.key == key) {
                return None;
            }
            favorites.push(FavoriteMailbox {
                key,
                name: String::new(),
            });
            layout.favorites = Some(favorites);
        }
        Edit::Unfavorite(key) => {
            let mut favorites = layout.favorites();
            let before = favorites.len();
            favorites.retain(|f| f.key != key);
            if favorites.len() == before {
                return None;
            }
            layout.favorites = Some(favorites);
        }
        Edit::RenameFavorite(key, name) => {
            let mut favorites = layout.favorites();
            let found = favorites.iter_mut().find(|f| f.key == key)?;
            found.name = name.trim().to_string();
            layout.favorites = Some(favorites);
        }
        Edit::MoveFavorite(key, up) => {
            let mut favorites = layout.favorites();
            let at = favorites.iter().position(|f| f.key == key)?;
            // The neighbor is the next favorite that has a row.
            let to = if up {
                (0..at)
                    .rev()
                    .find(|i| all.iter().any(|c| c.key == favorites[*i].key))?
            } else {
                (at + 1..favorites.len())
                    .find(|i| all.iter().any(|c| c.key == favorites[*i].key))?
            };
            favorites.swap(at, to);
            layout.favorites = Some(favorites);
        }
        Edit::Restore => layout = SidebarLayout::default(),
    }
    Some(Change::Sidebar(layout))
}

/// Adds the mailbox `key` to the favorites or takes it out, for the menu
/// of a sidebar row. The mailbox stays in sight: an added one shows a
/// hidden Favorites section, and one taken out goes back to Mailboxes if
/// it showed only among the favorites, as All Inboxes does.
pub fn set_favorite(settings: &Settings, key: &str, add: bool) -> Option<Change> {
    let edit = match add {
        true => Edit::Favorite(key.into()),
        false => Edit::Unfavorite(key.into()),
    };
    let Some(Change::Sidebar(mut layout)) = apply(settings, &[], edit) else {
        return None;
    };
    // Taking All Inboxes out showed it in Mailboxes. Adding it back undoes
    // that, or it would stand in both.
    if add
        && places(&layout)
            .iter()
            .any(|place| place.key() == key && !shown_by_default(*place))
    {
        layout.shown.retain(|item| item != key);
    }
    let in_sight = match add {
        true => Some("section:favorites"),
        false => places(&layout)
            .iter()
            .any(|place| place.key() == key && !shown_by_default(*place))
            .then_some(key),
    };
    if let Some(key) = in_sight
        && !layout.visible(key, add)
    {
        layout.hidden.retain(|item| item != key);
        layout.shown.push(key.into());
    }
    Some(Change::Sidebar(layout))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings::default()
    }

    fn account(email: &str) -> (Account, Vec<Label>) {
        let account = Account {
            mail_off: false,
            id: 1,
            email: email.into(),
            state: mailrs_domain::AccountState::Ok,
            provider: Default::default(),
            provider_name: None,
        };
        (account, Vec::new())
    }

    fn changed(settings: &Settings, edit: Edit) -> Settings {
        let mut next = settings.clone();
        apply(settings, &[], edit)
            .expect("a change")
            .apply(&mut next);
        next
    }

    #[test]
    fn hiding_a_unified_row_is_kept() {
        let next = changed(&settings(), Edit::Show("all:sent".into(), false));
        let shown = sheet(&[], &next);
        let sent = shown.groups[0]
            .rows
            .iter()
            .find(|r| r.key == "all:sent")
            .unwrap();
        assert!(!sent.shown);
        let again = changed(&next, Edit::Show("all:sent".into(), true));
        assert!(
            sheet(&[], &again).groups[0]
                .rows
                .iter()
                .any(|r| r.key == "all:sent" && r.shown)
        );
    }

    #[test]
    fn a_row_in_mailboxes_moves_among_its_neighbours() {
        let first = sheet(&[], &settings()).groups[0].rows[0].key.clone();
        let second = sheet(&[], &settings()).groups[0].rows[1].key.clone();
        let next = changed(&settings(), Edit::MoveMailbox(first.clone(), false));
        let rows = &sheet(&[], &next).groups[0].rows;
        assert_eq!((&rows[0].key, &rows[1].key), (&second, &first));
        assert!(
            apply(&settings(), &[], Edit::MoveMailbox(first, true)).is_none(),
            "the first has nowhere up"
        );
    }

    #[test]
    fn a_favorite_is_added_renamed_and_moved() {
        let start = sheet(&[], &settings());
        assert!(start.favorites.iter().any(|f| f.key == "all:inbox"));
        assert!(start.available.iter().any(|c| c.key == "all:sent"));
        let added = changed(&settings(), Edit::Favorite("all:sent".into()));
        let renamed = changed(
            &added,
            Edit::RenameFavorite("all:sent".into(), " Out ".into()),
        );
        let moved = changed(&renamed, Edit::MoveFavorite("all:sent".into(), true));
        let favorites = sheet(&[], &moved).favorites;
        let at = favorites.iter().position(|f| f.key == "all:sent").unwrap();
        assert_eq!(favorites[at].name, "Out");
        assert_eq!(at, favorites.len() - 2, "it moved up one place");
        let gone = changed(&moved, Edit::Unfavorite("all:sent".into()));
        assert!(
            !sheet(&[], &gone)
                .favorites
                .iter()
                .any(|f| f.key == "all:sent")
        );
        assert!(apply(&gone, &[], Edit::Unfavorite("all:sent".into())).is_none());
    }

    #[test]
    fn a_favorite_moves_past_one_that_has_no_row() {
        // VIPs is a default favorite but has no row until there is a VIP.
        let start = sheet(&[], &settings());
        let keys: Vec<&str> = start.favorites.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["all:inbox", "all:flagged", "follow-up"]);
        assert!(
            start.favorites[1].can_up,
            "Flagged can move above nothing but Inbox"
        );
        let moved = changed(&settings(), Edit::MoveFavorite("all:flagged".into(), true));
        let keys: Vec<String> = sheet(&[], &moved)
            .favorites
            .into_iter()
            .map(|f| f.key)
            .collect();
        assert_eq!(keys, ["all:flagged", "all:inbox", "follow-up"]);
    }

    #[test]
    fn restore_defaults_brings_back_inbox_vips_flagged_and_follow_up() {
        let mut messy = settings();
        for key in ["all:inbox", "vips", "all:flagged", "follow-up"] {
            messy = changed(&messy, Edit::Unfavorite(key.into()));
        }
        assert!(sheet(&[], &messy).favorites.is_empty());
        let back = changed(&messy, Edit::Restore);
        let keys: Vec<String> = back
            .sidebar
            .favorites()
            .into_iter()
            .map(|f| f.key)
            .collect();
        assert_eq!(keys, ["all:inbox", "vips", "all:flagged", "follow-up"]);
    }

    #[test]
    fn smart_mailboxes_and_accounts_move_through_the_settings_changes() {
        assert_eq!(
            apply(&settings(), &[], Edit::MoveSmart("s1".into(), true)),
            Some(Change::MoveSmartMailbox {
                id: "s1".into(),
                step: -1
            })
        );
        assert_eq!(
            apply(
                &settings(),
                &[account("a@x.test")],
                Edit::MoveAccount("a@x.test".into(), false)
            ),
            Some(Change::MoveAccount {
                emails: vec!["a@x.test".into()],
                email: "a@x.test".into(),
                step: 1
            })
        );
    }

    #[test]
    fn a_favorite_from_a_menu_shows_a_hidden_favorites_section() {
        let hidden = changed(&settings(), Edit::Show("section:favorites".into(), false));
        let mut next = hidden.clone();
        set_favorite(&hidden, "all:sent", true)
            .expect("a change")
            .apply(&mut next);
        let shown = sheet(&[], &next);
        assert!(shown.favorites_shown);
        assert_eq!(shown.favorites.last().unwrap().key, "all:sent");
        assert!(set_favorite(&next, "all:sent", true).is_none());
    }

    #[test]
    fn a_favorite_removed_from_a_menu_stays_in_the_sidebar() {
        let mut next = settings();
        set_favorite(&settings(), "all:flagged", false)
            .expect("a change")
            .apply(&mut next);
        let shown = sheet(&[], &next);
        assert!(shown.favorites.iter().all(|f| f.key != "all:flagged"));
        let flagged = |sheet: &Sheet| {
            let rows = &sheet.groups[0].rows;
            rows.iter().find(|r| r.key == "all:flagged").unwrap().shown
        };
        assert!(flagged(&shown), "Flagged moves to Mailboxes");
        let mut again = next.clone();
        set_favorite(&next, "all:flagged", true)
            .expect("a change")
            .apply(&mut again);
        assert!(!flagged(&sheet(&[], &again)), "Flagged stands in both");
        assert!(!flagged(&sheet(&[], &settings())));
    }
}
