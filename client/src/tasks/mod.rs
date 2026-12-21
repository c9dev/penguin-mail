//! The rules of Tasks that need no widget: reading the entry, grouping by
//! day, repeating, what a message suggests and what a reply finishes. The
//! Tasks page, the reading pane and the calendar all call these.

pub mod calendar;
pub mod entry;
pub mod group;
pub mod reminders;
pub mod repeat;
pub mod suggest;
pub mod words;

use mailrs_domain::AccountId;
use mailrs_store::tasks::Task;

/// A reply that has gone out, named by the conversation it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replied {
    pub account_id: AccountId,
    pub thread_id: String,
}

/// Whether a reply that went out finishes `task`: the task is open, asks to
/// be ticked on a reply, and came from the conversation the reply is in.
pub fn finishes(task: &Task, reply: &Replied) -> bool {
    !task.is_done()
        && task.done_on_reply
        && task.link.as_ref().is_some_and(|link| {
            link.account_id == Some(reply.account_id) && link.thread_id == reply.thread_id
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::Address;
    use mailrs_store::tasks::Link;

    fn linked(account: Option<AccountId>, thread: &str, on_reply: bool) -> Task {
        let mut task = Task::new(1, "Answer", 0);
        task.done_on_reply = on_reply;
        task.link = Some(Link {
            account_id: account,
            thread_id: thread.into(),
            message_id: "m1".into(),
            from: Address {
                name: None,
                email: "a@example.org".into(),
            },
            subject: "Hi".into(),
            snippet: String::new(),
            sent_at: None,
            outgoing: false,
        });
        task
    }

    fn reply(account: AccountId, thread: &str) -> Replied {
        Replied {
            account_id: account,
            thread_id: thread.into(),
        }
    }

    #[test]
    fn a_reply_in_the_same_conversation_finishes_a_task_that_asked_for_it() {
        assert!(finishes(&linked(Some(1), "t1", true), &reply(1, "t1")));
    }

    #[test]
    fn a_reply_elsewhere_or_a_task_that_did_not_ask_finishes_nothing() {
        assert!(!finishes(&linked(Some(1), "t1", true), &reply(1, "t2")));
        assert!(!finishes(&linked(Some(2), "t1", true), &reply(1, "t1")));
        assert!(!finishes(&linked(Some(1), "t1", false), &reply(1, "t1")));
        assert!(!finishes(&linked(None, "t1", true), &reply(1, "t1")));
    }

    #[test]
    fn a_task_already_done_is_not_finished_again() {
        let mut task = linked(Some(1), "t1", true);
        task.done_at = Some(5);
        assert!(!finishes(&task, &reply(1, "t1")));
    }
}
