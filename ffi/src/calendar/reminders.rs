//! Event reminders for Swift: the owner runs the same check as the GTK app
//! (`mailrs_client::event_reminders::run`), with a poster that hands each
//! reminder to the host's notification service and waits for it to say
//! whether the system took it. A reminder nobody took, or that nobody
//! answered in five seconds, is not recorded as shown, so the next check or
//! a restart posts it again.

use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use futures::future::{Either, LocalBoxFuture, select};
use mailrs_client::event_reminders::notice::{self, Button, Notice};
use mailrs_client::event_reminders::run::{CoreSource, Poster, Read, Reminders, Reminding, Source};
use mailrs_client::sending::Clock;
use mailrs_domain::EpochMillis;
use mailrs_domain::calendar::Event;
use mailrs_store::event_reminders::Key;

use super::records::EventSpotData;
use crate::listing::OwnerClock;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// How long the host has to say whether the system took a reminder.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// The host's notification service for reminders. It posts and tells
/// `reminder_posted` how it went.
#[uniffi::export(with_foreign)]
pub trait ReminderPoster: Send + Sync {
    fn post(&self, notice: ReminderNoticeData);
    /// Takes these reminders down.
    fn withdraw(&self, ids: Vec<String>);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ReminderButtonKind {
    Join,
    Snooze,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderButtonData {
    pub kind: ReminderButtonKind,
    pub title: String,
}

/// A reminder, in Rust's words. Posting the same `id` again replaces the
/// banner; `target` goes back to `reminder_chosen` with the click.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReminderNoticeData {
    pub id: String,
    pub target: String,
    pub title: String,
    pub body: String,
    pub buttons: Vec<ReminderButtonData>,
}

/// What a click on a reminder asks the host to do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ReminderOutcome {
    /// Show the calendar on this event.
    Show { spot: EventSpotData },
    /// Open this address in the browser.
    Join { url: String },
    /// The reminder comes back in five minutes.
    Snoozed,
    /// Nothing to do: the event is gone.
    Done,
}

fn button_of(button: Button) -> ReminderButtonKind {
    match button {
        Button::Join => ReminderButtonKind::Join,
        Button::Snooze => ReminderButtonKind::Snooze,
    }
}

fn data_of(notice: Notice) -> ReminderNoticeData {
    ReminderNoticeData {
        id: notice.id,
        target: notice.target,
        title: notice.title,
        body: notice.body,
        buttons: notice
            .buttons
            .into_iter()
            .map(|b| ReminderButtonData {
                kind: button_of(b),
                title: b.label(),
            })
            .collect(),
    }
}

/// The host's poster and the posts still waiting for its answer.
#[derive(Default)]
pub(crate) struct Ports {
    poster: Option<Arc<dyn ReminderPoster>>,
    waiting: HashMap<String, futures::channel::oneshot::Sender<bool>>,
    /// A test's own clock for the checks, in milliseconds.
    now: Option<EpochMillis>,
}

/// The poster the check posts through. It holds the owner weakly, since
/// the owner keeps the run.
pub(crate) struct OwnerPoster(Weak<Owned>);

impl Poster for OwnerPoster {
    fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool> {
        Box::pin(async move {
            let Some(owned) = self.0.upgrade() else {
                return false;
            };
            let (told, answer) = futures::channel::oneshot::channel();
            let poster = {
                let mut ports = owned.reminder_ports.borrow_mut();
                let Some(poster) = ports.poster.clone() else {
                    return false;
                };
                ports.waiting.insert(notice.id.clone(), told);
                poster
            };
            let id = notice.id.clone();
            poster.post(data_of(notice));
            let clock = OwnerClock {
                core: Rc::clone(&owned.core),
                tasks: owned.tasks.spawner(),
            };
            let late = std::pin::pin!(clock.sleep(ANSWER_WITHIN));
            let taken = match select(answer, late).await {
                Either::Left((answered, _)) => answered.unwrap_or(false),
                Either::Right(_) => false,
            };
            owned.reminder_ports.borrow_mut().waiting.remove(&id);
            taken
        })
    }

    fn withdraw(&self, id: &str) {
        let Some(owned) = self.0.upgrade() else {
            return;
        };
        let poster = owned.reminder_ports.borrow().poster.clone();
        if let Some(poster) = poster {
            poster.withdraw(vec![id.to_string()]);
        }
    }
}

/// The core's copy as the check reads it, on a test's clock when it set one.
pub(crate) struct OwnerSource {
    inner: CoreSource,
    owned: Weak<Owned>,
}

impl Source for OwnerSource {
    fn now(&self) -> EpochMillis {
        self.owned
            .upgrade()
            .and_then(|owned| owned.reminder_ports.borrow().now)
            .unwrap_or_else(|| self.inner.now())
    }

    fn enabled(&self) -> bool {
        self.inner.enabled()
    }

    fn muted(&self, account: mailrs_domain::AccountId, calendar: &str) -> bool {
        self.inner.muted(account, calendar)
    }

    fn read(&self, from: EpochMillis, to: EpochMillis) -> LocalBoxFuture<'_, Result<Read, String>> {
        self.inner.read(from, to)
    }

    fn record(
        &self,
        done: Vec<(Key, EpochMillis)>,
        now: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>> {
        self.inner.record(done, now)
    }

    fn snooze(
        &self,
        key: Key,
        now: EpochMillis,
        until: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>> {
        self.inner.snooze(key, now, until)
    }

    fn event(&self, key: Key) -> LocalBoxFuture<'_, Option<Event>> {
        self.inner.event(key)
    }
}

pub(crate) type OwnedReminders = Reminders<OwnerPoster, OwnerSource>;

impl Owned {
    /// Starts the reminder checks: one now, then one when the last said to
    /// look again, at most a minute apart.
    pub(crate) fn start_reminders(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let settings = Rc::clone(&self.settings);
        let source = OwnerSource {
            inner: CoreSource::new(Rc::clone(&self.core), move || {
                let settings = settings.settings();
                Reminding {
                    enabled: settings.event_reminders,
                    muted: settings.muted_calendars.iter().cloned().collect(),
                }
            }),
            owned: weak.clone(),
        };
        let reminders = Rc::new(Reminders::new(OwnerPoster(weak.clone()), source));
        *self.reminders.borrow_mut() = Some(Rc::clone(&reminders));
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        self.tasks.spawner().spawn(Box::pin(async move {
            loop {
                let wait = reminders.check().await.unwrap_or(Duration::from_secs(60));
                clock.sleep(wait).await;
                if weak.upgrade().is_none() {
                    return;
                }
            }
        }));
    }

    /// A check now, on the owner's tasks: the copy changed, or the host
    /// gave its poster.
    pub(crate) fn check_reminders(&self) {
        let reminders = self.reminders.borrow().clone();
        if let Some(reminders) = reminders {
            self.tasks.spawner().spawn(Box::pin(async move {
                reminders.check().await;
            }));
        }
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Gives the host's notification service for reminders, and checks at
    /// once, since what was due before it came was refused.
    pub async fn set_reminder_poster(&self, poster: Arc<dyn ReminderPoster>) {
        let _ = self
            .run(move |owned| {
                Box::pin(async move {
                    owned.reminder_ports.borrow_mut().poster = Some(poster);
                    owned.check_reminders();
                })
            })
            .await;
    }

    /// The host says whether the system took the reminder `id`.
    pub fn reminder_posted(&self, id: String, accepted: bool) {
        self.post(move |owned| {
            if let Some(told) = owned.reminder_ports.borrow_mut().waiting.remove(&id) {
                let _ = told.send(accepted);
            }
        });
    }

    /// A click on a reminder: its body when `button` is none, or one of
    /// its buttons.
    pub async fn reminder_chosen(
        &self,
        target: String,
        button: Option<ReminderButtonKind>,
    ) -> Result<ReminderOutcome, FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                let Some(key) = notice::key_of(&target) else {
                    return ReminderOutcome::Done;
                };
                let reminders = owned.reminders.borrow().clone();
                let Some(reminders) = reminders else {
                    return ReminderOutcome::Done;
                };
                match button {
                    Some(ReminderButtonKind::Join) => match reminders.join(key).await {
                        Some(url) => ReminderOutcome::Join { url },
                        None => ReminderOutcome::Done,
                    },
                    Some(ReminderButtonKind::Snooze) => {
                        reminders.snooze(key).await;
                        ReminderOutcome::Snoozed
                    }
                    None => match reminders.source().event(key.clone()).await {
                        Some(event) => ReminderOutcome::Show {
                            spot: EventSpotData {
                                account: key.account_id,
                                calendar: event.calendar,
                                id: event.id,
                                start: key.start,
                            },
                        },
                        None => ReminderOutcome::Done,
                    },
                }
            })
        })
        .await
    }
}

#[cfg(feature = "fake")]
impl PenguinMail {
    /// A check at `now`, waited for. The clock stays there for the checks
    /// and snoozes after it.
    pub async fn check_reminders_for_tests(&self, now: i64) {
        let _ = self
            .run(move |owned| {
                Box::pin(async move {
                    owned.reminder_ports.borrow_mut().now = Some(now);
                    let reminders = owned.reminders.borrow().clone();
                    let Some(reminders) = reminders else { return };
                    // A check already under way, as the one at the start
                    // may be, answers nothing: wait for it, then run ours.
                    let clock = OwnerClock {
                        core: Rc::clone(&owned.core),
                        tasks: owned.tasks.spawner(),
                    };
                    while reminders.check().await.is_none() {
                        clock.sleep(Duration::from_millis(20)).await;
                    }
                })
            })
            .await;
    }
}
