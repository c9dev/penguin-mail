//! Tasks kept on this computer: lists, tasks, and the steps of a task.
//!
//! Every change here is one step of a store write, which already runs in a
//! transaction, so none of them opens its own.
//!
//! A task made from a message keeps the sender, subject and snippet beside
//! its link, so it still names them once the message, its mailbox or its
//! account is gone. Only `account_id` clears when the account goes.

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{NaiveDate, NaiveTime};
use mailrs_domain::{AccountId, Address, EpochMillis};
use rusqlite::types::Value;
use rusqlite::{Connection, Row, params};

use crate::{Result, StoreError};

const DATE: &str = "%Y-%m-%d";
const CLOCK: &str = "%H:%M";

/// A named group of tasks with a color from the calendar palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub id: i64,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub position: i64,
}

/// How a repeating task comes back after it is ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    pub fn as_str(self) -> &'static str {
        match self {
            Repeat::Daily => "daily",
            Repeat::Weekly => "weekly",
            Repeat::Monthly => "monthly",
            Repeat::Yearly => "yearly",
        }
    }
}

impl FromStr for Repeat {
    type Err = ();

    fn from_str(text: &str) -> std::result::Result<Self, ()> {
        Ok(match text {
            "daily" => Repeat::Daily,
            "weekly" => Repeat::Weekly,
            "monthly" => Repeat::Monthly,
            "yearly" => Repeat::Yearly,
            _ => return Err(()),
        })
    }
}

/// One line of a task's checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// 0 until the step is saved.
    pub id: i64,
    pub title: String,
    pub done: bool,
}

/// The message a task came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// `None` once the account is removed.
    pub account_id: Option<AccountId>,
    pub thread_id: String,
    pub message_id: String,
    pub from: Address,
    pub subject: String,
    pub snippet: String,
    /// When the message was sent.
    pub sent_at: Option<EpochMillis>,
    /// The person wrote the message themselves: `from` then names who it went to.
    pub outgoing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// 0 until the task is saved.
    pub id: i64,
    pub list_id: i64,
    pub title: String,
    pub notes: String,
    /// A calendar day in the person's own zone, with no zone attached.
    pub due: Option<NaiveDate>,
    pub remind: Option<NaiveTime>,
    pub repeat: Option<Repeat>,
    pub done_at: Option<EpochMillis>,
    pub created_at: EpochMillis,
    pub link: Option<Link>,
    /// Ticking when a reply to the linked conversation goes out.
    pub done_on_reply: bool,
    /// The day a reminder last went up.
    pub reminded: Option<NaiveDate>,
    /// The day a repeat counts from, kept across copies.
    pub repeat_from: Option<NaiveDate>,
    pub steps: Vec<Step>,
}

impl Task {
    /// An open task with a title and nothing else.
    pub fn new(list_id: i64, title: &str, now: EpochMillis) -> Task {
        Task {
            id: 0,
            list_id,
            title: title.to_string(),
            notes: String::new(),
            due: None,
            remind: None,
            repeat: None,
            done_at: None,
            created_at: now,
            link: None,
            done_on_reply: false,
            reminded: None,
            repeat_from: None,
            steps: Vec::new(),
        }
    }

    pub fn is_done(&self) -> bool {
        self.done_at.is_some()
    }
}

/// What a delete took out, enough for [`restore`] to put it all back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Removed {
    pub list: Option<List>,
    pub tasks: Vec<Task>,
}

fn corrupt(column: &'static str, value: &str) -> StoreError {
    StoreError::Corrupt {
        column,
        value: value.to_string(),
    }
}

fn date(column: &'static str, text: Option<String>) -> Result<Option<NaiveDate>> {
    text.map(|t| NaiveDate::parse_from_str(&t, DATE).map_err(|_| corrupt(column, &t)))
        .transpose()
}

pub fn lists(conn: &Connection) -> Result<Vec<List>> {
    let mut stmt = conn
        .prepare_cached("SELECT id, name, color, position FROM task_lists ORDER BY position, id")?;
    let rows = stmt.query_map([], |row| {
        Ok(List {
            id: row.get(0)?,
            name: row.get(1)?,
            color: row.get(2)?,
            position: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Saves a list: a new one (id 0) goes last. Returns its id.
pub fn save_list(conn: &Connection, list: &List) -> Result<i64> {
    if list.id == 0 {
        conn.execute(
            "INSERT INTO task_lists (name, color, position) \
             VALUES (?1, ?2, (SELECT COALESCE(MAX(position) + 1, 0) FROM task_lists))",
            params![list.name, list.color],
        )?;
        return Ok(conn.last_insert_rowid());
    }
    conn.execute(
        "UPDATE task_lists SET name = ?2, color = ?3, position = ?4 WHERE id = ?1",
        params![list.id, list.name, list.color, list.position],
    )?;
    Ok(list.id)
}

/// Deletes a list and every task and step in it.
pub fn delete_list(conn: &Connection, id: i64) -> Result<Removed> {
    let list = lists(conn)?.into_iter().find(|l| l.id == id);
    let tasks = tasks(conn)?
        .into_iter()
        .filter(|t| t.list_id == id)
        .collect();
    conn.execute("DELETE FROM task_lists WHERE id = ?1", params![id])?;
    Ok(Removed { list, tasks })
}

const COLUMNS: &str = "id, list_id, title, notes, due, remind, repeat, done_at, created_at, \
     account_id, thread_id, message_id, from_name, from_email, subject, snippet, done_on_reply, reminded, repeat_from, sent_at, outgoing";

fn to_task(row: &Row<'_>) -> rusqlite::Result<Result<Task>> {
    let (due, remind, repeat, reminded): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = (row.get(4)?, row.get(5)?, row.get(6)?, row.get(17)?);
    let repeat_from: Option<String> = row.get(18)?;
    let thread_id: Option<String> = row.get(10)?;
    let link = thread_id.map(|thread_id| -> rusqlite::Result<Link> {
        Ok(Link {
            account_id: row.get(9)?,
            thread_id,
            message_id: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
            from: Address {
                name: row.get(12)?,
                email: row.get::<_, Option<String>>(13)?.unwrap_or_default(),
            },
            subject: row.get::<_, Option<String>>(14)?.unwrap_or_default(),
            snippet: row.get::<_, Option<String>>(15)?.unwrap_or_default(),
            sent_at: row.get(19)?,
            outgoing: row.get(20)?,
        })
    });
    let link = link.transpose()?;
    let (id, list_id, title, notes, done_at, created_at, done_on_reply) = (
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(7)?,
        row.get(8)?,
        row.get(16)?,
    );
    Ok((|| {
        Ok(Task {
            id,
            list_id,
            title,
            notes,
            due: date("tasks.due", due)?,
            remind: remind
                .map(|t| {
                    NaiveTime::parse_from_str(&t, CLOCK).map_err(|_| corrupt("tasks.remind", &t))
                })
                .transpose()?,
            repeat: repeat
                .map(|t| t.parse().map_err(|()| corrupt("tasks.repeat", &t)))
                .transpose()?,
            done_at,
            created_at,
            link,
            done_on_reply,
            reminded: date("tasks.reminded", reminded)?,
            repeat_from: date("tasks.repeat_from", repeat_from)?,
            steps: Vec::new(),
        })
    })())
}

fn read_tasks(conn: &Connection, filter: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Task>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM tasks {filter} ORDER BY created_at, id"
    ))?;
    let mut tasks = stmt
        .query_map(args, to_task)?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    if tasks.is_empty() {
        return Ok(tasks);
    }
    let mut steps: HashMap<i64, Vec<Step>> = HashMap::new();
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT task_id, id, title, done FROM task_steps \
         WHERE task_id IN (SELECT id FROM tasks {filter}) ORDER BY task_id, position, id"
    ))?;
    let rows = stmt.query_map(args, |row| {
        Ok((
            row.get::<_, i64>(0)?,
            Step {
                id: row.get(1)?,
                title: row.get(2)?,
                done: row.get(3)?,
            },
        ))
    })?;
    for row in rows {
        let (task, step) = row?;
        steps.entry(task).or_default().push(step);
    }
    for task in &mut tasks {
        task.steps = steps.remove(&task.id).unwrap_or_default();
    }
    Ok(tasks)
}

/// Every task, with its steps, oldest first.
pub fn tasks(conn: &Connection) -> Result<Vec<Task>> {
    read_tasks(conn, "", &[])
}

/// The tasks made from messages of one conversation.
pub fn for_thread(conn: &Connection, account_id: AccountId, thread_id: &str) -> Result<Vec<Task>> {
    read_tasks(
        conn,
        "WHERE account_id = ?1 AND thread_id = ?2",
        params![account_id, thread_id],
    )
}

/// The conversations that have a task still open, for the list's task mark.
pub fn open_threads(conn: &Connection) -> Result<Vec<(AccountId, String)>> {
    Ok(conn
        .prepare_cached(
            "SELECT DISTINCT account_id, thread_id FROM tasks \
             WHERE account_id IS NOT NULL AND done_at IS NULL",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// The tasks due from `first` to `last`, both included, for the calendar.
pub fn between(conn: &Connection, first: NaiveDate, last: NaiveDate) -> Result<Vec<Task>> {
    let (first, last) = (
        first.format(DATE).to_string(),
        last.format(DATE).to_string(),
    );
    read_tasks(conn, "WHERE due BETWEEN ?1 AND ?2", params![first, last])
}

/// How many open tasks are due on `today` or before, for the badge.
pub fn due_count(conn: &Connection, today: NaiveDate) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM tasks WHERE done_at IS NULL AND due <= ?1",
        params![today.format(DATE).to_string()],
        |row| row.get(0),
    )?)
}

/// The task's own columns, in the order of [`NAMES`].
fn values(task: &Task) -> rusqlite::ParamsFromIter<Vec<Value>> {
    let link = task.link.as_ref();
    let text = |t: Option<String>| t.map_or(Value::Null, Value::Text);
    let day = |d: Option<NaiveDate>| text(d.map(|d| d.format(DATE).to_string()));
    rusqlite::params_from_iter(vec![
        Value::Integer(task.list_id),
        Value::Text(task.title.clone()),
        Value::Text(task.notes.clone()),
        day(task.due),
        text(task.remind.map(|t| t.format(CLOCK).to_string())),
        text(task.repeat.map(|r| r.as_str().to_string())),
        task.done_at.map_or(Value::Null, Value::Integer),
        Value::Integer(task.created_at),
        link.and_then(|l| l.account_id)
            .map_or(Value::Null, Value::Integer),
        text(link.map(|l| l.thread_id.clone())),
        text(link.map(|l| l.message_id.clone())),
        text(link.and_then(|l| l.from.name.clone())),
        text(link.map(|l| l.from.email.clone())),
        text(link.map(|l| l.subject.clone())),
        text(link.map(|l| l.snippet.clone())),
        Value::Integer(task.done_on_reply.into()),
        day(task.reminded),
        day(task.repeat_from),
        link.and_then(|l| l.sent_at)
            .map_or(Value::Null, Value::Integer),
        Value::Integer(link.is_some_and(|l| l.outgoing).into()),
    ])
}

const NAMES: &str = "list_id, title, notes, due, remind, repeat, done_at, created_at, account_id, \
     thread_id, message_id, from_name, from_email, subject, snippet, done_on_reply, reminded, \
     repeat_from, sent_at, outgoing";
/// `?9` is the account number; a number with no account behind it is stored as none.
const MARKS: &str = "?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, (SELECT id FROM accounts WHERE id = ?9), \
     ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20";

fn put_steps(conn: &Connection, task: &Task, id: i64) -> Result<()> {
    conn.execute("DELETE FROM task_steps WHERE task_id = ?1", params![id])?;
    for (position, step) in task.steps.iter().enumerate() {
        let step_id = (step.id != 0).then_some(step.id);
        conn.execute(
            "INSERT INTO task_steps (id, task_id, position, title, done) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![step_id, id, position as i64, step.title, step.done],
        )?;
    }
    Ok(())
}

/// Saves a task and its steps, in the order given. A task with id 0 is
/// new. Returns its id.
pub fn save(conn: &Connection, task: &Task) -> Result<i64> {
    let id = if task.id == 0 {
        conn.execute(
            &format!("INSERT INTO tasks ({NAMES}) VALUES ({MARKS})"),
            values(task),
        )?;
        conn.last_insert_rowid()
    } else {
        conn.execute(
            &format!(
                "UPDATE tasks SET ({NAMES}) = ({MARKS}) WHERE id = {}",
                task.id
            ),
            values(task),
        )?;
        task.id
    };
    put_steps(conn, task, id)?;
    Ok(id)
}

/// Deletes a task and its steps.
pub fn delete(conn: &Connection, id: i64) -> Result<Removed> {
    let tasks = read_tasks(conn, "WHERE id = ?1", params![id])?;
    conn.execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
    Ok(Removed { list: None, tasks })
}

/// Puts back what [`delete`] or [`delete_list`] took, under the same
/// numbers. A task whose account went in the meantime comes back unlinked
/// from it but keeps the words of its link.
pub fn restore(conn: &Connection, removed: Removed) -> Result<()> {
    if let Some(list) = &removed.list {
        conn.execute(
            "INSERT INTO task_lists (id, name, color, position) VALUES (?1, ?2, ?3, ?4)",
            params![list.id, list.name, list.color, list.position],
        )?;
    }
    for task in &removed.tasks {
        conn.execute(
            &format!(
                "INSERT INTO tasks (id, {NAMES}) VALUES ({}, {MARKS})",
                task.id
            ),
            values(task),
        )?;
        put_steps(conn, task, task.id)?;
    }
    Ok(())
}

/// What ticking a task did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticked {
    /// The next copy of a repeating task, as this tick saved it.
    pub next: Option<Task>,
}

/// Marks an open task done at `now`. A task that repeats gets its next
/// copy in the same step, due `next.0` and counting its repeats from
/// `next.1`. A task already done is left alone, so a second tick in a row
/// makes no second copy.
pub fn tick(
    conn: &Connection,
    id: i64,
    now: EpochMillis,
    next: Option<(NaiveDate, NaiveDate)>,
) -> Result<Ticked> {
    let changed = conn.execute(
        "UPDATE tasks SET done_at = ?2 WHERE id = ?1 AND done_at IS NULL",
        params![id, now],
    )?;
    let mut made = None;
    if changed == 1
        && let Some((due, from)) = next
        && let Some(mut copy) = read_tasks(conn, "WHERE id = ?1", params![id])?.pop()
    {
        copy.id = 0;
        copy.due = Some(due);
        copy.repeat_from = Some(from);
        copy.done_at = None;
        copy.created_at = now;
        copy.reminded = None;
        for step in &mut copy.steps {
            step.id = 0;
            step.done = false;
        }
        copy.id = save(conn, &copy)?;
        made = read_tasks(conn, "WHERE id = ?1", params![copy.id])?.pop();
    }
    Ok(Ticked { next: made })
}

/// Takes a tick back: the task is open again, and the copy the tick made
/// goes only while it still equals what the tick made.
pub fn untick(conn: &Connection, id: i64, next: Option<&Task>) -> Result<()> {
    conn.execute("UPDATE tasks SET done_at = NULL WHERE id = ?1", params![id])?;
    if let Some(made) = next
        && read_tasks(conn, "WHERE id = ?1", params![made.id])?
            .pop()
            .as_ref()
            == Some(made)
    {
        conn.execute("DELETE FROM tasks WHERE id = ?1", params![made.id])?;
    }
    Ok(())
}

/// One field of a task, for changes and Undo that touch only what they name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field {
    Title(String),
    Notes(String),
    /// A new date also starts a repeat afresh and lets a reminder go again.
    Due(Option<NaiveDate>),
    Remind(Option<NaiveTime>),
    Repeat(Option<Repeat>),
    List(i64),
    DoneOnReply(bool),
    Steps(Vec<Step>),
    /// What a new date, reminder or repeat clears, for Undo to put back.
    Kept {
        repeat_from: Option<NaiveDate>,
        reminded: Option<NaiveDate>,
    },
}

/// The fields in which `after` differs from `before`, with `after`'s values.
pub fn diff(before: &Task, after: &Task) -> Vec<Field> {
    let mut found = Vec::new();
    if before.title != after.title {
        found.push(Field::Title(after.title.clone()));
    }
    if before.notes != after.notes {
        found.push(Field::Notes(after.notes.clone()));
    }
    if before.due != after.due {
        found.push(Field::Due(after.due));
    }
    if before.remind != after.remind {
        found.push(Field::Remind(after.remind));
    }
    if before.repeat != after.repeat {
        found.push(Field::Repeat(after.repeat));
    }
    if before.list_id != after.list_id {
        found.push(Field::List(after.list_id));
    }
    if before.done_on_reply != after.done_on_reply {
        found.push(Field::DoneOnReply(after.done_on_reply));
    }
    if before.steps != after.steps {
        found.push(Field::Steps(after.steps.clone()));
    }
    found
}

/// The fields that take the change from `before` to `after` back.
pub fn undo(before: &Task, after: &Task) -> Vec<Field> {
    let mut back = diff(after, before);
    if back
        .iter()
        .any(|f| matches!(f, Field::Due(_) | Field::Remind(_) | Field::Repeat(_)))
    {
        // Last, since each of those clears these when written.
        back.push(Field::Kept {
            repeat_from: before.repeat_from,
            reminded: before.reminded,
        });
    }
    back
}

/// Writes `fields` to task `id` and nothing else. A task ticked in the
/// meantime stays done.
pub fn set(conn: &Connection, id: i64, fields: &[Field]) -> Result<()> {
    let day = |d: &Option<NaiveDate>| d.map(|d| d.format(DATE).to_string());
    for field in fields {
        match field {
            Field::Title(t) => {
                conn.execute("UPDATE tasks SET title = ?2 WHERE id = ?1", params![id, t])?
            }
            Field::Notes(n) => {
                conn.execute("UPDATE tasks SET notes = ?2 WHERE id = ?1", params![id, n])?
            }
            Field::Due(d) => conn.execute(
                "UPDATE tasks SET due = ?2, reminded = NULL, repeat_from = NULL WHERE id = ?1",
                params![id, day(d)],
            )?,
            Field::Remind(r) => conn.execute(
                "UPDATE tasks SET remind = ?2, reminded = NULL WHERE id = ?1",
                params![id, r.map(|t| t.format(CLOCK).to_string())],
            )?,
            Field::Repeat(r) => conn.execute(
                "UPDATE tasks SET repeat = ?2, repeat_from = NULL WHERE id = ?1",
                params![id, r.map(Repeat::as_str)],
            )?,
            Field::List(l) => conn.execute(
                "UPDATE tasks SET list_id = ?2 WHERE id = ?1",
                params![id, l],
            )?,
            Field::DoneOnReply(on) => conn.execute(
                "UPDATE tasks SET done_on_reply = ?2 WHERE id = ?1",
                params![id, on],
            )?,
            Field::Kept {
                repeat_from,
                reminded,
            } => conn.execute(
                "UPDATE tasks SET repeat_from = ?2, reminded = ?3 WHERE id = ?1",
                params![id, day(repeat_from), day(reminded)],
            )?,
            Field::Steps(steps) => {
                conn.execute("DELETE FROM task_steps WHERE task_id = ?1", params![id])?;
                for (position, step) in steps.iter().enumerate() {
                    conn.execute(
                        "INSERT INTO task_steps (task_id, position, title, done) VALUES (?1, ?2, ?3, ?4)",
                        params![id, position as i64, step.title, step.done],
                    )?;
                }
                0
            }
        };
    }
    Ok(())
}

/// Sets the day a reminder last went up.
pub fn mark_reminded(conn: &Connection, id: i64, day: NaiveDate) -> Result<()> {
    conn.execute(
        "UPDATE tasks SET reminded = ?2 WHERE id = ?1",
        params![id, day.format(DATE).to_string()],
    )?;
    Ok(())
}

/// Deletes done tasks finished before `before`; open tasks never go.
pub fn prune_done(conn: &Connection, before: EpochMillis) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM tasks WHERE done_at IS NOT NULL AND done_at < ?1",
        params![before],
    )?)
}

/// Whether the conversation a task came from is still in the store. A
/// message deleted for good, or its account removed, leaves the task and
/// takes this to false.
pub fn thread_exists(conn: &Connection, account_id: AccountId, thread_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM messages WHERE account_id = ?1 AND thread_id = ?2)",
        params![account_id, thread_id],
        |row| row.get(0),
    )?)
}
