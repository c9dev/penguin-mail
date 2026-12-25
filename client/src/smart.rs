//! Smart Mailboxes: what the editor starts with, what it offers to pick
//! from, what it refuses, and the words around deleting one. The GTK dialog
//! and the Mac sheet both read this.

use mailrs_domain::smart::{Condition, Field, SmartMailbox, UnreadCount};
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

/// The condition a new row starts with.
pub fn new_condition() -> Condition {
    Condition {
        field: Field::Subject,
        value: String::new(),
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
    fn deleting_one_says_the_mail_stays() {
        let (heading, body) = delete_question("Bills");
        assert_eq!(heading, "Delete “Bills”?");
        assert!(body.contains("stays"), "{body}");
    }
}
