//! Task reminders as a run: it reads the tasks, posts what
//! [`reminders::plan`] says is due, records the day of each one the desktop
//! took, and holds the snoozes of this session. Each app gives it its own
//! notification service and calls it with its own timer. A reminder missed
//! while the app was closed posts once at the next start, if the task is
//! still open and due today.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use chrono::{Local, NaiveDate, TimeZone};
use futures::future::LocalBoxFuture;
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks as store;

use super::change::{self, Said};
use super::{reminders, words};
use crate::core::Core;

/// How long Snooze waits.
const SNOOZE: EpochMillis = 5 * 60 * 1000;

/// What a task's reminder offers. A click on it opens the task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Done,
    Snooze,
}

impl Button {
    pub const ALL: [Button; 2] = [Button::Done, Button::Snooze];

    pub fn label(self) -> String {
        match self {
            Button::Done => gettext("Mark Done"),
            Button::Snooze => gettext("Snooze 5 Minutes"),
        }
    }
}

/// A task's reminder, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub task: i64,
    /// Stable per task, so posting it again replaces it.
    pub id: String,
    pub title: String,
    /// Who the task's message is from, or nothing.
    pub body: String,
}

impl Notice {
    fn of(task: &store::Task) -> Notice {
        Notice {
            task: task.id,
            id: notice_id(task.id),
            title: fill(&gettext("Task: {title}"), &[("title", &task.title)]),
            body: task.link.as_ref().map(words::party_words).unwrap_or_default(),
        }
    }
}

/// The id a task's reminder goes up under.
pub fn notice_id(task: i64) -> String {
    format!("task-{task}")
}

/// The task a reminder's id names.
pub fn task_of(notice: &str) -> Option<i64> {
    notice.strip_prefix("task-")?.parse().ok()
}

/// Where the reminders go up.
pub trait Poster {
    /// Posts `notice` and answers whether the desktop took it.
    fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool>;
    /// Takes a reminder down by its id.
    fn withdraw(&self, id: &str);
}

pub struct TaskReminders<P> {
    core: Rc<Core>,
    poster: P,
    enabled: Cell<bool>,
    posted: RefCell<HashSet<i64>>,
    /// Tasks snoozed this run, and when each goes up again.
    snoozed: RefCell<HashMap<i64, EpochMillis>>,
    /// A check is under way. A second one would post the same task again
    /// before the first recorded it.
    checking: Cell<bool>,
}

impl<P: Poster> TaskReminders<P> {
    pub fn new(core: Rc<Core>, poster: P, enabled: bool) -> Self {
        TaskReminders {
            core,
            poster,
            enabled: Cell::new(enabled),
            posted: RefCell::default(),
            snoozed: RefCell::default(),
            checking: Cell::new(false),
        }
    }

    /// Takes down this session's notices when Tasks is turned off.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.set(enabled);
        if !enabled {
            for id in self.posted.take() {
                self.poster.withdraw(&notice_id(id));
            }
        }
    }

    /// Posts the reminders due at `now` and says when to look again. A call
    /// while a check runs answers nothing.
    pub async fn check(&self, now: EpochMillis) -> Option<EpochMillis> {
        if !self.enabled.get() || self.checking.replace(true) {
            return None;
        }
        let next = self.post_due(now).await;
        self.checking.set(false);
        next
    }

    async fn post_due(&self, now: EpochMillis) -> Option<EpochMillis> {
        let tasks = self.core.read(store::tasks).await.ok()?;
        let today = day_at(now)?;
        let snoozed = self.snoozed.borrow().clone();
        let plan = reminders::plan(&tasks, &snoozed, now, &Local);
        for id in plan.post {
            if !self.enabled.get() {
                return None;
            }
            let Some(task) = tasks.iter().find(|t| t.id == id) else {
                continue;
            };
            if !self.poster.post(Notice::of(task)).await {
                continue;
            }
            if !self.enabled.get() {
                self.poster.withdraw(&notice_id(id));
                return None;
            }
            self.posted.borrow_mut().insert(id);
            // A snooze pressed on the notice while it went up stays.
            if self.snoozed.borrow().get(&id) == snoozed.get(&id) {
                self.snoozed.borrow_mut().remove(&id);
            }
            let marked = self
                .core
                .write(move |c| store::mark_reminded(c, id, today))
                .await;
            if let Err(err) = marked {
                tracing::warn!(%err, "could not record the task reminder");
            }
        }
        plan.next
    }

    /// Takes the reminder down and puts it up again in five minutes. The app
    /// checks again after it, for the next wake.
    pub fn snooze(&self, task: i64, now: EpochMillis) {
        self.posted.borrow_mut().remove(&task);
        self.poster.withdraw(&notice_id(task));
        self.snoozed.borrow_mut().insert(task, now + SNOOZE);
    }

    /// Mark Done: takes the reminder down and ticks the task. `None` when it
    /// was done or gone already.
    pub async fn done(&self, task: i64, now: EpochMillis) -> Option<Said> {
        self.posted.borrow_mut().remove(&task);
        self.poster.withdraw(&notice_id(task));
        let today = day_at(now)?;
        let ticked = self
            .core
            .write(move |c| change::tick(c, task, today, now))
            .await;
        match ticked {
            Ok(found) => found.map(|(_, said)| said),
            Err(err) => {
                tracing::warn!(%err, "could not tick the task from its reminder");
                None
            }
        }
    }
}

fn day_at(now: EpochMillis) -> Option<NaiveDate> {
    Some(Local.timestamp_millis_opt(now).earliest()?.date_naive())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_is_named_for_its_task() {
        assert_eq!(task_of(&notice_id(7)), Some(7));
        assert_eq!(task_of("event-reminder/1/primary/call/0/10"), None);
        assert_eq!(task_of("{\"call\":1}"), None);
    }

    #[test]
    fn it_says_the_task_and_offers_mark_done_and_snooze() {
        let mut task = store::Task::new(1, "Pay the bill", 0);
        task.id = 4;
        let notice = Notice::of(&task);
        assert_eq!((notice.title.as_str(), notice.body.as_str()), ("Task: Pay the bill", ""));
        assert_eq!(
            Button::ALL.map(Button::label),
            ["Mark Done", "Snooze 5 Minutes"]
        );
    }
}
