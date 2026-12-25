//! A task made from a message: what New Task opens with, and the task it
//! makes. The GTK popover and the Mac's both read a conversation here.

use chrono::NaiveDate;
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::Result;
use mailrs_store::tasks::{Link, Task};
use rusqlite::Connection;

use super::link_to;
use super::suggest::{self, Suggested};

/// What New Task opens with for a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromMail {
    /// What the task keeps of the message.
    pub link: Link,
    pub suggested: Suggested,
}

impl FromMail {
    /// Reads the message New Task is about: the one the view shows alone,
    /// or the newest of the thread. A bill or a deadline in it gives the
    /// name and the day. `None` when the store has no such message.
    pub fn read(
        conn: &Connection,
        account_id: AccountId,
        thread_id: &str,
        only_message: Option<&str>,
    ) -> Result<Option<FromMail>> {
        let messages = mailrs_store::messages::thread_messages(conn, account_id, thread_id)?;
        let found = match only_message {
            Some(id) => messages.iter().find(|m| m.id == id),
            None => messages.last(),
        };
        let Some(message) = found else {
            return Ok(None);
        };
        // The booking only improves the suggestion, so one that cannot be
        // read leaves the task as the message alone gives it.
        let booking = mailrs_store::bookings::for_message(conn, account_id, &message.id)
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(|row| row.booking);
        Ok(Some(FromMail {
            link: link_to(message),
            suggested: suggest::from_message(message, booking.as_ref()),
        }))
    }

    /// The task as the person filled it in, or `None` without a name.
    pub fn task(
        &self,
        title: &str,
        due: Option<NaiveDate>,
        list_id: i64,
        now: EpochMillis,
    ) -> Option<Task> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        let mut task = Task::new(list_id, title, now);
        task.due = due;
        task.link = Some(self.link.clone());
        task.done_on_reply = self.suggested.done_on_reply;
        Some(task)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::Address;

    fn from_mail() -> FromMail {
        FromMail {
            link: Link {
                account_id: Some(1),
                thread_id: "t1".into(),
                message_id: "m1".into(),
                from: Address {
                    name: None,
                    email: "rita@example.org".into(),
                },
                subject: "Budget".into(),
                snippet: String::new(),
                sent_at: Some(5),
                outgoing: false,
            },
            suggested: Suggested {
                title: "Budget".into(),
                due: None,
                why: None,
                done_on_reply: true,
            },
        }
    }

    #[test]
    fn the_task_keeps_the_message_and_what_the_person_chose() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 24);
        let task = from_mail().task(" Send the budget ", day, 3, 9).unwrap();
        assert_eq!((task.title.as_str(), task.due, task.list_id), ("Send the budget", day, 3));
        assert_eq!(task.link.unwrap().message_id, "m1");
        assert!(task.done_on_reply);
        assert_eq!(from_mail().task("  ", day, 3, 9), None);
    }

    #[test]
    fn a_thread_the_store_does_not_hold_gives_nothing() {
        let conn = mailrs_store::open_in_memory().unwrap();
        let found = FromMail::read(&conn, 1, "gone", None).unwrap();
        assert_eq!(found, None);
    }
}
