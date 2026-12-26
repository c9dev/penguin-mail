//! A message as it arrived, headers and all: which message the person
//! means, what to show of its bytes, and the name of the `.eml` file Save
//! As offers.

use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, gettext};

use super::OpenThread;

/// The message a View Source names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub account_id: AccountId,
    pub message_id: String,
    pub subject: String,
}

/// `message_id`, or the message the conversation is about when none is
/// named: the one message a row stood for, or the newest.
pub fn chosen(open: &OpenThread, message_id: Option<&str>) -> Option<Chosen> {
    let wanted = message_id.or(open.only_message.as_deref());
    let message = match wanted {
        Some(id) => open.messages.iter().find(|m| m.id == id)?,
        None => open.messages.last()?,
    };
    Some(Chosen {
        account_id: open.account_id,
        message_id: message.id.clone(),
        subject: message.subject.clone(),
    })
}

/// What the window shows of the bytes: the text with its line ends as a
/// text view wants them.
pub fn text_of(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).replace("\r\n", "\n")
}

/// The name Save As offers: the subject's letters and spaces, anything
/// else an underscore, or "message" for none.
pub fn eml_name(subject: &str) -> String {
    let name: String = subject
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    format!("{}.eml", if name.is_empty() { "message" } else { &name })
}

/// The window's title.
pub fn title() -> String {
    gettext("Message Source")
}

/// Said when the bytes could not be fetched.
pub fn failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not load the source: {reason}"),
        &[("reason", reason)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::Target;
    use std::collections::HashMap;

    fn thread(only: Option<&str>) -> OpenThread {
        let target = Target {
            account_id: 2,
            thread_id: "t".into(),
            message_id: only.map(Into::into),
        };
        let messages = ["m0", "m1", "m2"]
            .iter()
            .map(|id| {
                let mut meta = crate::open_thread::test_meta(id);
                meta.subject = format!("Re: {id}");
                meta
            })
            .collect();
        OpenThread::new(&target, "Subject".into(), messages, HashMap::new(), vec![])
    }

    #[test]
    fn view_source_takes_the_last_message_by_default() {
        let open = thread(None);
        assert_eq!(chosen(&open, None).unwrap().message_id, "m2");
        assert_eq!(chosen(&open, Some("m0")).unwrap().message_id, "m0");
        assert!(chosen(&open, Some("gone")).is_none());
    }

    #[test]
    fn a_row_for_one_message_shows_that_message() {
        let open = thread(Some("m1"));
        assert_eq!(chosen(&open, None).unwrap().message_id, "m1");
        let picked = chosen(&open, Some("m2")).unwrap();
        assert_eq!((picked.account_id, picked.subject.as_str()), (2, "Re: m2"));
    }

    #[test]
    fn the_text_and_the_file_name_are_plain() {
        assert_eq!(text_of(b"A: b\r\n\r\nbody"), "A: b\n\nbody");
        assert_eq!(eml_name("Re: Lunch/plans?"), "Re_ Lunch_plans_.eml");
        assert_eq!(eml_name("  "), "message.eml");
        assert_eq!(eml_name(""), "message.eml");
    }
}
