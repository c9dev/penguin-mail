//! Task reminders: a task with a time posts a notice when the time comes on
//! its day, with Mark Done and Snooze, and a click opens it. One missed
//! while the app was closed posts once at the next start, if the task is
//! still open and due today.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Local, Timelike};
use gtk::{gio, glib};
use mailrs_client::tasks::repeat;
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks as store;
use mailrs_sync::now_millis;

use super::App;

/// How long Snooze waits.
const SNOOZE: EpochMillis = 5 * 60 * 1000;

thread_local! {
    /// Tasks snoozed this run, and when each goes up again.
    static SNOOZED: RefCell<HashMap<i64, EpochMillis>> = RefCell::default();
}

impl App {
    pub(super) fn start_task_reminders(self: &Rc<Self>) {
        self.install_task_actions();
        self.check_task_reminders();
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(30, move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            app.check_task_reminders();
            glib::ControlFlow::Continue
        });
    }

    /// Posts the reminders that are due and records the day for each.
    pub(crate) fn check_task_reminders(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let now = Local::now();
            let (today, minute) = (now.date_naive(), now.hour() * 60 + now.minute());
            let due = this.core.read(store::tasks).await.unwrap_or_default();
            let ready: Vec<store::Task> = due
                .into_iter()
                .filter(|t| {
                    let snoozed = SNOOZED.with_borrow(|s| s.get(&t.id).copied());
                    if let Some(until) = snoozed {
                        return until <= now_millis();
                    }
                    !t.is_done()
                        && t.due == Some(today)
                        && t.reminded != Some(today)
                        && t.remind
                            .is_some_and(|r| r.hour() * 60 + r.minute() <= minute)
                })
                .collect();
            for task in ready {
                let body = task
                    .link
                    .as_ref()
                    .map(mailrs_client::tasks::words::party_words)
                    .unwrap_or_default();
                let title = fill(&gettext("Task: {title}"), &[("title", &task.title)]);
                if this
                    .notifications
                    .task_reminder(task.id, &title, &body)
                    .await
                {
                    SNOOZED.with_borrow_mut(|s| s.remove(&task.id));
                    let id = task.id;
                    if let Err(err) = this
                        .core
                        .write(move |c| store::mark_reminded(c, id, today))
                        .await
                    {
                        tracing::warn!(%err, "could not record the task reminder");
                    }
                }
            }
        });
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
