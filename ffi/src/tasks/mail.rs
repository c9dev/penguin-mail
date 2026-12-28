//! Tasks beside the mail: New Task on a message, the strip of each open
//! task over its conversation, and the conversations whose rows carry the
//! mark.

use std::rc::Rc;

use chrono::NaiveDate;
use futures::future::LocalBoxFuture;
use mailrs_client::tasks::change;
use mailrs_client::tasks::from_mail::FromMail;
use mailrs_client::tasks::page;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks as store;

use super::records::{TaskThreadData, date_text, day_of, tick_words};
use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// A day New Task offers, "YYYY-MM-DD", or none for No date.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskDayData {
    pub label: String,
    pub day: Option<String>,
}

/// A list New Task can put the task on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskListChoiceData {
    pub id: i64,
    pub name: String,
}

/// What New Task opens with, read from a message.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewTaskData {
    /// The message it was read from. `add_task` with it links that one, though
    /// a reply arrives meanwhile.
    pub message: String,
    pub title: String,
    pub days: Vec<TaskDayData>,
    /// The day chosen to begin with.
    pub day: Option<String>,
    /// Where that day came from.
    pub why: Option<String>,
    /// Empty before the first list is made, which the first task does.
    pub lists: Vec<TaskListChoiceData>,
}

/// One open task made from the conversation on screen.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskStripData {
    pub id: i64,
    pub title: String,
    pub color: String,
    /// "Due Tomorrow · Work".
    pub sub: String,
    pub tick_help: String,
    pub tick_name: String,
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

impl Owned {
    async fn new_task(&self, key: ThreadKey) -> Option<NewTaskData> {
        if !self.settings.settings().tasks_enabled {
            return None;
        }
        let found = self
            .core
            .read(move |c| {
                let from =
                    FromMail::read(c, key.account, &key.thread_id, key.message_id.as_deref())?;
                Ok((from, store::lists(c)?))
            })
            .await;
        let (from, lists) = found.ok()?;
        let from = from?;
        let suggested = from.suggested;
        Some(NewTaskData {
            message: from.link.message_id,
            days: page::new_task_days(suggested.due, today())
                .into_iter()
                .map(|(label, day)| TaskDayData {
                    label,
                    day: day.map(date_text),
                })
                .collect(),
            title: suggested.title,
            day: suggested.due.map(date_text),
            why: suggested.why,
            lists: lists
                .into_iter()
                .map(|l| TaskListChoiceData {
                    id: l.id,
                    name: l.name,
                })
                .collect(),
        })
    }

    async fn add_task(
        &self,
        key: ThreadKey,
        title: String,
        day: Option<String>,
        list: i64,
    ) -> bool {
        if !self.settings.settings().tasks_enabled {
            return false;
        }
        let Some(due) = day_of(day) else { return false };
        let now = mailrs_sync::now_millis();
        let made = self
            .core
            .write(move |c| {
                let from =
                    FromMail::read(c, key.account, &key.thread_id, key.message_id.as_deref())?;
                let task = from.and_then(|from| from.task(&title, due, list, now));
                task.map(|task| change::make(c, task)).transpose()
            })
            .await;
        match made {
            Ok(Some(said)) => {
                self.offer_task_undo(said);
                true
            }
            Ok(None) => false,
            Err(err) => {
                self.tasks_failed(&err.to_string());
                false
            }
        }
    }

    /// Ticks a task from its strip or from the calendar, and offers Undo in
    /// the main window. True when it was open.
    pub(crate) async fn tick_task(&self, id: i64) -> bool {
        if !self.settings.settings().tasks_enabled {
            return false;
        }
        let (today, now) = (today(), mailrs_sync::now_millis());
        let ticked = self
            .core
            .write(move |c| change::tick(c, id, today, now))
            .await;
        match ticked {
            Ok(Some((_, said))) => {
                self.offer_task_undo(said);
                true
            }
            Ok(None) => false,
            Err(err) => {
                self.tasks_failed(&err.to_string());
                false
            }
        }
    }

    /// Says an Undo that did not reach the store.
    pub(super) fn tasks_undo_failed(&self, reason: &str) {
        self.listener.changed(crate::EngineEvent::WriteFailed {
            message: fill(&gettext("Could not undo: {reason}"), &[("reason", reason)]),
        });
    }

    /// Says a change that did not reach the store.
    fn tasks_failed(&self, reason: &str) {
        self.listener.changed(crate::EngineEvent::WriteFailed {
            message: mailrs_client::tasks::run::not_saved(reason),
        });
    }
}

#[uniffi::export]
impl PenguinMail {
    /// What New Task opens with for the conversation `key`, or for the one
    /// message it names. None when the mail is gone.
    pub async fn new_task(&self, key: ThreadKey) -> Result<Option<NewTaskData>, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, _> {
            Box::pin(async move { owned.new_task(key).await })
        })
        .await
    }

    /// Makes the task, linked to that message. The main window says so with
    /// Undo. False without a name.
    pub async fn add_task(
        &self,
        key: ThreadKey,
        title: String,
        day: Option<String>,
        list: i64,
    ) -> Result<bool, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, _> {
            Box::pin(async move { owned.add_task(key, title, day, list).await })
        })
        .await
    }

    /// Ticks a task from the strip over a conversation or from the
    /// calendar. The main window says so with Undo.
    pub async fn tick_task(&self, id: i64) -> Result<bool, FfiError> {
        self.run(move |owned: Rc<Owned>| -> LocalBoxFuture<'static, _> {
            Box::pin(async move { owned.tick_task(id).await })
        })
        .await
    }

    /// The open tasks made from the conversation `key`.
    pub async fn task_strips(&self, key: ThreadKey) -> Result<Vec<TaskStripData>, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, _> {
            Box::pin(async move {
                if !owned.settings.settings().tasks_enabled {
                    return Vec::new();
                }
                let found = owned
                    .core
                    .read(move |c| {
                        Ok((
                            store::for_thread(c, key.account, &key.thread_id)?,
                            store::lists(c)?,
                        ))
                    })
                    .await;
                let (tasks, lists) = found.unwrap_or_default();
                page::strips(&tasks, &lists, today())
                    .into_iter()
                    .map(|(task, strip)| {
                        let (tick_help, tick_name) = tick_words(task);
                        TaskStripData {
                            id: strip.id,
                            title: strip.title,
                            color: page::hue_color(strip.hue).to_string(),
                            sub: strip.sub,
                            tick_help,
                            tick_name,
                        }
                    })
                    .collect()
            })
        })
        .await
    }

    /// The conversations with a task still open, whose rows carry the mark.
    pub async fn task_threads(&self) -> Result<Vec<TaskThreadData>, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, _> {
            Box::pin(async move {
                if !owned.settings.settings().tasks_enabled {
                    return Vec::new();
                }
                let found = owned.core.read(store::open_threads).await;
                found
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(account, thread)| TaskThreadData { account, thread })
                    .collect()
            })
        })
        .await
    }
}
