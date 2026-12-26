//! The label and folder picker: which rows it lists for the mail it acts
//! on, how each is marked, what choosing one does and how typing narrows
//! the list. The Mac app draws all of it. The GTK popover takes its tags
//! from here and still lists labels and folders itself.

use std::collections::{BTreeSet, HashMap};

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, Folder, Label, LabelKind, MailSet, Role};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{Mailbox, Offers, TriageAction};

use crate::offered::Filing;
use crate::press::Press;

/// The most folders a search in the move picker lists. An account can
/// hold hundreds, and each is a row built as the popover opens.
pub const MOST_FOUND: usize = 50;

/// Whether the mail a row names carries its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    On,
    Off,
    /// Some of the mail carries it and some does not.
    Mixed,
}

/// One row of the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRow {
    /// The label's id, or its name when the rows go by name.
    pub id: String,
    /// The name as the row shows it: `Work › Tax` for `Work/Tax`.
    pub name: String,
    /// What a screen reader says: the name, and whether the mail has it.
    pub spoken: String,
    pub mark: Mark,
    /// A row the mail already sits in cannot take it again.
    pub enabled: bool,
    /// A tag's color, for the dot beside its name; labels and folders
    /// show none in the picker.
    pub color: Option<String>,
}

/// What choosing a row comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Move,
    Add,
    Remove,
}

/// A label's name as the picker shows it, `Work › Tax` for `Work/Tax`.
pub fn shown_name(label: &str) -> String {
    label.replace('/', " › ")
}

/// What a row of the picker says. The tick beside the name is the only
/// sign that a label is already on the mail, so the name carries it.
pub fn label_row_name(label: &str, mark: Mark) -> String {
    let shown = shown_name(label);
    match mark {
        Mark::On => fill(&gettext("{label}, on this mail"), &[("label", &shown)]),
        Mark::Mixed => fill(
            &gettext("{label}, on some of this mail"),
            &[("label", &shown)],
        ),
        Mark::Off => shown,
    }
}

/// What choosing a row does. On an account that files in folders a message
/// sits in one folder, so a row moves it there and the toast names it as
/// `name`; with labels a row puts its label on, or takes it off when
/// `applied`.
pub fn filing_choice(filing: Filing, id: &str, name: &str, applied: bool) -> Press {
    match filing {
        Filing::Folders => Press::Move {
            folder: id.to_string(),
            name: name.to_string(),
        },
        Filing::Labels if applied => Press::Label(TriageAction::RemoveLabel(id.to_string())),
        Filing::Labels => Press::Label(TriageAction::AddLabel(id.to_string())),
    }
}

/// What choosing a row does when the picker was opened as Move to: on a
/// label account a row not yet on the mail puts it there and takes the
/// mail out of the mailbox it is shown in, as a drop onto that label does.
pub fn move_choice(
    filing: Filing,
    account_id: AccountId,
    id: &str,
    name: &str,
    applied: bool,
) -> Press {
    match filing {
        Filing::Labels if !applied => Press::Drop(Mailbox::Label {
            account_id,
            label_id: id.to_string(),
            name: name.to_string(),
        }),
        _ => filing_choice(filing, id, name, applied),
    }
}

/// Whether choosing a row with `mark` removes its label, adds it or moves
/// the mail.
pub fn choice(filing: Filing, mark: Mark) -> Choice {
    match (filing, mark) {
        (Filing::Folders, _) => Choice::Move,
        (Filing::Labels, Mark::On) => Choice::Remove,
        (Filing::Labels, _) => Choice::Add,
    }
}

/// The labels the move picker lists. Without a `query`, those the sidebar
/// shows; with one, any whose name holds it, hidden or not, so a folder
/// nobody subscribes to can still take mail.
pub fn picked<'a>(labels: &'a [Label], hidden: &BTreeSet<String>, query: &str) -> Vec<&'a Label> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return labels.iter().filter(|l| !hidden.contains(&l.id)).collect();
    }
    labels
        .iter()
        .filter(|l| l.name.to_lowercase().contains(&query))
        .take(MOST_FOUND)
        .collect()
}

/// Whether a label called `name` answers a typed `query`: any part of the
/// name, in any case, so a nested label is found by its parent too.
pub fn name_matches(name: &str, query: &str) -> bool {
    name.to_lowercase().contains(&query.trim().to_lowercase())
}

/// What the picker knows of the mail it acts on.
pub struct Input<'a> {
    /// The accounts the mail belongs to.
    pub accounts: &'a [AccountId],
    /// How many conversations or messages it acts on.
    pub targets: usize,
    /// Each account's labels, system ones included.
    pub labels: &'a dyn Fn(AccountId) -> Vec<Label>,
    /// The ids of each account's labels the sidebar leaves out.
    pub hidden: &'a dyn Fn(AccountId) -> BTreeSet<String>,
    pub offers: &'a dyn Fn(AccountId) -> Offers,
    /// The mailbox the mail was picked from.
    pub from: &'a Mailbox,
    /// How many of the targets carry each label, by label id (or by
    /// lower-cased name when the mail spans accounts).
    pub carried: &'a HashMap<String, usize>,
}

/// One entry the picker can list, before a search narrows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    row: PickRow,
    hidden: bool,
}

/// The picker for one selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub filing: Filing,
    /// "Labels" or "Move to folder".
    pub title: String,
    pub placeholder: String,
    pub no_match: String,
    /// The mail spans accounts, so rows go by label name.
    pub across: bool,
    /// Why there is nothing to pick, when there is not.
    pub message: Option<String>,
    /// Whether Move to Inbox is offered, and whether it can be pressed.
    pub move_to_inbox: Option<bool>,
    /// The words of New Label or New Folder, when the picker offers one.
    pub new_item: Option<String>,
    entries: Vec<Entry>,
    /// Whether a typed search can reach labels the list leaves out.
    pub searches_all: bool,
}

fn mark_of(carried: usize, targets: usize) -> Mark {
    match carried {
        0 => Mark::Off,
        n if n >= targets => Mark::On,
        _ => Mark::Mixed,
    }
}

/// The picker for `input`. Nothing picked, or mail from several accounts
/// that cannot be filed together, leaves it with a `message` and no rows.
pub fn open(input: &Input<'_>) -> Picker {
    let mut accounts = input.accounts.to_vec();
    accounts.sort_unstable();
    accounts.dedup();
    let bare = |filing: Filing, message: Option<String>| Picker {
        filing,
        title: filing.shortcut_line(),
        placeholder: filing.find(),
        no_match: filing.no_match(),
        across: false,
        message,
        move_to_inbox: None,
        new_item: None,
        entries: Vec::new(),
        searches_all: false,
    };
    if input.targets == 0 || accounts.is_empty() {
        let filing = Filing::of(accounts.iter().map(|id| (input.offers)(*id)));
        return bare(filing, Some(filing.nothing_picked()));
    }
    let [account] = accounts.as_slice() else {
        // Mail from several accounts takes labels by name, since each
        // account has its own label behind a name.
        let filing = Filing::across(accounts.iter().map(|id| (input.offers)(*id)));
        let mut names: Vec<String> = Vec::new();
        if filing == Filing::Labels {
            for id in &accounts {
                for label in (input.labels)(*id) {
                    if label.kind == LabelKind::User
                        && !names.iter().any(|n| n.eq_ignore_ascii_case(&label.name))
                    {
                        names.push(label.name);
                    }
                }
            }
        }
        if names.is_empty() {
            return bare(filing, Some(filing.one_account_only()));
        }
        names.sort_by_key(|n| n.to_lowercase());
        let mut picker = bare(filing, None);
        picker.across = true;
        picker.entries = names
            .into_iter()
            .map(|name| {
                let mark = mark_of(
                    input
                        .carried
                        .get(&name.to_lowercase())
                        .copied()
                        .unwrap_or(0),
                    input.targets,
                );
                Entry {
                    row: PickRow {
                        spoken: label_row_name(&name, mark),
                        name: shown_name(&name),
                        id: name,
                        mark,
                        enabled: true,
                        color: None,
                    },
                    hidden: false,
                }
            })
            .collect();
        return picker;
    };
    let account = *account;
    let filing = Filing::of([(input.offers)(account)]);
    let mut labels: Vec<Label> = (input.labels)(account)
        .into_iter()
        .filter(|l| match filing {
            Filing::Labels => l.kind == LabelKind::User,
            Filing::Folders => {
                matches!(l.kind, LabelKind::User | LabelKind::System) && l.role != Some(Role::Inbox)
            }
        })
        .collect();
    labels.sort_by_key(|l| l.name.to_lowercase());
    let inbox = Mailbox::Standard {
        account_id: account,
        which: Standard::Inbox,
    };
    let mut picker = bare(filing, None);
    picker.move_to_inbox = Some(crate::moving::move_action(input.from, &inbox).is_ok());
    picker.new_item = Some(filing.new_item());
    if labels.is_empty() {
        picker.message = Some(filing.none_yet());
        return picker;
    }
    let source =
        input
            .from
            .moved_from()
            .of(account)
            .cloned()
            .or_else(|| match input.from.folder() {
                Some(Folder::Archive) => Some(MailSet::Role(Role::Archive)),
                Some(Folder::AllMail) => Some(MailSet::Role(Role::All)),
                _ => None,
            });
    let hidden = (input.hidden)(account);
    picker.searches_all = !hidden.is_empty();
    if picker.searches_all {
        picker.placeholder = gettext("Search all folders");
    }
    picker.entries = labels
        .into_iter()
        .map(|label| {
            // A message sits in one folder, so no folder shows as ticked.
            let mark = match filing {
                Filing::Labels => mark_of(
                    input.carried.get(&label.id).copied().unwrap_or(0),
                    input.targets,
                ),
                Filing::Folders => Mark::Off,
            };
            let enabled = !(filing == Filing::Folders
                && source.as_ref().is_some_and(|source| match source {
                    MailSet::Mailbox(id) => *id == label.id,
                    MailSet::Role(role) => label.role == Some(*role),
                    _ => false,
                }));
            Entry {
                hidden: hidden.contains(&label.id),
                row: PickRow {
                    spoken: label_row_name(&label.name, mark),
                    name: shown_name(&label.name),
                    id: label.id,
                    mark,
                    enabled,
                    color: None,
                },
            }
        })
        .collect();
    picker
}

/// The Tags picker for mail from `accounts`, `targets` conversations or
/// messages, of which `carried` counts those holding each tag by id. Tags
/// are an Outlook account's colored categories: one goes on or comes off,
/// and none is made here, since Outlook makes them.
pub fn tags(
    accounts: &[AccountId],
    targets: usize,
    labels: &dyn Fn(AccountId) -> Vec<Label>,
    carried: &HashMap<String, usize>,
) -> Picker {
    let mut accounts = accounts.to_vec();
    accounts.sort_unstable();
    accounts.dedup();
    let mut picker = Picker {
        filing: Filing::Labels,
        title: gettext("Tags"),
        // An account holds a handful of tags, so the picker has no search.
        placeholder: String::new(),
        no_match: Filing::Labels.no_match(),
        across: false,
        message: None,
        move_to_inbox: None,
        new_item: None,
        entries: Vec::new(),
        searches_all: false,
    };
    let [account] = accounts.as_slice() else {
        picker.message = Some(gettext("Select mail from one account to tag it."));
        return picker;
    };
    let mut tags: Vec<Label> = labels(*account)
        .into_iter()
        .filter(|l| l.kind == LabelKind::Tag)
        .collect();
    if tags.is_empty() {
        picker.message = Some(gettext("This account has no tags yet. Make one in Outlook."));
        return picker;
    }
    tags.sort_by_key(|l| l.name.to_lowercase());
    picker.entries = tags
        .into_iter()
        .map(|tag| {
            let mark = mark_of(carried.get(&tag.id).copied().unwrap_or(0), targets);
            Entry {
                hidden: false,
                row: PickRow {
                    spoken: label_row_name(&tag.name, mark),
                    name: tag.name,
                    id: tag.id,
                    mark,
                    enabled: true,
                    color: tag.color,
                },
            }
        })
        .collect();
    picker
}

impl Picker {
    /// The rows a typed `text` leaves: all the ones the sidebar shows when
    /// it is empty, else every row whose name holds it, hidden or not.
    pub fn find(&self, text: &str) -> Vec<PickRow> {
        let query = text.trim().to_lowercase();
        let named = |entry: &&Entry| {
            // Rows by name carry the plain name in `id`; the others show
            // the nested one with arrows, so the match runs on the label.
            let plain = if self.across {
                entry.row.id.clone()
            } else {
                entry.row.name.replace(" › ", "/")
            };
            name_matches(&plain, &query)
        };
        if query.is_empty() {
            return self
                .entries
                .iter()
                .filter(|e| !e.hidden)
                .map(|e| e.row.clone())
                .collect();
        }
        let found = self.entries.iter().filter(named).map(|e| e.row.clone());
        match self.across {
            true => found.collect(),
            false => found.take(MOST_FOUND).collect(),
        }
    }

    /// The row with `id`, searched or not.
    pub fn row(&self, id: &str) -> Option<&PickRow> {
        self.entries.iter().map(|e| &e.row).find(|r| r.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_to_on_a_label_account_puts_the_label_on_and_leaves_the_mailbox() {
        let label = Mailbox::Label {
            account_id: 3,
            label_id: "Label_5".into(),
            name: "Receipts".into(),
        };
        assert_eq!(
            move_choice(Filing::Labels, 3, "Label_5", "Receipts", false),
            Press::Drop(label.clone())
        );
        let inbox = Mailbox::Standard {
            account_id: 3,
            which: Standard::Inbox,
        };
        assert_eq!(
            crate::moving::move_action(&inbox, &label),
            Ok(TriageAction::Relabel {
                add: vec![MailSet::Mailbox("Label_5".into())],
                remove: vec![MailSet::Role(Role::Inbox)],
            })
        );
        // A label the mail carries already still comes off, as in the picker.
        assert_eq!(
            move_choice(Filing::Labels, 3, "Label_5", "Receipts", true),
            Press::Label(TriageAction::RemoveLabel("Label_5".into()))
        );
    }

    fn label(id: &str) -> Label {
        Label {
            role: None,
            account_id: 1,
            id: id.into(),
            name: id.into(),
            kind: LabelKind::User,
            color: None,
        }
    }

    #[test]
    fn the_tags_picker_lists_one_accounts_tags_with_their_marks_and_colors() {
        let tag = |id: &str, color: &str| Label {
            kind: LabelKind::Tag,
            color: Some(color.into()),
            ..label(id)
        };
        let held = |_: AccountId| vec![label("Work"), tag("red", "#e01b24"), tag("Blue", "#3584e4")];
        let carried = HashMap::from([("red".to_string(), 2), ("Blue".to_string(), 1)]);
        let picker = tags(&[1, 1], 2, &held, &carried);
        assert_eq!(picker.title, "Tags");
        assert_eq!(picker.message, None);
        assert!(picker.placeholder.is_empty(), "no search for a few tags");
        assert!(picker.new_item.is_none() && picker.move_to_inbox.is_none());
        let rows = picker.find("");
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Blue", "red"], "tags only, by name");
        assert_eq!(rows[0].mark, Mark::Mixed);
        assert_eq!(rows[1].mark, Mark::On);
        assert_eq!(rows[1].spoken, "red, on this mail");
        assert_eq!(rows[1].color.as_deref(), Some("#e01b24"));
        assert_eq!(choice(picker.filing, rows[1].mark), Choice::Remove);
        assert_eq!(choice(picker.filing, rows[0].mark), Choice::Add);

        let across = tags(&[1, 2], 2, &held, &carried);
        assert_eq!(across.message.as_deref(), Some("Select mail from one account to tag it."));
        assert!(across.find("").is_empty());
        let none = tags(&[1], 1, &|_| vec![label("Work")], &HashMap::new());
        assert_eq!(
            none.message.as_deref(),
            Some("This account has no tags yet. Make one in Outlook.")
        );
    }

    fn folder_label(id: &str, role: Option<Role>) -> Label {
        Label {
            role,
            kind: LabelKind::System,
            ..label(id)
        }
    }

    fn inbox() -> Mailbox {
        Mailbox::Standard {
            account_id: 1,
            which: Standard::Inbox,
        }
    }

    fn open_with(
        filing: Filing,
        labels: Vec<Label>,
        hidden: &[&str],
        from: &Mailbox,
        carried: &[(&str, usize)],
        targets: usize,
    ) -> Picker {
        let hidden: BTreeSet<String> = hidden.iter().map(|h| h.to_string()).collect();
        let carried: HashMap<String, usize> =
            carried.iter().map(|(k, n)| (k.to_string(), *n)).collect();
        let offers = move |_| Offers {
            labels: filing == Filing::Labels,
            ..Offers::EVERYTHING
        };
        open(&Input {
            accounts: &[1],
            targets,
            labels: &|_| labels.clone(),
            hidden: &|_| hidden.clone(),
            offers: &offers,
            from,
            carried: &carried,
        })
    }

    fn ids(rows: Vec<PickRow>) -> Vec<String> {
        rows.into_iter().map(|r| r.id).collect()
    }

    #[test]
    fn a_label_row_says_whether_the_mail_already_carries_it() {
        assert_eq!(label_row_name("Receipts", Mark::Off), "Receipts");
        assert_eq!(
            label_row_name("Receipts", Mark::On),
            "Receipts, on this mail"
        );
        assert_eq!(
            label_row_name("Receipts", Mark::Mixed),
            "Receipts, on some of this mail"
        );
        assert_eq!(label_row_name("Work/Tax", Mark::Off), "Work › Tax");
    }

    #[test]
    fn a_folder_row_moves_the_mail_and_a_label_row_toggles_the_label() {
        assert_eq!(
            filing_choice(Filing::Folders, "Label_5", "Receipts", false),
            Press::Move {
                folder: "Label_5".into(),
                name: "Receipts".into(),
            }
        );
        assert_eq!(
            filing_choice(Filing::Labels, "Label_5", "Receipts", false),
            Press::Label(TriageAction::AddLabel("Label_5".into()))
        );
        assert_eq!(
            filing_choice(Filing::Labels, "Label_5", "Receipts", true),
            Press::Label(TriageAction::RemoveLabel("Label_5".into()))
        );
        assert_eq!(
            choice(Filing::Labels, Mark::Mixed),
            Choice::Add,
            "a mixed row adds to the rest"
        );
        assert_eq!(choice(Filing::Labels, Mark::On), Choice::Remove);
        assert_eq!(choice(Filing::Folders, Mark::Off), Choice::Move);
    }

    #[test]
    fn the_picker_lists_what_shows_until_a_search_reaches_the_rest() {
        let labels = vec![label("Lists"), label("Old/Lists 2019"), label("Receipts")];
        let picker = open_with(
            Filing::Labels,
            labels,
            &["Old/Lists 2019"],
            &inbox(),
            &[],
            1,
        );
        assert_eq!(ids(picker.find("")), ["Lists", "Receipts"]);
        assert_eq!(ids(picker.find(" LISTS")), ["Lists", "Old/Lists 2019"]);
        assert!(picker.searches_all);
        assert_eq!(picker.placeholder, "Search all folders");
    }

    #[test]
    fn a_search_lists_a_bounded_number_of_folders() {
        let labels: Vec<Label> = (0..200).map(|n| label(&format!("Archive/{n}"))).collect();
        let picker = open_with(Filing::Labels, labels, &[], &inbox(), &[], 1);
        assert_eq!(picker.find("archive").len(), MOST_FOUND);
    }

    #[test]
    fn a_nested_folder_is_found_by_its_parent_name() {
        let labels = vec![label("Work/Tax"), label("Home"), label("Workshop")];
        let picker = open_with(Filing::Labels, labels, &[], &inbox(), &[], 1);
        assert_eq!(ids(picker.find("work")), ["Work/Tax", "Workshop"]);
        assert_eq!(picker.row("Work/Tax").unwrap().name, "Work › Tax");
    }

    #[test]
    fn the_source_folder_is_off() {
        let labels = vec![
            folder_label("INBOX", Some(Role::Inbox)),
            folder_label("Archive", Some(Role::Archive)),
            label("Receipts"),
        ];
        let from = Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Archive,
        };
        let picker = open_with(Filing::Folders, labels, &[], &from, &[], 1);
        let rows = picker.find("");
        assert_eq!(
            ids(rows.clone()),
            ["Archive", "Receipts"],
            "the Inbox has its own button"
        );
        assert!(
            !rows[0].enabled,
            "mail already in the Archive cannot move there"
        );
        assert!(rows[1].enabled);
    }

    #[test]
    fn hidden_labels_show_only_in_a_search() {
        let labels = vec![label("Seen"), label("Quiet")];
        let picker = open_with(Filing::Labels, labels, &["Quiet"], &inbox(), &[], 1);
        assert_eq!(ids(picker.find("")), ["Seen"]);
        assert_eq!(ids(picker.find("qui")), ["Quiet"]);
    }

    #[test]
    fn move_to_inbox_is_offered_out_of_the_archive() {
        let archive = Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Archive,
        };
        let from_archive = open_with(Filing::Labels, vec![label("A")], &[], &archive, &[], 1);
        assert_eq!(from_archive.move_to_inbox, Some(true));
        let from_inbox = open_with(Filing::Labels, vec![label("A")], &[], &inbox(), &[], 1);
        assert_eq!(
            from_inbox.move_to_inbox,
            Some(false),
            "it is in the Inbox already"
        );
    }

    #[test]
    fn rows_say_on_off_or_mixed_for_the_whole_selection() {
        let labels = vec![label("All"), label("None"), label("Some")];
        let picker = open_with(
            Filing::Labels,
            labels,
            &[],
            &inbox(),
            &[("All", 3), ("Some", 1)],
            3,
        );
        let marks: Vec<Mark> = picker.find("").iter().map(|r| r.mark).collect();
        assert_eq!(marks, [Mark::On, Mark::Off, Mark::Mixed]);
        let spoken = picker.row("Some").unwrap().spoken.clone();
        assert_eq!(spoken, "Some, on some of this mail");
    }

    #[test]
    fn an_account_with_no_labels_says_so_and_offers_to_make_one() {
        let picker = open_with(Filing::Labels, vec![], &[], &inbox(), &[], 1);
        assert_eq!(
            picker.message.as_deref(),
            Some("This account has no labels yet.")
        );
        assert!(picker.new_item.is_some());
    }

    #[test]
    fn nothing_selected_says_to_select_mail() {
        let picker = open(&Input {
            accounts: &[],
            targets: 0,
            labels: &|_| Vec::new(),
            hidden: &|_| BTreeSet::new(),
            offers: &|_| Offers::EVERYTHING,
            from: &inbox(),
            carried: &HashMap::new(),
        });
        assert_eq!(
            picker.message.as_deref(),
            Some("Open or select mail to label it.")
        );
        assert!(picker.find("").is_empty());
    }

    #[test]
    fn across_accounts_labels_go_by_name() {
        let labels = |id: AccountId| match id {
            1 => vec![label("Travel"), label("Receipts")],
            _ => vec![label("travel"), label("Tax")],
        };
        let carried = HashMap::from([("travel".to_string(), 2)]);
        let picker = open(&Input {
            accounts: &[1, 2],
            targets: 2,
            labels: &labels,
            hidden: &|_| BTreeSet::new(),
            offers: &|_| Offers::EVERYTHING,
            from: &inbox(),
            carried: &carried,
        });
        assert!(picker.across);
        assert_eq!(
            ids(picker.find("")),
            ["Receipts", "Tax", "Travel"],
            "each name once, any case"
        );
        assert_eq!(picker.row("Travel").unwrap().mark, Mark::On);
        assert!(picker.new_item.is_none() && picker.move_to_inbox.is_none());
    }

    #[test]
    fn folder_accounts_across_cannot_be_filed_together() {
        let folders = |_| Offers {
            labels: false,
            ..Offers::EVERYTHING
        };
        let picker = open(&Input {
            accounts: &[1, 2],
            targets: 2,
            labels: &|_| vec![label("A")],
            hidden: &|_| BTreeSet::new(),
            offers: &folders,
            from: &inbox(),
            carried: &HashMap::new(),
        });
        assert_eq!(
            picker.message.as_deref(),
            Some("Select mail from one account to move it.")
        );
    }
}
