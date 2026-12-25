//! Starting a rule from one stored message: which message a selection
//! stands for, why some give none, and what the form shows about the
//! message it is based on. The body is never fetched.

use mailrs_domain::translate::gettext;
use mailrs_domain::{MessageMeta, Role};

use super::{recipient_choices, source_message};

/// "Select one message to create a rule": a rule is made from one message.
pub fn selection(count: usize) -> Result<(), String> {
    match count > 1 {
        true => Err(gettext("Select one message to create a rule")),
        false => Ok(()),
    }
}

/// A drafted message is not mail anyone sent or received.
pub fn draft_line() -> String {
    gettext("Choose a received or sent message to create a rule")
}

pub fn gone_line() -> String {
    gettext("This message is no longer available")
}

/// The message a rule is based on: the one picked, or the newest not sent
/// by the person, or the refusal to say.
pub fn choose(
    messages: &[MessageMeta],
    id: Option<&str>,
    mine: &[String],
) -> Result<MessageMeta, String> {
    let Some(message) = source_message(messages, id, mine) else {
        return Err(gone_line());
    };
    match message.in_role(Role::Drafts) {
        true => Err(draft_line()),
        false => Ok(message.clone()),
    }
}

/// What the form shows about the message it starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// "Based on This Message".
    pub heading: String,
    /// The sender's address and the subject, one to a line.
    pub detail: String,
    /// The sender's address, which "Sender Contains" starts with.
    pub sender: String,
    /// What follows its `@`, which "Sender Domain" starts with.
    pub domain: String,
    pub recipient_title: String,
    pub any_recipient: String,
    /// The addresses the message went to, each once.
    pub recipients: Vec<String>,
    pub use_subject_title: String,
    pub subject: String,
    /// A message with no subject has none to match on.
    pub subject_usable: bool,
    /// Whether the message carries a file, so that "Has an Attachment"
    /// means something for it.
    pub attachment_usable: bool,
}

pub fn source(message: &MessageMeta) -> Source {
    let sender = message
        .from
        .as_ref()
        .map(|a| a.email.clone())
        .unwrap_or_default();
    let domain = sender
        .rsplit_once('@')
        .map(|(_, domain)| domain.to_string())
        .unwrap_or_default();
    Source {
        heading: gettext("Based on This Message"),
        detail: format!("{sender}\n{}", message.subject),
        sender,
        domain,
        recipient_title: gettext("Use Recipient from Message"),
        any_recipient: gettext("Any Recipient"),
        recipients: recipient_choices(message),
        use_subject_title: gettext("Use This Subject"),
        subject: message.subject.clone(),
        subject_usable: !message.subject.trim().is_empty(),
        attachment_usable: message.has_attachments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::Address;

    fn message(id: &str, from: &str, roles: Vec<Role>) -> MessageMeta {
        MessageMeta {
            id: id.into(),
            from: Some(Address {
                name: None,
                email: from.into(),
            }),
            to: vec![Address {
                name: None,
                email: "me@me.example".into(),
            }],
            cc: vec![],
            account_id: 1,
            thread_id: "t".into(),
            rfc822_msgid: None,
            subject: "Hello".into(),
            date: 0,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: mailrs_domain::Memberships::read(),
            roles,
            list_unsubscribe: None,
            one_click: false,
        }
    }

    #[test]
    fn a_draft_makes_no_rule() {
        let drafts = [message("d", "me@me.example", vec![Role::Drafts])];
        assert_eq!(
            choose(&drafts, Some("d"), &[]),
            Err("Choose a received or sent message to create a rule".to_string())
        );
    }

    #[test]
    fn two_selected_ask_for_one() {
        assert_eq!(selection(1), Ok(()));
        assert_eq!(selection(0), Ok(()));
        assert_eq!(
            selection(2),
            Err("Select one message to create a rule".to_string())
        );
    }

    #[test]
    fn a_thread_starts_from_the_newest_message_that_is_not_mine() {
        let mut mine = message("1", "me@me.example", vec![]);
        mine.date = 20;
        let mut theirs = message("2", "ada@example.test", vec![]);
        theirs.date = 10;
        let chosen = choose(&[mine, theirs], None, &["me@me.example".to_string()]).unwrap();
        assert_eq!(chosen.id, "2");
    }

    #[test]
    fn nothing_to_start_from_is_gone() {
        assert_eq!(
            choose(&[], None, &[]),
            Err("This message is no longer available".to_string())
        );
    }

    #[test]
    fn the_form_starts_from_the_sender_and_its_domain() {
        let shown = source(&message("1", "ada@lists.example.test", vec![]));
        assert_eq!(shown.sender, "ada@lists.example.test");
        assert_eq!(shown.domain, "lists.example.test");
        assert_eq!(shown.detail, "ada@lists.example.test\nHello");
        assert_eq!(shown.recipients, vec!["me@me.example".to_string()]);
        assert!(shown.subject_usable && !shown.attachment_usable);
    }
}
