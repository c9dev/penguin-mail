//! The rules of Tasks that need no widget: reading the entry, grouping by
//! day, repeating, what a message suggests and what a reply finishes. The
//! Tasks page, the reading pane and the calendar all call these.

pub mod calendar;
pub mod change;
pub mod entry;
pub mod from_mail;
pub mod group;
pub mod keys;
pub mod page;
pub mod reminders;
pub mod reminding;
pub mod repeat;
pub mod run;
pub mod suggest;
pub mod words;

/// How long a done task is kept.
pub const KEEP_DONE_DAYS: i64 = 30;

use chrono::NaiveDate;
use mailrs_domain::calendar::EVENT_COLORS;
use mailrs_domain::{AccountId, Address, EpochMillis, MessageMeta, Role};
use mailrs_store::tasks::{self as store, Field, Link, List, Removed, Task};
use rusqlite::Connection;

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

/// A task that was ticked, and the copy a repeat made of it.
pub type Done = (Task, Option<Task>);

/// Ticks every task the `replies` finish, and returns them for the words
/// and the Undo.
pub fn tick_replied(
    conn: &Connection,
    replies: &[Replied],
    today: NaiveDate,
    now: EpochMillis,
) -> mailrs_store::Result<Vec<Done>> {
    let mut done = Vec::new();
    for reply in replies {
        for task in store::for_thread(conn, reply.account_id, &reply.thread_id)? {
            if finishes(&task, reply) {
                let next = repeat::next_copy(&task, today);
                let made = store::tick(conn, task.id, now, next)?;
                done.push((task, made.next));
            }
        }
    }
    Ok(done)
}

/// One step that takes a change to a task back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undo {
    /// Takes out a task just made.
    Remove(i64),
    /// Puts these fields back.
    Set(i64, Vec<Field>),
    /// Opens a ticked task again, and takes the copy its repeat made.
    Untick(i64, Option<Box<Task>>),
    /// Ticks a task again, done when it was before.
    Tick(i64, EpochMillis),
    /// Puts back what a delete took out.
    Restore(Removed),
}

impl Undo {
    pub fn run(self, conn: &Connection) -> mailrs_store::Result<()> {
        match self {
            Undo::Remove(id) => store::delete(conn, id).map(drop),
            Undo::Set(id, fields) => store::set(conn, id, &fields),
            Undo::Untick(id, next) => store::untick(conn, id, next.as_deref()),
            Undo::Tick(id, at) => store::tick(conn, id, at, None).map(drop),
            Undo::Restore(removed) => store::restore(conn, removed),
        }
    }
}

/// The list called `name`, whatever its case.
pub fn list_named<'a>(lists: &'a [List], name: &str) -> Option<&'a List> {
    let name = name.trim().to_lowercase();
    lists.iter().find(|l| l.name.to_lowercase() == name)
}

/// The id of the list a new task goes on: the one called `name`, made when
/// there is none, or the first list when no name is given. The first list
/// of all is called `first`.
pub fn list_for(conn: &Connection, name: Option<&str>, first: &str) -> mailrs_store::Result<i64> {
    let lists = store::lists(conn)?;
    let found = match name {
        Some(name) => list_named(&lists, name),
        None => lists.first(),
    };
    if let Some(list) = found {
        return Ok(list.id);
    }
    store::save_list(
        conn,
        &List {
            id: 0,
            name: name.unwrap_or(first).trim().to_string(),
            color: EVENT_COLORS[lists.len() % EVENT_COLORS.len()].1.to_string(),
            position: lists.iter().map(|l| l.position + 1).max().unwrap_or(0),
        },
    )
}

/// What a task made from `message` keeps of it. Mail the person sent names
/// who it went to.
pub fn link_to(message: &MessageMeta) -> Link {
    let outgoing = message.in_role(Role::Sent);
    let from = match (outgoing, message.to.first(), &message.from) {
        (true, Some(to), _) => to.clone(),
        (_, _, Some(from)) => from.clone(),
        _ => Address {
            name: None,
            email: String::new(),
        },
    };
    Link {
        account_id: Some(message.account_id),
        thread_id: message.thread_id.clone(),
        message_id: message.id.clone(),
        from,
        subject: message.subject.clone(),
        snippet: message.snippet.clone(),
        sent_at: Some(message.date).filter(|d| *d > 0),
        outgoing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_ticks_the_tasks_that_wait_for_it_and_no_other() {
        let conn = mailrs_store::open_in_memory().unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');",
        )
        .unwrap();
        let list = store::save_list(
            &conn,
            &store::List {
                id: 0,
                name: "Work".into(),
                color: "#000000".into(),
                position: 0,
            },
        )
        .unwrap();
        let mut ids = Vec::new();
        for (thread, on_reply) in [("t1", true), ("t1", false), ("t2", true)] {
            let mut task = linked(Some(1), thread, on_reply);
            task.list_id = list;
            ids.push(store::save(&conn, &task).unwrap());
        }
        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let done = tick_replied(&conn, &[reply(1, "t1")], today, 5).unwrap();
        assert_eq!(done.iter().map(|(t, _)| t.id).collect::<Vec<_>>(), [ids[0]]);
        let open: Vec<i64> = store::tasks(&conn)
            .unwrap()
            .into_iter()
            .filter(|t| !t.is_done())
            .map(|t| t.id)
            .collect();
        assert_eq!(open, [ids[1], ids[2]]);
    }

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
