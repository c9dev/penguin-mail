//! The tools for the tasks kept on this computer. A change runs at once
//! and offers Undo in the window, as the Tasks page does; only a delete
//! asks first.

use chrono::{Local, NaiveDate, NaiveTime};
use mailrs_store::tasks::{self as store, Field, List, Repeat, Step, Task};
use mailrs_store::{bookings, messages};

use super::*;
use crate::tasks::{self, Undo, repeat};

/// The longest title the Tasks page lets a person type.
const TITLE_CHARS: usize = 300;

/// The word that clears a field a task may do without.
const NONE: &str = "none";

fn day(text: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| format!("Could not read the day {text}; use YYYY-MM-DD."))
}

fn clock(text: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(text, "%H:%M")
        .map_err(|_| format!("Could not read the time {text}; use HH:MM."))
}

fn repeats(text: &str) -> Result<Repeat, String> {
    text.parse()
        .map_err(|()| format!("Unknown repeat {text}; use daily, weekly, monthly, or yearly."))
}

/// What `key` asks for: nothing when it is left out, `Some(None)` to clear
/// the field, or its value.
fn given<T>(
    input: &Value,
    key: &str,
    read: impl Fn(&str) -> Result<T, String>,
) -> Result<Option<Option<T>>, String> {
    text(input, key)
        .map(|said| match said.as_str() {
            NONE => Ok(None),
            said => read(said).map(Some),
        })
        .transpose()
}

fn title_of(input: &Value) -> Option<String> {
    text(input, "title").map(|t| t.chars().take(TITLE_CHARS).collect())
}

fn steps_of(input: &Value) -> Option<Vec<Step>> {
    let steps = input.get("steps")?.as_array()?;
    Some(
        steps
            .iter()
            .filter_map(|step| {
                Some(Step {
                    id: 0,
                    title: text(step, "title")?,
                    done: flag(step, "done").unwrap_or(false),
                })
            })
            .collect(),
    )
}

/// Writes what `input` gives over `task`, all but its list and its tick.
fn change(task: &mut Task, input: &Value) -> Result<(), String> {
    if let Some(title) = title_of(input) {
        task.title = title;
    }
    if let Some(notes) = input.get("notes").and_then(Value::as_str) {
        task.notes = notes.trim().to_string();
    }
    if let Some(due) = given(input, "due", day)? {
        task.due = due;
    }
    if let Some(remind) = given(input, "remind", clock)? {
        task.remind = remind;
    }
    if let Some(repeat) = given(input, "repeat", repeats)? {
        task.repeat = repeat;
    }
    if let Some(steps) = steps_of(input) {
        task.steps = steps;
    }
    if let Some(on) = flag(input, "done_on_reply") {
        if on && task.link.is_none() {
            return Err("Only a task made from a message can tick itself on a reply.".into());
        }
        task.done_on_reply = on;
    }
    if task.remind.is_some() && task.due.is_none() {
        return Err("A reminder time needs a due day too.".into());
    }
    Ok(())
}

impl<A: Accounts> Tools<A> {
    fn task_json(&self, task: &Task, lists: &[List]) -> Value {
        let date = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
        let mut row = json!({
            "id": task.id,
            "title": task.title,
            "list": lists.iter().find(|l| l.id == task.list_id).map(|l| &l.name),
            "due": task.due.map(date),
            "remind": task.remind.map(|t| t.format("%H:%M").to_string()),
            "repeat": task.repeat.map(Repeat::as_str),
            "done": task.is_done(),
        });
        if let Some(at) = task.done_at {
            row["done_at"] = json!(local_text(at));
        }
        if !task.notes.is_empty() {
            row["notes"] = json!(task.notes);
        }
        if !task.steps.is_empty() {
            row["steps"] = task
                .steps
                .iter()
                .map(|s| json!({"title": s.title, "done": s.done}))
                .collect();
        }
        if let Some(link) = &task.link {
            row["message"] = json!({
                "account": link.account_id.map(|id| self.email_of(id)),
                "thread_id": link.thread_id,
                "message_id": link.message_id,
                "with": link.from.email,
                "subject": link.subject,
            });
            row["done_on_reply"] = json!(task.done_on_reply);
        }
        row
    }

    pub(super) async fn list_tasks(&self, input: &Value) -> ToolResult {
        let limit = input
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let status = text(input, "status").unwrap_or_else(|| "open".into());
        let by = text(input, "due_by").map(|d| day(&d)).transpose()?;
        let (lists, mut found) = self
            .read(|c| Ok((store::lists(c)?, store::tasks(c)?)))
            .await?;
        if let Some(name) = text(input, "list") {
            let list = tasks::list_named(&lists, &name)
                .ok_or_else(|| format!("There is no task list {name}."))?
                .id;
            found.retain(|t| t.list_id == list);
        }
        found.retain(|t| match status.as_str() {
            "done" => t.is_done(),
            "all" => true,
            _ => !t.is_done(),
        });
        if let Some(by) = by {
            found.retain(|t| t.due.is_some_and(|due| due <= by));
        }
        // Soonest first, tasks with no day last.
        found.sort_by_key(|t| (t.is_done(), t.due.is_none(), t.due, t.id));
        let total = found.len();
        found.truncate(limit);
        Ok(json!({
            "today": Local::now().format("%Y-%m-%d").to_string(),
            "lists": lists.iter().map(|l| &l.name).collect::<Vec<_>>(),
            "total": total,
            "tasks": found.iter().map(|t| self.task_json(t, &lists)).collect::<Vec<_>>(),
        }))
    }

    /// The task `id` as the store holds it, with every list.
    async fn task_and_lists(&self, id: i64) -> Result<(Task, Vec<List>), String> {
        let (task, lists) = self
            .read(move |c| {
                let task = store::tasks(c)?.into_iter().find(|t| t.id == id);
                Ok((task, store::lists(c)?))
            })
            .await?;
        Ok((task.ok_or("There is no task with that id.")?, lists))
    }

    pub(super) async fn create_task(&self, input: &Value) -> ToolResult {
        let now = Local::now().timestamp_millis();
        let mut task = Task::new(0, "", now);
        if let Some(message) = input.get("message") {
            let account_id = self.account_named(&required(message, "account")?)?.id;
            let id = required(message, "message_id")?;
            let (meta, booking) = self
                .read(move |c| {
                    let meta = messages::by_ids(c, account_id, std::slice::from_ref(&id))?.pop();
                    let booking = bookings::for_message(c, account_id, &id)?
                        .into_iter()
                        .next()
                        .map(|row| row.booking);
                    Ok((meta, booking))
                })
                .await?;
            let meta = meta.ok_or("That message is not on this computer; open it first.")?;
            let suggested = tasks::suggest::from_message(&meta, booking.as_ref());
            task.title = suggested.title.chars().take(TITLE_CHARS).collect();
            task.due = suggested.due;
            task.done_on_reply = suggested.done_on_reply;
            task.link = Some(tasks::link_to(&meta));
        }
        change(&mut task, input)?;
        if task.title.trim().is_empty() {
            return Err("`title` is missing".into());
        }
        let (named, first) = (text(input, "list"), gettext("Tasks"));
        let (task, lists) = self
            .write(move |c| {
                task.list_id = tasks::list_for(c, named.as_deref(), &first)?;
                task.id = store::save(c, &task)?;
                Ok((task, store::lists(c)?))
            })
            .await?;
        self.effects.tasks_changed(
            fill(&gettext("Added “{title}”"), &[("title", &task.title)]),
            vec![Undo::Remove(task.id)],
        );
        Ok(json!({"created": self.task_json(&task, &lists)}))
    }

    pub(super) async fn update_task(&self, input: &Value) -> ToolResult {
        let id = task_id(input)?;
        let (before, _) = self.task_and_lists(id).await?;
        let mut after = before.clone();
        change(&mut after, input)?;
        let done = flag(input, "done").filter(|done| *done != before.is_done());
        let (named, first) = (text(input, "list"), gettext("Tasks"));
        let (today, now) = (Local::now().date_naive(), Local::now().timestamp_millis());
        let (undo, task, lists) = self
            .write(move |c| {
                if named.is_some() {
                    after.list_id = tasks::list_for(c, named.as_deref(), &first)?;
                }
                // Only the fields that changed are written, and Undo puts
                // back only those, as a change on the Tasks page does.
                let (forward, back): (Vec<Field>, _) =
                    (store::diff(&before, &after), store::undo(&before, &after));
                let mut undo = Vec::new();
                if !forward.is_empty() {
                    store::set(c, id, &forward)?;
                    undo.push(Undo::Set(id, back));
                }
                match (done, before.done_at) {
                    (Some(true), _) => {
                        // A new date or repeat starts the count afresh.
                        if (after.due, after.repeat) != (before.due, before.repeat) {
                            after.repeat_from = None;
                        }
                        let next = repeat::next_copy(&after, today);
                        let ticked = store::tick(c, id, now, next)?;
                        undo.push(Undo::Untick(id, ticked.next.map(Box::new)));
                    }
                    (Some(false), Some(at)) => {
                        store::untick(c, id, None)?;
                        undo.push(Undo::Tick(id, at));
                    }
                    _ => {}
                }
                // The last change is the first one Undo takes back.
                undo.reverse();
                let task = store::tasks(c)?.into_iter().find(|t| t.id == id);
                Ok((undo, task, store::lists(c)?))
            })
            .await?;
        let task = task.ok_or("There is no task with that id.")?;
        if undo.is_empty() {
            return Ok(json!({"unchanged": self.task_json(&task, &lists)}));
        }
        let next = undo.iter().find_map(|u| match u {
            Undo::Untick(_, Some(next)) => Some(self.task_json(next, &lists)),
            _ => None,
        });
        let words = match done {
            Some(true) => gettext("Done: “{title}”"),
            _ => gettext("Changed “{title}”"),
        };
        self.effects
            .tasks_changed(fill(&words, &[("title", &task.title)]), undo);
        let mut result = json!({"changed": self.task_json(&task, &lists)});
        if let Some(next) = next {
            result["next"] = next;
        }
        Ok(result)
    }

    pub(super) async fn delete_task<'a>(&'a self, input: &'a Value) -> Result<Plan<'a>, String> {
        let id = task_id(input)?;
        let (task, _) = self.task_and_lists(id).await?;
        let question = fill(
            &gettext("Delete the task “{title}”?"),
            &[("title", &task.title)],
        );
        Ok(Plan::ask(question, async move {
            let removed = self.write(move |c| store::delete(c, id)).await?;
            self.effects.tasks_changed(
                fill(&gettext("Deleted “{title}”"), &[("title", &task.title)]),
                vec![Undo::Restore(removed)],
            );
            Ok(json!({"deleted": task.title}))
        }))
    }
}

fn task_id(input: &Value) -> Result<i64, String> {
    input
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| "`id` is missing".to_string())
}
