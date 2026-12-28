//! The rows the sidebar lists, with their words and counts.
//!
//! [`rows`] reads the accounts, the person's settings and the unread counts
//! and answers what the sidebar shows, section by section: which rows, in
//! which order, how deep each sits, what it says out loud, and the number at
//! its end. The Mac app draws from this answer and chooses none of it.

use std::collections::HashMap;

use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_domain::{Account, AccountId, FlagColor, Folder, Label, MailSet, Provider, Role};
use mailrs_sync::mailbox::{Counts, SmartCountState, folder_icon, folder_name};
use mailrs_sync::{Mailbox, Offers};

use super::sections::{self, LAYOUT, Place, Section};
use super::tree::{label_rows, tag_rows};
use crate::format::{PALETTE, account_color_index, account_label};
use crate::settings::Settings;
use mailrs_sync::mailbox::Standard;

/// What the rows are built from.
pub struct Source<'a> {
    /// The accounts with mail and the labels the sidebar may show of each,
    /// hidden ones already left out.
    pub accounts: &'a [(Account, Vec<Label>)],
    /// Where the person put each account's labels among their siblings.
    pub positions: &'a HashMap<AccountId, HashMap<String, i64>>,
    /// What each account's server offers.
    pub offers: &'a dyn Fn(AccountId) -> Offers,
    /// The row to keep while it has no mail, which only the flag colors
    /// would otherwise lose.
    pub selected: Option<&'a Mailbox>,
}

/// The number at the end of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    /// What the badge shows: the number, or "…" or "?" while a smart
    /// mailbox counts or cannot.
    pub shown: String,
    /// What the row says out loud with it.
    pub spoken: String,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub mailbox: Mailbox,
    pub title: String,
    /// The account a favorite belongs to, shown after its title when there
    /// are several accounts; empty otherwise.
    pub account: String,
    /// What a screen reader says: the title with its count.
    pub spoken: String,
    /// 0 for the unified views, 1 for an account's mailboxes, and one more
    /// for each level of nesting.
    pub depth: u32,
    /// The icon's name in GTK's icon theme.
    pub icon: String,
    /// A label's own color, as `#rrggbb`.
    pub color: Option<String>,
    /// A group of folders holds no mail of its own and cannot be opened.
    pub selectable: bool,
    pub count: Option<Count>,
    /// What the smart mailbox's count is, in words, for its tooltip.
    pub count_help: Option<String>,
    /// Notifications for this account's Inbox are muted.
    pub muted: bool,
    /// The Outbox holds a message that failed to send.
    pub warning: bool,
}

/// An account's heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub account: AccountId,
    pub title: String,
    /// What a screen reader says, with the unread mail behind it.
    pub spoken: String,
    pub unread: i64,
    /// Open on first sight: the one account of a person who has one.
    pub expanded_by_default: bool,
    pub tooltip: String,
    /// The account's color, as a hex string: the dot beside the heading,
    /// which the rows of All Inboxes repeat.
    pub color: String,
}

/// What the sidebar shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sidebar {
    pub sections: Vec<(Section, Vec<Row>)>,
    pub accounts: Vec<(Heading, Vec<Row>)>,
}

impl Sidebar {
    /// Every mailbox the sidebar lists, so a count can be asked for each.
    pub fn mailboxes(&self) -> Vec<Mailbox> {
        self.sections
            .iter()
            .flat_map(|(_, rows)| rows)
            .chain(self.accounts.iter().flat_map(|(_, rows)| rows))
            .map(|row| row.mailbox.clone())
            .collect()
    }
}

/// What a mailbox row says out loud. The badge at its end is a bare number
/// on screen, so the name takes it in and says what it counts. A row whose
/// badge is hidden says only its name.
pub fn row_name(mailbox: &str, count: i64, unread: bool) -> String {
    if count <= 0 {
        return mailbox.to_string();
    }
    let number = count.to_string();
    let values = [("mailbox", mailbox), ("count", number.as_str())];
    match unread {
        true => fill_plural(
            "{mailbox}, {count} unread message",
            "{mailbox}, {count} unread messages",
            count as usize,
            &values,
        ),
        false => fill_plural(
            "{mailbox}, {count} message",
            "{mailbox}, {count} messages",
            count as usize,
            &values,
        ),
    }
}

/// What an account heading says out loud: the account, and the unread mail
/// behind it while the section is closed.
pub fn heading_name(account: &str, unread: i64) -> String {
    if unread <= 0 {
        return account.to_string();
    }
    let number = unread.to_string();
    fill_plural(
        "{account}, {count} unread message",
        "{account}, {count} unread messages",
        unread as usize,
        &[("account", account), ("count", number.as_str())],
    )
}

fn heading_description(account: &Account) -> String {
    match account.provider {
        Provider::Pop3 => gettext("On this computer. Show or hide this account's mailboxes"),
        _ => gettext("Show or hide this account's mailboxes"),
    }
}

/// The icon of an account's own label: a tag where labels stack, a folder
/// where mail moves between folders.
fn label_icon(offers: Offers) -> &'static str {
    if offers.labels {
        "penguin-mail-tag-symbolic"
    } else {
        "folder-symbolic"
    }
}

/// A label's color as `#rrggbb`, if it is one.
fn hex(color: &str) -> Option<String> {
    let hex = color.trim().trim_start_matches('#').to_lowercase();
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("#{hex}"))
}

/// The sidebar for `source`, the person's `settings` and the `counts`.
pub fn rows(source: &Source, settings: &Settings, counts: &Counts) -> Sidebar {
    let builder = Builder {
        source,
        settings,
        counts,
        vips: settings
            .vips
            .iter()
            .map(|(email, name)| (email.clone(), name.clone()))
            .collect(),
    };
    let mut sidebar = Sidebar::default();
    let layout = &settings.sidebar;
    if layout.visible("section:favorites", true) {
        let mut list = Vec::new();
        if let Some(favorites) = &layout.favorites {
            for favorite in favorites {
                if favorite.key == "vips" && favorite.name.is_empty() {
                    list.extend(builder.place(Place::Vips));
                } else if let Some((mailbox, name, icon)) = builder.choice(&favorite.key) {
                    let name = if favorite.name.is_empty() {
                        name
                    } else {
                        favorite.name.clone()
                    };
                    // Two accounts each have a Sent, so the row says
                    // whose it is.
                    let whose = mailbox
                        .account()
                        .filter(|_| source.accounts.len() > 1)
                        .map(account_label);
                    let mut row = builder.row(mailbox.clone(), &name, icon, 0);
                    if let Some(whose) = whose {
                        let said = format!("{name}, {}", whose.full);
                        row.spoken = builder.row(mailbox, &said, icon, 0).spoken;
                        row.account = whose.short;
                    }
                    list.push(row);
                    if favorite.key == "all:flagged" {
                        list.extend(builder.place(Place::FlagColors));
                    }
                }
            }
        } else {
            for &place in LAYOUT[0].1 {
                list.extend(builder.place(place));
            }
        }
        sidebar.sections.push((Section::Favorites, list));
    }
    if layout.visible("section:mailboxes", true) {
        let mut places: Vec<Place> = [
            Place::Unified(Standard::Inbox),
            Place::Unified(Standard::Flagged),
            Place::FollowUp,
        ]
        .into_iter()
        .chain(LAYOUT[1].1.iter().copied())
        .collect();
        places.sort_by_key(|place| layout.mailboxes.iter().position(|key| key == &place.key()));
        let mut list = Vec::new();
        for place in places {
            let by_default = !matches!(
                place,
                Place::Unified(Standard::Inbox | Standard::Flagged) | Place::FollowUp
            );
            if layout.visible(&place.key(), by_default) {
                list.extend(builder.place(place));
                if place == Place::Unified(Standard::Flagged) {
                    list.extend(builder.place(Place::FlagColors));
                }
            }
        }
        sidebar.sections.push((Section::Mailboxes, list));
    }
    if !settings.smart_mailboxes.is_empty() && layout.visible("section:smart", true) {
        let list = settings
            .smart_mailboxes
            .iter()
            .filter(|smart| layout.visible(&format!("smart:{}", smart.id), true))
            .map(|smart| {
                builder.row(
                    Mailbox::Smart(smart.clone()),
                    &smart.name,
                    "folder-saved-search-symbolic",
                    0,
                )
            })
            .collect();
        sidebar.sections.push((Section::Smart, list));
    }
    if !source.accounts.is_empty() && layout.visible("section:accounts", true) {
        for (account, labels) in source.accounts {
            if let Some(block) = builder.account(account, labels) {
                sidebar.accounts.push(block);
            }
        }
    }
    sidebar
}

struct Builder<'a> {
    source: &'a Source<'a>,
    settings: &'a Settings,
    counts: &'a Counts,
    vips: Vec<(String, String)>,
}

impl Builder<'_> {
    /// One mailbox row, with its count and the words around it.
    fn row(&self, mailbox: Mailbox, name: &str, icon: &str, depth: u32) -> Row {
        let count = self.counts.mailboxes.get(&mailbox).copied().unwrap_or(0);
        let is_drafts = mailbox.standard() == Some(Standard::Drafts)
            || matches!(
                &mailbox,
                Mailbox::Scheduled
                    | Mailbox::Outbox
                    | Mailbox::Reminders
                    | Mailbox::FollowUp
                    | Mailbox::Flag(_)
            );
        let unread = mailbox.counts_unread();
        let shown = count > 0 && (unread || is_drafts);
        let mut badge = shown.then(|| count.to_string());
        let mut help = None;
        if matches!(mailbox, Mailbox::Smart(_)) {
            let state = self.counts.smart.get(&mailbox);
            help = Some(match state {
                Some(SmartCountState::Local) => {
                    gettext("Approximate unread message count from downloaded mail")
                }
                Some(SmartCountState::Server) => gettext("Unread messages counted on the server"),
                Some(SmartCountState::Pending) => {
                    gettext("Counting unread messages on the server…")
                }
                Some(SmartCountState::Unavailable) => gettext(
                    "Unread count unavailable. The account may be offline or the server may not support these conditions.",
                ),
                None => String::new(),
            })
            .filter(|words| !words.is_empty());
            match state {
                Some(SmartCountState::Pending) => badge = Some("…".into()),
                Some(SmartCountState::Unavailable) => badge = Some("?".into()),
                _ => {}
            }
        }
        let spoken = row_name(name, if shown { count } else { 0 }, unread);
        let muted = matches!(&mailbox, Mailbox::Standard { account_id, which: Standard::Inbox }
            if self.settings.muted_inboxes.contains(account_id));
        let outbox_stuck = mailbox == Mailbox::Outbox && count > 0;
        let icon = if mailbox == Mailbox::Outbox {
            sections::outbox_icon(count).to_string()
        } else {
            icon.to_string()
        };
        Row {
            mailbox,
            title: name.to_string(),
            account: String::new(),
            spoken,
            depth,
            icon,
            color: None,
            selectable: true,
            count: badge.map(|shown| Count {
                shown,
                spoken: help.clone().unwrap_or_default(),
            }),
            count_help: help,
            muted,
            warning: outbox_stuck,
        }
    }

    /// The row, or the run of rows, one place in the layout stands for.
    fn place(&self, place: Place) -> Vec<Row> {
        match place {
            Place::Unified(which) => {
                let mut row = self.row(
                    Mailbox::Unified(which),
                    &which.unified_name(),
                    which.icon(),
                    0,
                );
                if which == Standard::Flagged {
                    // The Flagged row wears the flag colors' orange.
                    row.color = Some("#ff7800".into());
                }
                vec![row]
            }
            Place::Vips => {
                if self.vips.is_empty() {
                    return Vec::new();
                }
                let everyone = Mailbox::Vips {
                    emails: self.vips.iter().map(|(e, _)| e.clone()).collect(),
                    name: gettext("VIPs"),
                };
                let mut rows = vec![self.row(everyone, &gettext("VIPs"), "starred-symbolic", 0)];
                for (email, name) in &self.vips {
                    let person = Mailbox::Vips {
                        emails: vec![email.clone()],
                        name: name.clone(),
                    };
                    rows.push(self.row(person, name, "penguin-mail-ct-person-symbolic", 1));
                }
                rows
            }
            Place::FlagColors => {
                // One row per flag color in use, as Apple Mail shows them.
                FlagColor::ALL
                    .into_iter()
                    .map(|color| {
                        let mailbox = Mailbox::Flag(color);
                        (
                            self.row(mailbox, &color.name(), "penguin-mail-flag-symbolic", 1),
                            color,
                        )
                    })
                    .filter(|(row, _)| {
                        row.count.is_some() || self.source.selected == Some(&row.mailbox)
                    })
                    .map(|(mut row, color)| {
                        row.color = Some(flag_hex(color).into());
                        row
                    })
                    .collect()
            }
            Place::Outbox => vec![self.row(
                Mailbox::Outbox,
                &gettext("Outbox"),
                sections::outbox_icon(0),
                0,
            )],
            Place::Scheduled => vec![self.row(
                Mailbox::Scheduled,
                &gettext("Send Later"),
                "penguin-mail-outbox-symbolic",
                0,
            )],
            Place::Reminders => vec![self.row(
                Mailbox::Reminders,
                &gettext("Remind Me"),
                "alarm-symbolic",
                0,
            )],
            Place::FollowUp => vec![self.row(
                Mailbox::FollowUp,
                &gettext("Follow Up"),
                "appointment-soon-symbolic",
                0,
            )],
            Place::Folder(folder) => {
                let mailbox = Mailbox::Folder {
                    account_id: None,
                    folder,
                };
                vec![self.row(mailbox, &folder_name(folder), folder_icon(folder), 0)]
            }
        }
    }

    /// A favorite's mailbox, name and icon, when its key names one.
    fn choice(&self, key: &str) -> Option<(Mailbox, String, &'static str)> {
        for which in Standard::ALL {
            if key == format!("all:{}", which.key()) {
                return Some((Mailbox::Unified(which), which.unified_name(), which.icon()));
            }
        }
        for folder in Folder::ALL {
            if key == format!("all:{folder:?}") {
                return Some((
                    Mailbox::Folder {
                        account_id: None,
                        folder,
                    },
                    folder_name(folder),
                    folder_icon(folder),
                ));
            }
        }
        let place = match key {
            "outbox" => Some(Place::Outbox),
            "scheduled" => Some(Place::Scheduled),
            "reminders" => Some(Place::Reminders),
            "follow-up" => Some(Place::FollowUp),
            _ => None,
        };
        if let Some(place) = place {
            let row = self.place(place).into_iter().next()?;
            let icon = match place {
                Place::Outbox => "penguin-mail-outgoing-symbolic",
                Place::Scheduled => "penguin-mail-outbox-symbolic",
                Place::Reminders => "alarm-symbolic",
                _ => "appointment-soon-symbolic",
            };
            return Some((row.mailbox, row.title, icon));
        }
        if key == "vips" && !self.vips.is_empty() {
            return Some((
                Mailbox::Vips {
                    emails: self.vips.iter().map(|(email, _)| email.clone()).collect(),
                    name: gettext("VIPs"),
                },
                gettext("VIPs"),
                "starred-symbolic",
            ));
        }
        if let Some(id) = key.strip_prefix("smart:") {
            let smart = self.settings.smart_mailboxes.iter().find(|s| s.id == id)?;
            return Some((
                Mailbox::Smart(smart.clone()),
                smart.name.clone(),
                "folder-saved-search-symbolic",
            ));
        }
        for (account, labels) in self.source.accounts {
            let root = format!("account:{}", account.email.to_ascii_lowercase());
            for which in Standard::ALL {
                if key == format!("{root}:{}", which.key()) {
                    let mailbox = Mailbox::Standard {
                        account_id: account.id,
                        which,
                    };
                    return Some((mailbox, which.name(), which.icon()));
                }
            }
            for folder in Folder::ALL {
                if key == format!("{root}:{folder:?}") {
                    let mailbox = Mailbox::Folder {
                        account_id: Some(account.id),
                        folder,
                    };
                    return Some((mailbox, folder_name(folder), folder_icon(folder)));
                }
            }
            if let Some(id) = key.strip_prefix(&format!("{root}:label:"))
                && let Some(label) = labels.iter().find(|label| label.id == id)
            {
                let mailbox = Mailbox::Label {
                    account_id: account.id,
                    label_id: label.id.clone(),
                    name: label.name.replace('/', " › "),
                };
                return Some((mailbox, label.name.clone(), "folder-symbolic"));
            }
        }
        None
    }

    /// One account's block: its heading, its mailboxes and its labels.
    fn account(&self, account: &Account, labels: &[Label]) -> Option<(Heading, Vec<Row>)> {
        let layout = &self.settings.sidebar;
        let root = format!("account:{}", account.email.to_ascii_lowercase());
        if !layout.visible(&root, true) {
            return None;
        }
        let offers = (self.source.offers)(account.id);
        // The name the person gave the account, as GTK's sidebar shows
        // it. The name mail goes out under is the same person on every
        // account, so it cannot tell them apart.
        let title = self
            .settings
            .account_names
            .get(&account.email)
            .filter(|name| !name.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| account.email.clone());
        let inbox = Mailbox::Standard {
            account_id: account.id,
            which: Standard::Inbox,
        };
        let unread = self.counts.mailboxes.get(&inbox).copied().unwrap_or(0);
        let heading = Heading {
            account: account.id,
            spoken: heading_name(&title, unread),
            title,
            unread,
            expanded_by_default: self.source.accounts.len() <= 1,
            tooltip: heading_description(account),
            color: PALETTE[account_color_index(account.id) % PALETTE.len()].to_owned(),
        };
        let mut order: HashMap<String, i64> = self
            .source
            .positions
            .get(&account.id)
            .cloned()
            .unwrap_or_default();
        if let Some(ids) = layout.label_order.get(&root) {
            order = ids
                .iter()
                .enumerate()
                .map(|(position, id)| (id.clone(), position as i64))
                .collect();
        }
        let entries = label_rows(labels, &order);
        let label_rows_under = |under: Option<Role>| -> Vec<Row> {
            entries
                .iter()
                .filter(|entry| entry.under == under)
                .filter(|entry| layout.visible(&format!("{root}:label:{}", entry.label.id), true))
                .map(|entry| {
                    let label = entry.label;
                    let mailbox = Mailbox::Label {
                        account_id: account.id,
                        label_id: label.id.clone(),
                        name: label.name.replace('/', " › "),
                    };
                    let mut row = self.row(
                        mailbox,
                        entry.leaf,
                        if entry.opens {
                            label_icon(offers)
                        } else {
                            "folder-symbolic"
                        },
                        entry.depth,
                    );
                    row.selectable = entry.opens;
                    row.color = label.color.as_deref().and_then(hex);
                    row
                })
                .collect()
        };
        let mut roots: Vec<(String, Mailbox, String, &'static str, Option<Role>)> = Standard::ALL
            .into_iter()
            .map(|which| {
                let role = match which.set() {
                    MailSet::Role(role) => Some(role),
                    _ => None,
                };
                (
                    format!("{root}:{}", which.key()),
                    Mailbox::Standard {
                        account_id: account.id,
                        which,
                    },
                    which.name(),
                    which.icon(),
                    role,
                )
            })
            .chain(Folder::ALL.into_iter().map(|folder| {
                let role = match folder {
                    Folder::Archive => Role::Archive,
                    Folder::Junk => Role::Junk,
                    Folder::Trash => Role::Trash,
                    Folder::AllMail => Role::All,
                };
                (
                    format!("{root}:{folder:?}"),
                    Mailbox::Folder {
                        account_id: Some(account.id),
                        folder,
                    },
                    folder_name(folder),
                    folder_icon(folder),
                    Some(role),
                )
            }))
            .collect();
        if let Some(order) = layout.account_roots.get(&root) {
            roots.sort_by_key(|(key, ..)| order.iter().position(|item| item == key));
        }
        let mut rows = Vec::new();
        for (key, mailbox, name, icon, role) in roots {
            if layout.visible(&key, true) {
                rows.push(self.row(mailbox, &name, icon, 1));
            }
            if let Some(role) = role {
                rows.extend(label_rows_under(Some(role)));
            }
        }
        rows.extend(label_rows_under(None));
        // Tags follow the folders, flat: they cannot nest or move.
        for tag in tag_rows(labels) {
            if !layout.visible(&format!("{root}:label:{}", tag.id), true) {
                continue;
            }
            let mailbox = Mailbox::Label {
                account_id: account.id,
                label_id: tag.id.clone(),
                name: tag.name.clone(),
            };
            let mut row = self.row(mailbox, &tag.name, "penguin-mail-tag-symbolic", 1);
            row.color = tag.color.as_deref().and_then(hex);
            rows.push(row);
        }
        Some((heading, rows))
    }
}

/// The color a flag's row wears, as the GTK stylesheet paints each flag.
fn flag_hex(color: FlagColor) -> &'static str {
    match color {
        FlagColor::Red => "#e01b24",
        FlagColor::Orange => "#ff7800",
        FlagColor::Yellow => "#f5c211",
        FlagColor::Green => "#33d17a",
        FlagColor::Blue => "#3584e4",
        FlagColor::Purple => "#9141ac",
        FlagColor::Gray => "#9a9996",
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::LabelKind;

    use super::*;

    fn account(id: AccountId, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: mailrs_domain::AccountState::Ok,
            provider: Provider::default(),
            provider_name: None,
        }
    }

    fn label(id: &str, name: &str, kind: LabelKind, role: Option<Role>) -> Label {
        Label {
            role,
            account_id: 1,
            id: id.into(),
            name: name.into(),
            kind,
            color: None,
        }
    }

    fn built(settings: &Settings, counts: &Counts, accounts: &[(Account, Vec<Label>)]) -> Sidebar {
        let positions = HashMap::new();
        let everything = |_| Offers::EVERYTHING;
        rows(
            &Source {
                accounts,
                positions: &positions,
                offers: &everything,
                selected: None,
            },
            settings,
            counts,
        )
    }

    fn titles(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.title.as_str()).collect()
    }

    fn one() -> Vec<(Account, Vec<Label>)> {
        vec![(account(1, "ann@example.com"), Vec::new())]
    }

    #[test]
    fn favorites_default_to_inbox_vips_flagged_and_follow_up() {
        let mut settings = Settings::default();
        settings.vips.insert("bob@example.com".into(), "Bob".into());
        let sidebar = built(&settings, &Counts::default(), &one());
        let (section, rows) = &sidebar.sections[0];
        assert_eq!(*section, Section::Favorites);
        assert_eq!(
            titles(rows),
            ["All Inboxes", "VIPs", "Bob", "Flagged", "Follow Up"],
            "the colors under Flagged come only while one is in use"
        );
        assert_eq!(rows[2].depth, 1, "a VIP nests under VIPs");
    }

    #[test]
    fn a_favorite_says_whose_it_is_with_several_accounts() {
        let both = vec![
            (account(1, "ann@example.com"), Vec::new()),
            (account(2, "ann@fernwood.example"), Vec::new()),
        ];
        crate::format::set_account_labels(crate::format::account_labels(&[
            (1, "ann@example.com", None),
            (2, "ann@fernwood.example", None),
        ]));
        let mut settings = Settings::default();
        settings.sidebar.favorites = Some(
            ["all:inbox", "account:ann@fernwood.example:sent"]
                .map(|key| crate::settings::FavoriteMailbox {
                    key: key.into(),
                    name: String::new(),
                })
                .into(),
        );
        let rows = |accounts| {
            built(&settings, &Counts::default(), accounts).sections[0]
                .1
                .clone()
        };
        let whose = rows(&both);
        assert_eq!(whose[0].account, "", "All Inboxes is nobody's alone");
        assert_eq!(whose[1].account, "Fernwood");
        assert_eq!(whose[1].spoken, "Sent, ann@fernwood.example");
        let alone = rows(&both[1..]);
        assert_eq!(alone[1].account, "");
        assert_eq!(alone[1].spoken, "Sent");
    }

    #[test]
    fn a_hidden_unified_row_is_left_out() {
        let mut settings = Settings::default();
        settings.sidebar.hidden.push("all:sent".into());
        let sidebar = built(&settings, &Counts::default(), &one());
        let (_, rows) = &sidebar.sections[1];
        assert!(!titles(rows).contains(&"Sent"), "{:?}", titles(rows));
        assert!(titles(rows).contains(&"Drafts"));
    }

    #[test]
    fn the_mailboxes_follow_their_dragged_order() {
        let mut settings = Settings::default();
        settings.sidebar.mailboxes = vec!["all:drafts".into(), "all:sent".into()];
        let sidebar = built(&settings, &Counts::default(), &one());
        let (_, rows) = &sidebar.sections[1];
        let drafts = rows.iter().position(|r| r.title == "Drafts").unwrap();
        let sent = rows.iter().position(|r| r.title == "Sent").unwrap();
        assert!(drafts < sent, "{:?}", titles(rows));
    }

    #[test]
    fn a_child_of_inbox_nests_under_it() {
        let labels = vec![
            label("inbox", "INBOX", LabelKind::System, Some(Role::Inbox)),
            label("a", "INBOX/Receipts", LabelKind::User, None),
            label("b", "Work/Clients", LabelKind::User, None),
            label("w", "Work", LabelKind::Group, None),
        ];
        let accounts = vec![(account(1, "ann@example.com"), labels)];
        let sidebar = built(&Settings::default(), &Counts::default(), &accounts);
        let (_, rows) = &sidebar.accounts[0];
        let names = titles(rows);
        let inbox = names.iter().position(|n| *n == "Inbox").unwrap();
        assert_eq!(names[inbox + 1], "Receipts", "{names:?}");
        assert_eq!(rows[inbox + 1].depth, 2);
        let work = rows.iter().find(|r| r.title == "Work").unwrap();
        assert!(!work.selectable, "a group holds only other folders");
    }

    #[test]
    fn a_flag_color_row_shows_only_while_used() {
        let mut counts = Counts::default();
        counts.mailboxes.insert(Mailbox::Flag(FlagColor::Blue), 2);
        let mut settings = Settings::default();
        settings.sidebar.favorites = None;
        let sidebar = built(&settings, &counts, &one());
        let flagged: Vec<&str> = sidebar.sections[0]
            .1
            .iter()
            .filter(|r| matches!(r.mailbox, Mailbox::Flag(_)))
            .map(|r| r.title.as_str())
            .collect();
        assert_eq!(flagged, ["Blue"]);
    }

    #[test]
    fn a_smart_count_still_counting_says_so() {
        let smart = mailrs_domain::SmartMailbox {
            id: "s1".into(),
            name: "Receipts".into(),
            account: None,
            match_all: true,
            conditions: Vec::new(),
            unread_count: Default::default(),
            trash_sent_without_asking: false,
        };
        let mut settings = Settings::default();
        settings.smart_mailboxes.push(smart.clone());
        let mailbox = Mailbox::Smart(smart);
        let mut counts = Counts::default();
        counts.smart.insert(mailbox, SmartCountState::Pending);
        let sidebar = built(&settings, &counts, &one());
        let (section, rows) = &sidebar.sections[2];
        assert_eq!(*section, Section::Smart);
        assert_eq!(rows[0].count.as_ref().unwrap().shown, "…");
        assert!(rows[0].count_help.as_deref().unwrap().contains("Counting"));
    }

    #[test]
    fn the_heading_opens_by_default_with_one_account() {
        let sidebar = built(&Settings::default(), &Counts::default(), &one());
        assert!(sidebar.accounts[0].0.expanded_by_default);
        let two = vec![
            (account(1, "ann@example.com"), Vec::new()),
            (account(2, "bob@example.com"), Vec::new()),
        ];
        let sidebar = built(&Settings::default(), &Counts::default(), &two);
        assert!(!sidebar.accounts[0].0.expanded_by_default);
    }

    #[test]
    fn a_count_reads_out_with_its_row_and_an_empty_one_does_not() {
        let mut counts = Counts::default();
        counts
            .mailboxes
            .insert(Mailbox::Unified(Standard::Inbox), 3);
        let sidebar = built(&Settings::default(), &counts, &one());
        let inbox = &sidebar.sections[0].1[0];
        assert_eq!(inbox.count.as_ref().unwrap().shown, "3");
        assert_eq!(inbox.spoken, "All Inboxes, 3 unread messages");
        let drafts = sidebar.sections[1]
            .1
            .iter()
            .find(|r| r.title == "Drafts")
            .unwrap();
        assert!(drafts.count.is_none());
        assert_eq!(drafts.spoken, "Drafts");
    }

    #[test]
    fn a_failed_send_turns_the_outbox_to_a_warning() {
        let mut counts = Counts::default();
        counts.mailboxes.insert(Mailbox::Outbox, 2);
        let sidebar = built(&Settings::default(), &counts, &one());
        let outbox = sidebar.sections[1]
            .1
            .iter()
            .find(|r| r.mailbox == Mailbox::Outbox)
            .unwrap();
        assert!(outbox.warning);
        assert_eq!(outbox.icon, "dialog-warning-symbolic");
    }

    #[test]
    fn the_heading_is_the_name_given_to_the_account_not_the_sender_name() {
        let mut settings = Settings::default();
        let me = |email: &str| crate::compose::SendAsAddress {
            email: email.into(),
            name: Some("Anton".into()),
            default: true,
            ..Default::default()
        };
        for email in ["ann@example.com", "bob@example.com"] {
            settings.send_as.insert(email.into(), vec![me(email)]);
        }
        settings
            .account_names
            .insert("ann@example.com".into(), "CDN".into());
        let two = vec![
            (account(1, "ann@example.com"), Vec::new()),
            (account(2, "bob@example.com"), Vec::new()),
        ];
        let sidebar = built(&settings, &Counts::default(), &two);
        let titles: Vec<&str> = sidebar
            .accounts
            .iter()
            .map(|(heading, _)| heading.title.as_str())
            .collect();
        assert_eq!(titles, ["CDN", "bob@example.com"]);
    }

    #[test]
    fn each_heading_wears_its_account_color_for_the_dot() {
        let two = vec![
            (account(1, "ann@example.com"), Vec::new()),
            (account(2, "bob@example.com"), Vec::new()),
        ];
        let sidebar = built(&Settings::default(), &Counts::default(), &two);
        let colors: Vec<&str> = sidebar
            .accounts
            .iter()
            .map(|(heading, _)| heading.color.as_str())
            .collect();
        assert_eq!(colors, [PALETTE[0], PALETTE[1]]);
    }

    #[test]
    fn the_heading_says_the_unread_mail_behind_it() {
        let mut counts = Counts::default();
        counts.mailboxes.insert(
            Mailbox::Standard {
                account_id: 1,
                which: Standard::Inbox,
            },
            4,
        );
        let sidebar = built(&Settings::default(), &counts, &one());
        let heading = &sidebar.accounts[0].0;
        assert_eq!(heading.unread, 4);
        assert_eq!(heading.spoken, "ann@example.com, 4 unread messages");
    }
}
