//! A message waiting to go out, in the words both windows use: the card
//! above it, what Send Now, Edit and Delete say once they ran, and what
//! Cancel Send says about where each message went.

use mailrs_domain::translate::{fill_plural, gettext, with_reason};
use mailrs_sync::{Cancelled, Posted};

use crate::open_thread::Unsent;

/// A button of the queued card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Reopens the message in a composer, taking it out of the outbox.
    Edit,
    SendNow,
    /// Drops it: nothing goes out and nothing is kept.
    Delete,
    /// Stops a message waiting in Send Later and leaves its draft in
    /// Drafts.
    CancelSend,
}

impl Button {
    pub fn title(self) -> String {
        match self {
            Button::Edit => gettext("Edit…"),
            Button::SendNow => gettext("Send Now"),
            Button::Delete => gettext("Delete"),
            Button::CancelSend => gettext("Cancel Send"),
        }
    }
}

/// The card above a queued message: when it goes, or why it has not gone
/// and when the next try is, with what the person can do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub detail: String,
    pub buttons: Vec<Button>,
}

pub fn card(unsent: &Unsent) -> Card {
    match unsent.stuck {
        true => Card {
            title: gettext("This message has not been sent"),
            detail: unsent.line.clone(),
            buttons: vec![Button::Edit, Button::SendNow, Button::Delete],
        },
        false => Card {
            title: gettext("This message is waiting to be sent"),
            detail: unsent.line.clone(),
            buttons: vec![Button::CancelSend],
        },
    }
}

/// The draft a waiting message was written as, which a composer reopens;
/// none for a message whose draft cannot be read back.
pub fn draft_of(message: &mailrs_store::outbox::Queued) -> Option<crate::compose::Draft> {
    serde_json::from_str(&message.composer).ok()
}

/// Why a message in the Outbox does not open for editing. An encrypted one
/// is stored without its text, which stays out of the file in the clear.
pub fn cannot_edit_line() -> String {
    gettext("This message is encrypted, so it can be sent or deleted, but not edited.")
}

/// What a send of a waiting message says, or none when it went out and the
/// caller has more to say about who to offer to save.
pub fn posted_line(posted: &Result<Posted, impl std::fmt::Display>) -> String {
    match posted {
        Ok(Posted::Sent(_)) => gettext("Message sent"),
        Ok(Posted::Waiting(_)) => gettext("Still not sent. It stays in the Outbox."),
        // Another try sent it first.
        Ok(Posted::Gone) => gettext("That message is no longer waiting."),
        Ok(Posted::Refused(problem)) => with_reason(&gettext("Not sent: {reason}"), problem, &[]),
        Err(err) => with_reason(&gettext("Not sent: {reason}"), err, &[]),
    }
}

/// What Delete says once `count` waiting messages were dropped.
pub fn dropped_line(count: usize) -> String {
    match count {
        1 => gettext("Deleted. It will not be sent."),
        _ => gettext("Deleted. They will not be sent."),
    }
}

/// The toasts after Cancel Send, one per kind of outcome, in the order
/// the person most needs them. `reopened` counts the unsaved messages the
/// app opened in a composer.
pub fn cancel_lines(cancelled: &Cancelled, reopened: usize) -> Vec<String> {
    let kept = cancelled.unsaved.len() - reopened;
    let mut lines = Vec::new();
    if cancelled.in_drafts + reopened + kept > 0 {
        lines.push(cancelled_line(cancelled.in_drafts, reopened, kept));
    }
    if cancelled.already_sent > 0 {
        lines.push(already_sent_line(cancelled.already_sent));
    }
    match cancelled.cancelled_elsewhere {
        0 => {}
        1 => lines.push(gettext("This message was canceled in another app.")),
        count => lines.push(fill_plural(
            "{count} message was canceled in another app.",
            "{count} messages were canceled in another app.",
            count,
            &[("count", &count.to_string())],
        )),
    }
    match cancelled.unconfirmed {
        0 => {}
        1 => lines.push(gettext(
            "Penguin Mail could not confirm whether this message went out. Check Sent.",
        )),
        count => lines.push(fill_plural(
            "Penguin Mail could not confirm whether {count} message went out. Check Sent.",
            "Penguin Mail could not confirm whether {count} messages went out. Check Sent.",
            count,
            &[("count", &count.to_string())],
        )),
    }
    // A hold the server did not let go of still goes at its hour, which
    // is what the person has to know.
    if cancelled.still_held > 0 {
        lines.push(fill_plural(
            "The server did not answer, so {count} message still goes out at its hour.",
            "The server did not answer, so {count} messages still go out at their hour.",
            cancelled.still_held,
            &[("count", &cancelled.still_held.to_string())],
        ));
    }
    lines
}

/// What the toast adds when the server had sent a held message before the
/// cancel reached it. That message is in Sent.
pub fn already_sent_line(count: usize) -> String {
    fill_plural(
        "{count} message had already gone out.",
        "{count} messages had already gone out.",
        count,
        &[("count", &count.to_string())],
    )
}

/// What the toast says after Cancel Send: where the messages went. One
/// the server could not take is open in a composer, and one that could not
/// even be reopened is still waiting.
pub fn cancelled_line(in_drafts: usize, reopened: usize, kept: usize) -> String {
    match (in_drafts, reopened, kept) {
        (_, _, 1..) => fill_plural(
            "The server is out of reach and Penguin Mail cannot reopen a message, so it stays in Send Later.",
            "The server is out of reach and Penguin Mail cannot reopen messages, so they stay in Send Later.",
            kept,
            &[],
        ),
        (0, 1, 0) => gettext(
            "Won't be sent. The server is out of reach, so the message is open for you to save.",
        ),
        (0, _, 0) => gettext(
            "Won't be sent. The server is out of reach, so the messages are open for you to save.",
        ),
        (1, 0, 0) => gettext("Won't be sent. The message is in Drafts."),
        (_, 0, 0) => gettext("Won't be sent. The messages are in Drafts."),
        _ => gettext(
            "Won't be sent. Some are in Drafts, and the ones the server could not take are open for you to save.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_send_says_where_each_message_went() {
        assert_eq!(
            cancelled_line(1, 0, 0),
            "Won't be sent. The message is in Drafts."
        );
        assert_eq!(
            cancelled_line(2, 0, 0),
            "Won't be sent. The messages are in Drafts."
        );
        assert!(cancelled_line(0, 1, 0).contains("open for you to save"));
        assert!(cancelled_line(0, 2, 0).contains("messages are open"));
        assert!(cancelled_line(1, 1, 0).contains("Some are in Drafts"));
        assert_eq!(
            cancelled_line(0, 0, 1),
            "The server is out of reach and Penguin Mail cannot reopen a message, so it stays in Send Later."
        );
        assert_eq!(
            cancelled_line(0, 0, 2),
            "The server is out of reach and Penguin Mail cannot reopen messages, so they stay in Send Later."
        );
        assert!(!cancelled_line(0, 1, 0).contains("Gmail"));
        assert!(!cancelled_line(0, 0, 1).contains("Gmail"));
        assert!(!cancelled_line(0, 0, 2).contains("Gmail"));
        assert!(!cancelled_line(1, 1, 0).contains("Gmail"));
    }

    #[test]
    fn a_message_that_already_went_is_counted() {
        assert_eq!(already_sent_line(1), "1 message had already gone out.");
        assert_eq!(already_sent_line(2), "2 messages had already gone out.");
    }

    #[test]
    fn a_cancel_that_came_too_late_says_only_that() {
        let cancelled = Cancelled {
            already_sent: 1,
            ..Cancelled::default()
        };
        assert_eq!(
            cancel_lines(&cancelled, 0),
            ["1 message had already gone out."]
        );
    }

    #[test]
    fn every_outcome_of_a_cancel_gets_its_own_line() {
        let cancelled = Cancelled {
            in_drafts: 1,
            already_sent: 1,
            cancelled_elsewhere: 1,
            unconfirmed: 1,
            still_held: 1,
            ..Cancelled::default()
        };
        assert_eq!(
            cancel_lines(&cancelled, 0),
            [
                "Won't be sent. The message is in Drafts.",
                "1 message had already gone out.",
                "This message was canceled in another app.",
                "Penguin Mail could not confirm whether this message went out. Check Sent.",
                "The server did not answer, so 1 message still goes out at its hour.",
            ]
        );
    }

    #[test]
    fn several_messages_of_each_kind_are_counted() {
        let cancelled = Cancelled {
            cancelled_elsewhere: 2,
            unconfirmed: 3,
            still_held: 2,
            ..Cancelled::default()
        };
        assert_eq!(
            cancel_lines(&cancelled, 0),
            [
                "2 messages were canceled in another app.",
                "Penguin Mail could not confirm whether 3 messages went out. Check Sent.",
                "The server did not answer, so 2 messages still go out at their hour.",
            ]
        );
    }

    #[test]
    fn a_held_message_the_server_did_not_answer_for_does_not_blame_gmail() {
        let cancelled = Cancelled {
            still_held: 1,
            ..Cancelled::default()
        };
        let lines = cancel_lines(&cancelled, 0);
        assert!(
            lines.iter().all(|line| !line.contains("Gmail")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_stuck_message_offers_edit_send_now_and_delete() {
        let stuck = card(&Unsent {
            line: "Not sent. Next try in 5 minutes.".into(),
            stuck: true,
        });
        assert_eq!(stuck.title, "This message has not been sent");
        assert_eq!(
            stuck.buttons,
            [Button::Edit, Button::SendNow, Button::Delete]
        );
        let later = card(&Unsent {
            line: "Goes tomorrow at 9".into(),
            stuck: false,
        });
        assert_eq!(later.title, "This message is waiting to be sent");
        assert_eq!(later.buttons, [Button::CancelSend]);
        assert_eq!(Button::SendNow.title(), "Send Now");
    }

    #[test]
    fn what_a_send_and_a_delete_say() {
        let sent: Result<Posted, String> = Ok(Posted::Sent("id".into()));
        assert_eq!(posted_line(&sent), "Message sent");
        let waiting: Result<Posted, String> = Ok(Posted::Waiting(3));
        assert_eq!(
            posted_line(&waiting),
            "Still not sent. It stays in the Outbox."
        );
        let refused: Result<Posted, String> = Ok(Posted::Refused("too big".into()));
        assert_eq!(posted_line(&refused), "Not sent: too big");
        assert_eq!(dropped_line(1), "Deleted. It will not be sent.");
        assert_eq!(dropped_line(2), "Deleted. They will not be sent.");
    }
}
