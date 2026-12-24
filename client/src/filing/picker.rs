//! The label and folder picker: which rows it lists for the mail it acts
//! on, how each is marked, what choosing one does and how typing narrows
//! the list.

use std::collections::{BTreeSet, HashSet};

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, Label, LabelKind};
use mailrs_sync::{Mailbox, TriageAction};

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
}

/// One row of the Tags picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRow {
    pub id: String,
    pub name: String,
    /// What a screen reader says: the name, and whether the mail has it.
    pub spoken: String,
    pub mark: Mark,
    /// The color of the dot beside the name.
    pub color: Option<String>,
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

/// The rows of the Tags picker for mail from `accounts`, with the tags in
/// `applied` marked, or why there is nothing to pick. Tags are an Outlook
/// account's colored categories: one goes on or comes off, and none is made
/// here, since Outlook makes them.
pub fn tags(
    accounts: &BTreeSet<AccountId>,
    labels: &dyn Fn(AccountId) -> Vec<Label>,
    applied: &HashSet<String>,
) -> Result<Vec<PickRow>, String> {
    let mut accounts = accounts.iter();
    let (Some(&account), None) = (accounts.next(), accounts.next()) else {
        return Err(gettext("Select mail from one account to tag it."));
    };
    let mut tags: Vec<Label> = labels(account)
        .into_iter()
        .filter(|l| l.kind == LabelKind::Tag)
        .collect();
    if tags.is_empty() {
        return Err(gettext("This account has no tags yet. Make one in Outlook."));
    }
    tags.sort_by_key(|l| l.name.to_lowercase());
    Ok(tags
        .into_iter()
        .map(|tag| {
            let mark = match applied.contains(&tag.id) {
                true => Mark::On,
                false => Mark::Off,
            };
            PickRow {
                spoken: label_row_name(&tag.name, mark),
                name: tag.name,
                id: tag.id,
                mark,
                color: tag.color,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_label_row_says_whether_the_mail_already_carries_it() {
        assert_eq!(label_row_name("Receipts", Mark::Off), "Receipts");
        assert_eq!(
            label_row_name("Receipts", Mark::On),
            "Receipts, on this mail"
        );
        assert_eq!(label_row_name("Work/Tax", Mark::Off), "Work › Tax");
    }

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
            which: mailrs_sync::mailbox::Standard::Inbox,
        };
        assert_eq!(
            crate::moving::move_action(&inbox, &label),
            Ok(TriageAction::Relabel {
                add: vec![mailrs_domain::MailSet::Mailbox("Label_5".into())],
                remove: vec![mailrs_domain::MailSet::Role(mailrs_domain::Role::Inbox)],
            })
        );
        // A label the mail carries already still comes off, as in the picker.
        assert_eq!(
            move_choice(Filing::Labels, 3, "Label_5", "Receipts", true),
            Press::Label(TriageAction::RemoveLabel("Label_5".into()))
        );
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
    }

    #[test]
    fn the_picker_lists_what_shows_until_a_search_reaches_the_rest() {
        let labels = [label("Lists"), label("Old/Lists 2019"), label("Receipts")];
        let hidden = BTreeSet::from(["Old/Lists 2019".to_string()]);

        let ids = |found: Vec<&Label>| found.into_iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(picked(&labels, &hidden, "")), ["Lists", "Receipts"]);
        assert_eq!(
            ids(picked(&labels, &hidden, " LISTS")),
            ["Lists", "Old/Lists 2019"]
        );
    }

    #[test]
    fn a_search_lists_a_bounded_number_of_folders() {
        let labels: Vec<Label> = (0..200).map(|n| label(&format!("Archive/{n}"))).collect();
        assert_eq!(
            picked(&labels, &BTreeSet::new(), "archive").len(),
            MOST_FOUND
        );
    }

    #[test]
    fn a_query_matches_anywhere_in_a_name_in_any_case() {
        assert!(name_matches("Work/Tax 2025", "tax"));
        assert!(name_matches("Work/Tax 2025", " WORK/t"));
        assert!(name_matches("Receipts", ""));
        assert!(!name_matches("Receipts", "work"));
    }

    #[test]
    fn a_nested_folder_is_found_by_its_parent_name() {
        let labels = [label("Work/Tax"), label("Home"), label("Workshop")];
        let found = picked(&labels, &BTreeSet::new(), "work");
        let ids: Vec<_> = found.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["Work/Tax", "Workshop"]);
    }

    #[test]
    fn the_tag_picker_lists_one_accounts_tags_by_name_and_marks_those_on_the_mail() {
        let tag = |id: &str| Label {
            kind: LabelKind::Tag,
            ..label(id)
        };
        let labels = |account: AccountId| match account {
            1 => vec![tag("Travel"), label("Folder"), tag("family")],
            _ => Vec::new(),
        };
        let applied = HashSet::from(["Travel".to_string()]);
        let rows = tags(&BTreeSet::from([1]), &labels, &applied).unwrap();
        let shown: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.mark)).collect();
        assert_eq!(shown, [("family", Mark::Off), ("Travel", Mark::On)]);
        assert_eq!(rows[1].spoken, "Travel, on this mail");
        assert_eq!(
            tags(&BTreeSet::from([1, 2]), &labels, &applied),
            Err("Select mail from one account to tag it.".to_string())
        );
        assert_eq!(
            tags(&BTreeSet::from([2]), &labels, &applied),
            Err("This account has no tags yet. Make one in Outlook.".to_string())
        );
    }
}
