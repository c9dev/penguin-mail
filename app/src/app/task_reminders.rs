//! Task reminders on the desktop: the notices the shared run posts and the
//! three things one offers. What is due, the snoozes and the words are
//! [`mailrs_client::tasks::reminding`]'s; the event reminders' timer brings
//! the checks.

use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::Local;
use futures::future::LocalBoxFuture;
use gtk::{gio, glib};
use mailrs_client::tasks::reminding::{Notice, Poster, TaskReminders};
use mailrs_client::tasks::{Replied, tick_replied};
use mailrs_domain::EpochMillis;
use mailrs_sync::now_millis;

use super::App;

/// The desktop's notification service, as the run posts to it. It holds the
/// app weakly, since the app owns the run.
pub(super) struct GtkTaskPoster(pub(super) Weak<App>);

impl Poster for GtkTaskPoster {
    fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool> {
        Box::pin(async move {
            let Some(app) = self.0.upgrade() else {
                return false;
            };
            app.notifications.task_reminder(&notice).await
        })
    }

    fn withdraw(&self, id: &str) {
        if let Some(app) = self.0.upgrade() {
            app.notifications.withdraw(id);
        }
    }
}

pub(super) type GtkTaskReminders = TaskReminders<GtkTaskPoster>;

impl App {
    /// Registers the actions a task reminder offers. The first check runs
    /// with the event reminders', which also set the timer for both.
    pub(super) fn start_task_reminders(self: &Rc<Self>) {
        self.install_task_actions();
    }

    /// Posts the reminders that are due, tells the Tasks page the day may
    /// have turned, and says when to look again.
    pub(crate) async fn post_task_reminders(self: &Rc<Self>) -> Option<EpochMillis> {
        let next = self.task_reminders.check(now_millis()).await;
        let window = self.window.borrow().clone();
        if let Some(window) = window {
            window.tasks.day_may_have_turned();
        }
        next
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
            Ok(done) => self.tell_window(crate::ui::window::Notice::TasksAnswered(done)),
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
            app.task_reminders.snooze(id, now_millis());
            app.check_event_reminders();
        });
        add("done-task", |app, id| {
            let app = Rc::clone(app);
            glib::spawn_future_local(async move {
                let ticked = app.task_reminders.done(id, now_millis()).await;
                if let (Some(_), Some(window)) = (ticked, app.window.borrow().as_ref()) {
                    window.tasks.reload();
                }
            });
        });
    }
}
