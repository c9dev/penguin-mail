//! Smart Mailboxes: what the editor starts with, what it offers to pick
//! from, what it refuses, and the words around deleting one. The GTK dialog
//! and the Mac sheet both read this.

use mailrs_domain::smart::{Condition, Field, MailboxChoice, SmartMailbox, UnreadCount};
use mailrs_domain::translate::{fill, gettext};

/// A smart mailbox the editor starts from for a new one.
pub fn new_mailbox(token: &str) -> SmartMailbox {
    SmartMailbox {
        trash_sent_without_asking: false,
        unread_count: UnreadCount::default(),
        id: format!("smart-{token}"),
        name: String::new(),
        account: None,
        match_all: true,
        conditions: vec![Condition {
            field: Field::From,
            value: String::new(),
        }],
    }
}

/// A fresh smart mailbox with a random id.
pub fn fresh() -> SmartMailbox {
    new_mailbox(&mailrs_gmail::random_token(6))
}

/// The id a pick carries across a window boundary: the choice, as text.
pub fn pick_id(choice: &MailboxChoice) -> String {
    serde_json::to_string(choice).unwrap_or_default()
}

/// The choice a pick id stands for.
pub fn parse_pick(id: &str) -> Option<MailboxChoice> {
    serde_json::from_str(id).ok()
}

/// The value an "In mailbox" condition stores for the ticked picks.
pub fn mailbox_value(picked: &[String]) -> String {
    let chosen: Vec<MailboxChoice> = picked.iter().filter_map(|p| parse_pick(p)).collect();
    serde_json::to_string(&chosen).unwrap_or_default()
}

/// The condition a new row starts with.
pub fn new_condition() -> Condition {
    Condition {
        field: Field::Subject,
        value: String::new(),
    }
}

/// The unread-count choices with the line that explains each.
pub fn unread_modes() -> [(UnreadCount, String, String); 3] {
    [
        (
            UnreadCount::Hidden,
            gettext("Do not show"),
            gettext("No unread count beside this smart mailbox."),
        ),
        (
            UnreadCount::Local,
            gettext("Fast, approximate"),
            gettext("Counts downloaded unread messages. Older mail may be missing."),
        ),
        (
            UnreadCount::Server,
            gettext("Slow, exact"),
            gettext(
                "Counts unread messages on the server in the background. Some servers or conditions are unsupported.",
            ),
        ),
    ]
}

/// The Match choices, All first.
pub fn match_modes() -> [String; 2] {
    [
        gettext("All of the conditions"),
        gettext("Any of the conditions"),
    ]
}

/// The standard mailboxes every account offers, by the key a condition
/// stores and the name it shows.
pub fn role_mailboxes() -> Vec<(String, String)> {
    vec![
        ("role:inbox".to_string(), gettext("Inbox")),
        ("role:sent".to_string(), gettext("Sent")),
        ("role:drafts".to_string(), gettext("Drafts")),
        ("role:archive".to_string(), gettext("Archive")),
        ("role:junk".to_string(), gettext("Junk")),
        ("role:trash".to_string(), gettext("Trash")),
        ("role:all".to_string(), gettext("All Mail")),
    ]
}

/// One mailbox a condition can name, with its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub choice: MailboxChoice,
    pub title: String,
}

/// Every mailbox the editor offers: each account's standard ones, then its
/// own labels. `mailboxes` pairs an account's address with its label names.
pub fn mailbox_picks(mailboxes: &[(String, Vec<String>)]) -> Vec<Pick> {
    let roles = role_mailboxes();
    let mut picks: Vec<Pick> = Vec::new();
    for (account, folders) in mailboxes {
        for (key, title) in &roles {
            picks.push(Pick {
                choice: MailboxChoice::InAccount {
                    account: account.clone(),
                    mailbox: key.clone(),
                },
                title: title.clone(),
            });
        }
        for folder in folders {
            let choice = MailboxChoice::InAccount {
                account: account.clone(),
                mailbox: format!("label:{folder}"),
            };
            if !picks.iter().any(|known| known.choice == choice) {
                picks.push(Pick {
                    choice,
                    title: folder.clone(),
                });
            }
        }
    }
    picks
}

/// The mailbox a saved choice names that no account offers now, for a
/// choice whose account or label has gone: its own words, so it can still be
/// unticked.
pub fn leftover(choice: &MailboxChoice) -> Pick {
    let title = role_mailboxes()
        .into_iter()
        .find(|(key, _)| key == choice.mailbox())
        .map(|(_, title)| title)
        .unwrap_or_else(|| {
            choice
                .mailbox()
                .strip_prefix("label:")
                .unwrap_or(choice.mailbox())
                .to_string()
        });
    Pick {
        choice: choice.clone(),
        title,
    }
}

/// What the editor says against a mailbox it will not save, if anything.
pub fn check(mailbox: &SmartMailbox) -> Result<(), String> {
    if mailbox.name.trim().is_empty() {
        return Err(gettext("Give the mailbox a name"));
    }
    if mailbox.query().is_none() {
        return Err(gettext("Add a condition with a value"));
    }
    Ok(())
}

/// The question before a smart mailbox goes: its heading and body.
pub fn delete_question(name: &str) -> (String, String) {
    (
        fill(&gettext("Delete “{name}”?"), &[("name", name)]),
        gettext("Only the smart mailbox goes. The mail it shows stays where it is."),
    )
}

/// The editor's heading.
pub fn heading(editing: bool) -> String {
    match editing {
        true => gettext("Edit Smart Mailbox"),
        false => gettext("New Smart Mailbox"),
    }
}

/// The editor's confirm button.
pub fn verb(editing: bool) -> String {
    match editing {
        true => gettext("Save"),
        false => gettext("Create"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smart_mailbox_needs_a_name_and_a_condition() {
        let mut mailbox = new_mailbox("abc");
        assert_eq!(mailbox.id, "smart-abc");
        assert_eq!(check(&mailbox).unwrap_err(), "Give the mailbox a name");
        mailbox.name = "Bills".into();
        assert_eq!(check(&mailbox).unwrap_err(), "Add a condition with a value");
        mailbox.conditions[0].value = "invoice".into();
        assert!(check(&mailbox).is_ok());
    }

    #[test]
    fn every_account_offers_the_standard_mailboxes_then_its_labels() {
        let picks = mailbox_picks(&[("a@x.test".into(), vec!["Receipts".into()])]);
        let titles: Vec<&str> = picks.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Inbox", "Sent", "Drafts", "Archive", "Junk", "Trash", "All Mail", "Receipts"
            ]
        );
        assert_eq!(
            picks.last().unwrap().choice,
            MailboxChoice::InAccount {
                account: "a@x.test".into(),
                mailbox: "label:Receipts".into(),
            }
        );
    }

    #[test]
    fn a_choice_whose_label_is_gone_still_has_words() {
        let gone = MailboxChoice::InAccount {
            account: "a@x.test".into(),
            mailbox: "label:Old".into(),
        };
        assert_eq!(leftover(&gone).title, "Old");
        let role = MailboxChoice::InAccount {
            account: "a@x.test".into(),
            mailbox: "role:junk".into(),
        };
        assert_eq!(leftover(&role).title, "Junk");
    }

    #[test]
    fn ticked_mailboxes_make_the_value_an_in_mailbox_condition_stores() {
        let choice = MailboxChoice::InAccount {
            account: "a@x.test".into(),
            mailbox: "role:inbox".into(),
        };
        let id = pick_id(&choice);
        assert_eq!(parse_pick(&id), Some(choice.clone()));
        let value = mailbox_value(&[id, "not json".into()]);
        assert_eq!(MailboxChoice::parse(&value), vec![choice]);
        assert!(fresh().id.starts_with("smart-"));
    }

    #[test]
    fn deleting_one_says_the_mail_stays() {
        let (heading, body) = delete_question("Bills");
        assert_eq!(heading, "Delete “Bills”?");
        assert!(body.contains("stays"), "{body}");
    }

    #[test]
    fn the_editor_words_follow_whether_it_edits() {
        assert_eq!(heading(true), "Edit Smart Mailbox");
        assert_eq!(verb(false), "Create");
        assert_eq!(unread_modes()[2].1, "Slow, exact");
        assert_eq!(match_modes()[1], "Any of the conditions");
    }
}
