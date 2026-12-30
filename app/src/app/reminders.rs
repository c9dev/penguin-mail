//! Event reminders on the desktop: the check that reads the calendar
//! copy and posts what is due, the timer that brings the next check, and
//! the three things a reminder offers. What is due and when to look
//! again come from [`mailrs_client::event_reminders::plan`]; this file reads the
//! store, posts, and records.
//!
//! `super::notifications` delivers through the platform. On Linux, GNOME
//! Shell and the portal hand a click back to the app's bus name, which
//! the process owns again after the idle restart, so a reminder left in
//! the message tray still works after it.

use std::rc::Rc;

use adw::prelude::*;
use futures::future::LocalBoxFuture;
use gtk::{gio, glib};
use mailrs_client::event_reminders::notice::{self, Notice};
use mailrs_client::event_reminders::plan;
use mailrs_client::event_reminders::run::{CoreSource, Poster, Reminders, Reminding};
use mailrs_store::event_reminders::Key;
use std::time::Duration;

use super::App;

/// The desktop's notification service, as the reminder run posts to it.
/// It holds the app weakly, since the app owns the run.
pub(super) struct GtkPoster(pub(super) std::rc::Weak<App>);

impl Poster for GtkPoster {
    fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool> {
        Box::pin(async move {
            let Some(app) = self.0.upgrade() else {
                return false;
            };
            let notice = match app.is_locked() {
                true => mailrs_client::lock::locked_event(notice),
                false => notice,
            };
            app.notifications.reminder(&notice).await
        })
    }

    fn withdraw(&self, id: &str) {
        if let Some(app) = self.0.upgrade() {
            app.notifications.withdraw(id);
        }
    }
}

/// The reminder run of this app: the core's copy, the settings, and the
/// desktop's notifications.
pub(super) type GtkReminders = Reminders<GtkPoster, CoreSource>;

impl App {
    /// The run of reminder checks, for the app to hold.
    pub(super) fn new_reminders(
        core: &Rc<mailrs_client::core::Core>,
        weak: &std::rc::Weak<App>,
    ) -> Rc<GtkReminders> {
        let settings = weak.clone();
        Rc::new(Reminders::new(
            GtkPoster(weak.clone()),
            CoreSource::new(Rc::clone(core), move || {
                settings.upgrade().map(|app| reminding(&app)).unwrap_or_default()
            }),
        ))
    }
}

/// What the settings say of reminders.
pub(super) fn reminding(app: &App) -> Reminding {
    app.settings_with(|s| Reminding {
        enabled: s.event_reminders,
        muted: s.muted_calendars.iter().cloned().collect(),
    })
}

impl App {
    /// Registers the reminder actions and runs the first check. Each
    /// check sets the timer for the next.
    pub(super) fn start_event_reminders(self: &Rc<Self>) {
        self.install_reminder_actions();
        self.check_event_reminders();
    }

    /// Reads the copy, posts what is due, records it, and sets the timer.
    /// A call while a check runs is dropped: the running one sets the
    /// timer when it ends, at most a minute away.
    pub(crate) fn check_event_reminders(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let reminders = Rc::clone(&this.reminders);
            if let Some(wait) = reminders.check().await {
                this.wake_reminders_after(wait).await;
            }
        });
    }

    /// Posts the task reminders and sets the timer. Task reminders share
    /// it: the next wake is the earlier of the next event's, in `wait`, and
    /// the next task's, or midnight.
    async fn wake_reminders_after(self: &Rc<Self>, wait: Duration) {
        let tasks = self.post_task_reminders().await;
        let wait = wait.min(plan::wait(tasks, mailrs_sync::now_millis()));
        self.wake_reminders_in(wait);
    }

    fn wake_reminders_in(self: &Rc<Self>, wait: Duration) {
        if let Some(pending) = self.reminder_wake.take() {
            pending.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(wait, move || {
            let Some(app) = weak.upgrade() else { return };
            // This source has run, so there is nothing left to remove.
            app.reminder_wake.take();
            app.check_event_reminders();
        });
        self.reminder_wake.replace(Some(source));
    }

    fn install_reminder_actions(self: &Rc<Self>) {
        let add = |name: &str, run: fn(&Rc<App>, Key)| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, parameter| {
                let key = parameter
                    .and_then(|p| p.get::<String>())
                    .and_then(|target| notice::key_of(&target));
                if let (Some(app), Some(key)) = (weak.upgrade(), key) {
                    app.when_unlocked(move |app| run(app, key));
                }
            });
            self.gio.add_action(&action);
        };
        add(notice::SHOW_EVENT, |app, key| {
            app.show_window()
                .show_event(key.account_id, &key.calendar, &key.event, key.start);
        });
        add(notice::JOIN_EVENT, |app, key| app.join_event(key));
        add(notice::SNOOZE_REMINDER, |app, key| app.snooze_reminder(key));
    }

    /// Opens the event's call.
    fn join_event(self: &Rc<Self>, key: Key) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let reminders = Rc::clone(&this.reminders);
            let Some(link) = reminders.join(key).await else {
                return;
            };
            if let Err(err) =
                gio::AppInfo::launch_default_for_uri(&link, None::<&gio::AppLaunchContext>)
            {
                tracing::warn!(error = %err, "could not open the call");
            }
        });
    }

    fn snooze_reminder(self: &Rc<Self>, key: Key) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let reminders = Rc::clone(&this.reminders);
            if let Some(wait) = reminders.snooze(key).await {
                this.wake_reminders_after(wait).await;
            }
        });
    }
}
