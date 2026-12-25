//! The reminder check as a run: it reads the calendar copy through a
//! [`Source`], plans what is due, posts through a [`Poster`], records what
//! the desktop accepted and says when to look again. The GTK app and the
//! Mac core each give it their own poster and clock; the rules are the
//! same, so they are here.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_domain::calendar::{Calendar, Event, Occurrence};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::accounts;
use mailrs_store::calendar::{self, CalendarScope};
use mailrs_store::event_reminders::{self as shown_log, Key, Logged};

use crate::core::Core;

use super::notice::{self, Notice};
use super::plan::{self, LOOK_AHEAD, LOOK_BACK, SNOOZE};

/// Where reminders go up: the notification service of the desktop.
pub trait Poster {
    /// Posts `notice` and answers whether the desktop took it.
    fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool>;
    /// Takes a reminder down by its id.
    fn withdraw(&self, id: &str);
}

/// What a check reads from the copy.
pub struct Read {
    pub occurrences: Vec<Occurrence>,
    pub calendars: HashMap<(AccountId, String), Calendar>,
    pub log: HashMap<Key, Logged>,
}

/// The store, the settings and the clock a check works through.
pub trait Source {
    fn now(&self) -> EpochMillis;
    /// Whether the person wants event reminders at all.
    fn enabled(&self) -> bool;
    /// Whether the calendar's reminders are muted.
    fn muted(&self, account: AccountId, calendar: &str) -> bool;
    /// The occurrences from `from` to `to` on the shown calendars of every
    /// account, with the calendars and the log of reminders shown.
    fn read(&self, from: EpochMillis, to: EpochMillis) -> LocalBoxFuture<'_, Result<Read, String>>;
    /// Records the reminders shown, and prunes what is past its keep time.
    fn record(
        &self,
        done: Vec<(Key, EpochMillis)>,
        now: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>>;
    fn snooze(
        &self,
        key: Key,
        now: EpochMillis,
        until: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>>;
    /// The stored event a reminder is for.
    fn event(&self, key: Key) -> LocalBoxFuture<'_, Option<Event>>;
}

/// What the person set for reminders: whether they are on, and which
/// calendars are muted, as [`muted_key`](crate::settings::muted_key) names
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reminding {
    pub enabled: bool,
    pub muted: HashSet<String>,
}

/// The core's copy and the person's settings, as a check reads them.
pub struct CoreSource {
    core: Rc<Core>,
    settings: Box<dyn Fn() -> Reminding>,
}

impl CoreSource {
    pub fn new(core: Rc<Core>, settings: impl Fn() -> Reminding + 'static) -> Self {
        CoreSource {
            core,
            settings: Box::new(settings),
        }
    }
}

impl Source for CoreSource {
    fn now(&self) -> EpochMillis {
        mailrs_sync::now_millis()
    }

    fn enabled(&self) -> bool {
        (self.settings)().enabled
    }

    fn muted(&self, account: AccountId, calendar: &str) -> bool {
        (self.settings)()
            .muted
            .contains(&crate::settings::muted_key(account, calendar))
    }

    fn read(&self, from: EpochMillis, to: EpochMillis) -> LocalBoxFuture<'_, Result<Read, String>> {
        Box::pin(async move {
            self.core
                .read(move |c| {
                    let ids: Vec<AccountId> = accounts::list_accounts(c)?
                        .into_iter()
                        .map(|a| a.id)
                        .collect();
                    let occurrences =
                        calendar::occurrences(c, &ids, from, to, CalendarScope::Shown)?;
                    let mut calendars = HashMap::new();
                    for &id in &ids {
                        for held in calendar::calendars(c, id)? {
                            calendars.insert((id, held.id.clone()), held);
                        }
                    }
                    Ok(Read {
                        occurrences,
                        calendars,
                        log: shown_log::log(c)?,
                    })
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn record(
        &self,
        done: Vec<(Key, EpochMillis)>,
        now: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.core
                .write(move |c| shown_log::mark_shown(c, &done, now))
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn snooze(
        &self,
        key: Key,
        now: EpochMillis,
        until: EpochMillis,
    ) -> LocalBoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.core
                .write(move |c| shown_log::snooze(c, &key, now, until))
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn event(&self, key: Key) -> LocalBoxFuture<'_, Option<Event>> {
        Box::pin(async move {
            self.core
                .read(move |c| calendar::event(c, key.account_id, &key.calendar, &key.event))
                .await
                .ok()
                .flatten()
        })
    }
}

/// The reminders of one desktop. One check runs at a time.
pub struct Reminders<P, C> {
    poster: P,
    source: C,
    running: Cell<bool>,
}

impl<P: Poster, C: Source> Reminders<P, C> {
    pub fn new(poster: P, source: C) -> Self {
        Reminders {
            poster,
            source,
            running: Cell::new(false),
        }
    }

    pub fn poster(&self) -> &P {
        &self.poster
    }

    pub fn source(&self) -> &C {
        &self.source
    }

    /// Reads the copy, posts what is due, records it, and answers how long
    /// to wait for the next check. None while another check runs: that one
    /// answers, at most a minute away.
    pub async fn check(&self) -> Option<Duration> {
        if self.running.replace(true) {
            return None;
        }
        let now = self.source.now();
        let next = match self
            .source
            .read(now - LOOK_BACK, now + LOOK_AHEAD)
            .await
        {
            Ok(read) => {
                let plan = plan::plan(
                    &read.occurrences,
                    &read.calendars,
                    &read.log,
                    now,
                    self.source.enabled(),
                    |account, calendar| self.source.muted(account, calendar),
                );
                let mut accepted = Vec::with_capacity(plan.post.len());
                for due in &plan.post {
                    let shown = notice::notice(due, now, &chrono::Local);
                    let took = self.poster.post(shown).await;
                    if took {
                        tracing::info!(
                            event = %due.key.event, minutes = due.key.minutes,
                            "posted an event reminder"
                        );
                    }
                    accepted.push(took);
                }
                // A reminder the desktop refused stays unrecorded, so the
                // next check or a restart posts it again.
                let done = plan::recorded(&plan, &accepted);
                // Pruning runs on every check, whether or not anything is
                // newly due, so a row past its keep time never lingers.
                if let Err(err) = self.source.record(done, now).await {
                    tracing::warn!(error = %err, "could not record the event reminders shown");
                }
                plan.next
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not read the calendar for reminders");
                None
            }
        };
        self.running.set(false);
        Some(plan::wait(next, now))
    }

    /// The link Join opens, read from the stored event and never from the
    /// notification, so nothing else on the session bus can have it open
    /// an address of its choosing.
    pub async fn join(&self, key: Key) -> Option<String> {
        let event = self.source.event(key).await?;
        notice::join_link(&event)
    }

    /// Takes the reminder down, brings it back in five minutes, and checks
    /// again. Some notification servers keep a notification after a button
    /// is pressed; this one comes back instead.
    pub async fn snooze(&self, key: Key) -> Option<Duration> {
        self.poster.withdraw(&plan::notification_id(&key));
        let now = self.source.now();
        if let Err(err) = self.source.snooze(key, now, now + SNOOZE).await {
            tracing::warn!(error = %err, "could not snooze the reminder");
        }
        self.check().await
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use mailrs_domain::calendar::{Access, Reminder, ReminderMethod};

    use super::*;

    const START: EpochMillis = 1_800_000_000_000;

    struct Posted {
        taken: Cell<bool>,
        posts: RefCell<Vec<Notice>>,
        withdrawn: RefCell<Vec<String>>,
    }

    impl Poster for Rc<Posted> {
        fn post(&self, notice: Notice) -> LocalBoxFuture<'_, bool> {
            self.posts.borrow_mut().push(notice);
            let took = self.taken.get();
            Box::pin(async move { took })
        }

        fn withdraw(&self, id: &str) {
            self.withdrawn.borrow_mut().push(id.to_string());
        }
    }

    struct Store {
        now: Cell<EpochMillis>,
        enabled: bool,
        muted: HashSet<String>,
        log: RefCell<HashMap<Key, Logged>>,
        snoozed: RefCell<Vec<(Key, EpochMillis)>>,
        event: Option<Event>,
    }

    fn event(title: &str, start: EpochMillis) -> Event {
        Event {
            id: "call".into(),
            calendar: "me".into(),
            title: title.into(),
            start,
            end: start + 30 * 60_000,
            conference: Some("https://meet.example.com/abc".into()),
            ..Event::default()
        }
    }

    fn calendar() -> Calendar {
        Calendar {
            id: "me".into(),
            access: Access::Owner,
            reminders: vec![Reminder {
                minutes: 10,
                method: ReminderMethod::Notification,
            }],
            ..Calendar::default()
        }
    }

    impl Source for Rc<Store> {
        fn now(&self) -> EpochMillis {
            self.now.get()
        }

        fn enabled(&self) -> bool {
            self.enabled
        }

        fn muted(&self, account: AccountId, calendar: &str) -> bool {
            self.muted
                .contains(&crate::settings::muted_key(account, calendar))
        }

        fn read(
            &self,
            _from: EpochMillis,
            _to: EpochMillis,
        ) -> LocalBoxFuture<'_, Result<Read, String>> {
            let event = event("Call", START);
            let read = Read {
                occurrences: vec![Occurrence {
                    account_id: 1,
                    start: event.start,
                    end: event.end,
                    event: Arc::new(event),
                }],
                calendars: HashMap::from([((1, "me".to_string()), calendar())]),
                log: self.log.borrow().clone(),
            };
            Box::pin(async move {
                yield_once().await;
                Ok(read)
            })
        }

        fn record(
            &self,
            done: Vec<(Key, EpochMillis)>,
            now: EpochMillis,
        ) -> LocalBoxFuture<'_, Result<(), String>> {
            for (key, _ends) in done {
                self.log.borrow_mut().insert(
                    key,
                    Logged {
                        shown_at: now,
                        snoozed_until: None,
                    },
                );
            }
            Box::pin(async { Ok(()) })
        }

        fn snooze(
            &self,
            key: Key,
            _now: EpochMillis,
            until: EpochMillis,
        ) -> LocalBoxFuture<'_, Result<(), String>> {
            self.snoozed.borrow_mut().push((key.clone(), until));
            if let Some(logged) = self.log.borrow_mut().get_mut(&key) {
                logged.snoozed_until = Some(until);
            }
            Box::pin(async { Ok(()) })
        }

        fn event(&self, _key: Key) -> LocalBoxFuture<'_, Option<Event>> {
            let found = self.event.clone();
            Box::pin(async move { found })
        }
    }

    type Desk = (Rc<Posted>, Rc<Store>, Reminders<Rc<Posted>, Rc<Store>>);

    fn run(taken: bool, enabled: bool, muted: &[&str]) -> Desk {
        let posted = Rc::new(Posted {
            taken: Cell::new(taken),
            posts: RefCell::default(),
            withdrawn: RefCell::default(),
        });
        let store = Rc::new(Store {
            // Ten minutes before the call.
            now: Cell::new(START - 10 * 60_000),
            enabled,
            muted: muted.iter().map(|m| m.to_string()).collect(),
            log: RefCell::default(),
            snoozed: RefCell::default(),
            event: Some(event("Call", START)),
        });
        let run = Reminders::new(Rc::clone(&posted), Rc::clone(&store));
        (posted, store, run)
    }

    /// Gives the other check a turn, as a read from the store does.
    async fn yield_once() {
        let mut yielded = false;
        std::future::poll_fn(|cx| {
            if yielded {
                return std::task::Poll::Ready(());
            }
            yielded = true;
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        })
        .await;
    }

    fn block<T>(future: impl std::future::Future<Output = T>) -> T {
        futures::executor::block_on(future)
    }

    #[test]
    fn a_due_reminder_is_posted_once_and_recorded() {
        let (posted, store, run) = run(true, true, &[]);
        block(run.check());
        assert_eq!(posted.posts.borrow().len(), 1);
        assert_eq!(posted.posts.borrow()[0].title, "Call");
        assert_eq!(store.log.borrow().len(), 1, "it is recorded");
        block(run.check());
        assert_eq!(posted.posts.borrow().len(), 1, "and not posted again");
    }

    #[test]
    fn a_reminder_the_desktop_refused_is_posted_again() {
        let (posted, store, run) = run(false, true, &[]);
        block(run.check());
        assert!(store.log.borrow().is_empty(), "a refused one is not recorded");
        posted.taken.set(true);
        block(run.check());
        assert_eq!(posted.posts.borrow().len(), 2);
        assert_eq!(store.log.borrow().len(), 1);
    }

    #[test]
    fn a_muted_calendar_posts_nothing() {
        let (posted, _, run) = run(true, true, &["1/me"]);
        block(run.check());
        assert!(posted.posts.borrow().is_empty());
    }

    #[test]
    fn reminders_switched_off_post_nothing() {
        let (posted, _, run) = run(true, false, &[]);
        block(run.check());
        assert!(posted.posts.borrow().is_empty());
    }

    #[test]
    fn snooze_brings_it_back_in_five_minutes() {
        let (posted, store, run) = run(true, true, &[]);
        block(run.check());
        let key = store.log.borrow().keys().next().cloned().unwrap();
        block(run.snooze(key.clone()));
        assert_eq!(posted.withdrawn.borrow().len(), 1, "the banner goes");
        assert_eq!(store.snoozed.borrow()[0].1, store.now.get() + SNOOZE);
        assert_eq!(posted.posts.borrow().len(), 1, "nothing yet");
        store.now.set(store.now.get() + SNOOZE + 1_000);
        block(run.check());
        assert_eq!(posted.posts.borrow().len(), 2, "five minutes later it is up again");
    }

    #[test]
    fn join_reads_the_link_from_the_stored_event() {
        let (_, _, run) = run(true, true, &[]);
        let key = Key {
            account_id: 1,
            calendar: "me".into(),
            event: "call".into(),
            start: START,
            minutes: 10,
        };
        assert_eq!(
            block(run.join(key)).as_deref(),
            Some("https://meet.example.com/abc")
        );
    }

    #[test]
    fn two_checks_at_once_run_one() {
        let (posted, _, run) = run(true, true, &[]);
        let (first, second) = block(async { futures::join!(run.check(), run.check()) });
        assert!(first.is_some() && second.is_none(), "the second finds one running");
        assert_eq!(posted.posts.borrow().len(), 1, "one reminder, one post");
    }
}
