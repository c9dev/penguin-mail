//! Task reminders as a run: it reads the tasks, posts what
//! [`reminders::plan`] says is due, records the day of each one the desktop
//! took, and holds the snoozes of this session. Each app gives it its own
//! notification service and calls it with its own timer. A reminder missed
//! while the app was closed posts once at the next start, if the task is
//! still open and due today.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
            snoozed: RefCell::default(),
            checking: Cell::new(false),
        }
    }

    /// Says whether Tasks is on. After turning it off,
    /// [`TaskReminders::take_down`] clears what is on screen.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.set(enabled);
    }

    /// Takes down every task's reminder, one from before a restart too,
    /// unless Tasks came back on meanwhile.
    pub async fn take_down(&self) {
        let tasks = self.core.read(store::tasks).await.unwrap_or_default();
        if self.enabled.get() {
            return;
        }
        for task in tasks {
            self.poster.withdraw(&notice_id(task.id));
        }
    }

    /// Posts the reminders due at `now` and says when to look again. A call
    /// while a check runs answers nothing. With Tasks off none is due, and
    /// midnight still comes, as the calendar moves on with this check.
    pub async fn check(&self, now: EpochMillis) -> Option<EpochMillis> {
        if !self.enabled.get() {
            return reminders::plan(&[], &HashMap::new(), now, &Local).next;
        }
        if self.checking.replace(true) {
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
        self.poster.withdraw(&notice_id(task));
        self.snoozed.borrow_mut().insert(task, now + SNOOZE);
    }

    /// Mark Done: takes the reminder down and ticks the task. `None` when it
    /// was done or gone already.
    pub async fn done(&self, task: i64, now: EpochMillis) -> Option<Said> {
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
    use futures::executor::block_on;

    use super::*;

    #[derive(Default)]
    struct Desk {
        posted: RefCell<Vec<i64>>,
        withdrawn: RefCell<Vec<String>>,
    }

    impl Poster for Rc<Desk> {
        fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool> {
            self.posted.borrow_mut().push(notice.task);
            Box::pin(async { true })
        }

        fn withdraw(&self, id: &str) {
            self.withdrawn.borrow_mut().push(id.to_string());
        }
    }

    #[test]
    fn off_posts_nothing_takes_the_rest_down_and_still_wakes_at_midnight() {
        let core = Core::open(true).expect("the demo core opens");
        let now = Local::now();
        let id = block_on(core.write(move |c| {
            let list = store::lists(c)?[0].id;
            let mut task = store::Task::new(list, "Pay the bill", 0);
            task.due = Some(now.date_naive());
            task.remind = Some(chrono::NaiveTime::MIN);
            store::save(c, &task)
        }))
        .expect("the task is written");
        let desk = Rc::new(Desk::default());
        let reminders = TaskReminders::new(core, Rc::clone(&desk), false);
        let now = now.timestamp_millis();

        let next = block_on(reminders.check(now)).expect("a next look");
        assert!(desk.posted.borrow().is_empty());
        assert_ne!(day_at(next), day_at(now), "midnight");
        assert_eq!(day_at(next - 1), day_at(now), "midnight");

        // It never posted this one: the run before it did.
        block_on(reminders.take_down());
        assert!(desk.withdrawn.borrow().contains(&notice_id(id)));

        reminders.set_enabled(true);
        desk.withdrawn.take();
        block_on(reminders.take_down());
        assert!(desk.withdrawn.borrow().is_empty(), "it is on again");
        block_on(reminders.check(now));
        assert!(desk.posted.borrow().contains(&id));
    }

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
