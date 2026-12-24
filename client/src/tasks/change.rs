//! The changes the Tasks page, a reminder, the calendar's rings and a reply
//! make, each written in one step with the words that say it and the steps
//! Undo takes.

use chrono::NaiveDate;
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::Result;
use mailrs_store::tasks::{self as store, List, Task};
use rusqlite::Connection;

use super::{Done, Undo, list_for, page, repeat, words};

/// What a change says and how it is taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub words: String,
    /// The steps of Undo, in order; none offers no Undo.
    pub undo: Vec<Undo>,
}

fn titled(words: &str, title: &str) -> String {
    fill(words, &[("title", title)])
}

/// Runs the steps of an Undo.
pub fn take_back(conn: &Connection, undo: Vec<Undo>) -> Result<()> {
    undo.into_iter().try_for_each(|step| step.run(conn))
}

/// Saves a new task, on the first list when its own is not there. The first
/// list of all is made with the first task.
pub fn make(conn: &Connection, mut task: Task) -> Result<Said> {
    if !store::lists(conn)?.iter().any(|l| l.id == task.list_id) {
        task.list_id = list_for(conn, None, &gettext("Tasks"))?;
    }
    let id = store::save(conn, &task)?;
    Ok(Said {
        words: titled(&gettext("Added “{title}”"), &task.title),
        undo: vec![Undo::Remove(id)],
    })
}

/// Writes the fields in which `after` differs from `before`, and returns
/// the step that puts only those back, so a note typed or a tick made since
/// is never lost. Undo also puts back what a new date, reminder or repeat
/// cleared.
pub fn edit(conn: &Connection, before: &Task, after: &Task) -> Result<Undo> {
    store::set(conn, after.id, &store::diff(before, after))?;
    Ok(Undo::Set(after.id, store::undo(before, after)))
}

/// Moves `task` to `due`.
pub fn move_to(
    conn: &Connection,
    task: &Task,
    due: Option<NaiveDate>,
    today: NaiveDate,
) -> Result<Said> {
    let mut after = task.clone();
    after.due = due;
    Ok(Said {
        words: words::moved_words(&task.title, due, today),
        undo: vec![edit(conn, task, &after)?],
    })
}

/// Moves every one of `late` to today.
pub fn all_to_today(conn: &Connection, late: &[Task], today: NaiveDate) -> Result<Said> {
    let mut undo = Vec::new();
    for task in late {
        let mut after = task.clone();
        after.due = Some(today);
        undo.push(edit(conn, task, &after)?);
    }
    Ok(Said {
        words: fill_plural(
            "Moved {count} task to today",
            "Moved {count} tasks to today",
            late.len(),
            &[("count", &late.len().to_string())],
        ),
        undo,
    })
}

/// Ticks task `id`, and saves the next copy of one that repeats. `None` for
/// a task that is gone or done already.
pub fn tick(
    conn: &Connection,
    id: i64,
    today: NaiveDate,
    now: EpochMillis,
) -> Result<Option<(Option<Task>, Said)>> {
    let Some(task) = store::tasks(conn)?
        .into_iter()
        .find(|t| t.id == id && !t.is_done())
    else {
        return Ok(None);
    };
    let next = store::tick(conn, id, now, repeat::next_copy(&task, today))?.next;
    let said = Said {
        words: titled(&gettext("Done: “{title}”"), &task.title),
        undo: vec![Undo::Untick(id, next.clone().map(Box::new))],
    };
    Ok(Some((next, said)))
}

/// Deletes `task`.
pub fn delete(conn: &Connection, task: &Task) -> Result<Said> {
    let removed = store::delete(conn, task.id)?;
    Ok(Said {
        words: titled(&gettext("Deleted “{title}”"), &task.title),
        undo: vec![Undo::Restore(removed)],
    })
}

/// Makes a list called `name`, in the next color of the palette.
pub fn new_list(conn: &Connection, name: &str) -> Result<i64> {
    let color = page::hue_color(store::lists(conn)?.len()).to_string();
    store::save_list(
        conn,
        &List {
            id: 0,
            name: name.trim().to_string(),
            color,
            position: 0,
        },
    )
}

/// Gives `list` another name.
pub fn rename_list(conn: &Connection, list: &List, name: &str) -> Result<Said> {
    let name = name.trim();
    let after = List {
        name: name.to_string(),
        ..list.clone()
    };
    store::save_list(conn, &after)?;
    Ok(Said {
        words: fill(&gettext("Renamed to “{name}”"), &[("name", name)]),
        undo: Vec::new(),
    })
}

/// Gives `list` the palette color at `hue`.
pub fn color_list(conn: &Connection, list: &List, hue: usize) -> Result<()> {
    let after = List {
        color: page::hue_color(hue).to_string(),
        ..list.clone()
    };
    store::save_list(conn, &after).map(drop)
}

/// Deletes `list` with every task on it.
pub fn delete_list(conn: &Connection, list: &List) -> Result<Said> {
    let removed = store::delete_list(conn, list.id)?;
    Ok(Said {
        words: fill(
            &gettext("Deleted the list “{name}”"),
            &[("name", &list.name)],
        ),
        undo: vec![Undo::Restore(removed)],
    })
}

/// What the window says when a reply that went out ticked `done`.
pub fn answered(done: Vec<Done>) -> Option<Said> {
    let words = match done.as_slice() {
        [] => return None,
        [(task, _)] => fill(&gettext("Sent. Task done: {task}"), &[("task", &task.title)]),
        many => fill_plural(
            "Sent. {count} task done",
            "Sent. {count} tasks done",
            many.len(),
            &[("count", &many.len().to_string())],
        ),
    };
    let undo = done
        .into_iter()
        .map(|(task, next)| Undo::Untick(task.id, next.map(Box::new)))
        .collect();
    Some(Said { words, undo })
}
