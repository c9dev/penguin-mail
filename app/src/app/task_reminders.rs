//! Task reminders: a task with a time posts a notice when the time comes on
//! its day, with Mark Done and Snooze, and a click opens it. One missed
//! while the app was closed posts once at the next start, if the task is
//! still open and due today.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use chrono::Local;
use gtk::{gio, glib};
use mailrs_client::tasks::{Replied, reminders, repeat, tick_replied};
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks as store;
use mailrs_sync::now_millis;

use super::App;
use crate::ui::window::Notice;

/// How long Snooze waits.
const SNOOZE: EpochMillis = 5 * 60 * 1000;

thread_local! {
    /// Tasks snoozed this run, and when each goes up again.
    static SNOOZED: RefCell<HashMap<i64, EpochMillis>> = RefCell::default();
}

impl App {
    /// Registers the actions a task reminder offers. The first check runs
    /// with the event reminders', which also set the timer for both.
    pub(super) fn start_task_reminders(self: &Rc<Self>) {
        self.install_task_actions();
    }

    /// Posts the reminders that are due, records the day for each, tells the
    /// Tasks page the day may have turned, and says when to look again.
    pub(crate) async fn post_task_reminders(self: &Rc<Self>) -> Option<EpochMillis> {
        let now = now_millis();
        let tasks = self.core.read(store::tasks).await.ok()?;
        let snoozed = SNOOZED.with_borrow(Clone::clone);
        let plan = reminders::plan(&tasks, &snoozed, now, &Local);
        let today = Local::now().date_naive();
        for id in plan.post {
            let Some(task) = tasks.iter().find(|t| t.id == id) else {
                continue;
            };
            let body = task
                .link
                .as_ref()
                .map(mailrs_client::tasks::words::party_words)
                .unwrap_or_default();
            let title = fill(&gettext("Task: {title}"), &[("title", &task.title)]);
            if self.notifications.task_reminder(id, &title, &body).await {
                SNOOZED.with_borrow_mut(|s| s.remove(&id));
                if let Err(err) = self
                    .core
                    .write(move |c| store::mark_reminded(c, id, today))
                    .await
                {
                    tracing::warn!(%err, "could not record the task reminder");
                }
            }
        }
        let window = self.window.borrow().clone();
        if let Some(window) = window {
            window.tasks.day_may_have_turned();
        }
        plan.next
    }

    /// Ticks the tasks that waited for one of `replies`, with or without a
    /// window: a Send Later reply goes out from the tray too. The window
    /// says so and offers Undo.
    pub(super) async fn tasks_answered(self: &Rc<Self>, replies: Vec<Replied>) {
        if replies.is_empty() {
            return;
        }
        let today = Local::now().date_naive();
        match self
            .core
            .write(move |c| tick_replied(c, &replies, today, now_millis()))
            .await
        {
            Ok(done) if done.is_empty() => {}
            Ok(done) => self.tell_window(Notice::TasksAnswered(done)),
            Err(err) => tracing::warn!(%err, "could not tick the tasks a reply finished"),
        }
    }

    fn install_task_actions(self: &Rc<Self>) {
        let add = |name: &str, run: fn(&Rc<App>, i64)| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, parameter| {
                let id = parameter
                    .and_then(|p| p.get::<String>())
                    .and_then(|t| t.parse().ok());
                if let (Some(app), Some(id)) = (weak.upgrade(), id) {
                    run(&app, id);
                }
            });
            self.gio.add_action(&action);
        };
        add("show-task", |app, id| app.show_window().show_task_by_id(id));
        add("snooze-task", |app, id| {
            app.notifications.withdraw(&format!("task-{id}"));
            SNOOZED.with_borrow_mut(|s| {
                s.insert(id, now_millis() + SNOOZE);
            });
            app.check_event_reminders();
        });
        add("done-task", |app, id| {
            app.notifications.withdraw(&format!("task-{id}"));
            let app = Rc::clone(app);
            glib::spawn_future_local(async move {
                let today = Local::now().date_naive();
                let found = app.core.read(store::tasks).await.unwrap_or_default();
                if let Some(task) = found.into_iter().find(|t| t.id == id && !t.is_done()) {
                    let next = repeat::next_copy(&task, today);
                    let _ = app
                        .core
                        .write(move |c| store::tick(c, id, now_millis(), next).map(|_| ()))
                        .await;
                    if let Some(window) = app.window.borrow().as_ref() {
                        window.tasks.reload();
                    }
                }
            });
        });
    }
}
