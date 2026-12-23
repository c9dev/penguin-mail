//! Keeps the calendar copy fresh. A short timer asks the copy to read
//! every account whose minute (window open) or five minutes (tray only)
//! is up, so most ticks cost nothing; a Refresh press and the network
//! coming back tick at once. Nothing runs while the network is gone.
//! What a pass finds goes to whoever listens ([`Hears`]): the GTK app and
//! the Mac app's owner each answer in their own way.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::calendar_copy::{Refreshed, TurnedDown};

use crate::core::Core;

/// How often the timer ticks. The copy itself decides which accounts are
/// due at the window-open or the tray-only cadence.
pub const TICK: Duration = Duration::from_secs(15);

/// What a pass that read the provider changed, for the listener to act on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    /// The calendar reads the copy again: an event or the list of
    /// calendars changed, a change was turned down, or an account wants a
    /// permission and redraws its row.
    pub reload: bool,
    /// The next-event card reads again.
    pub next_event: bool,
    /// An invitation open in a conversation looks for its event again.
    pub threads: bool,
    /// A change read from the provider may bring a reminder closer than
    /// the next minute's check.
    pub reminders: bool,
    /// Each change the provider turned down, to say once.
    pub turned_down: Vec<TurnedDown>,
}

/// What `refreshed` changed, as the listener acts on it.
pub fn what_changed(refreshed: &Refreshed) -> Changed {
    let events = refreshed.events > 0;
    Changed {
        reload: events
            || refreshed.calendars_changed
            || !refreshed.turned_down.is_empty()
            || !refreshed.needs_permission.is_empty(),
        next_event: events,
        threads: events,
        reminders: events,
        turned_down: refreshed.turned_down.clone(),
    }
}

/// Who hears what a pass found.
pub trait Hears {
    /// A read worked, or a push heard that changes were turned down.
    fn refreshed(&self, changed: Changed);
    /// A pass ended. `ok` says the copy was read.
    fn ended(&self, ok: bool);
    /// A pass found no network and read nothing.
    fn offline(&self);
    /// A pass found no account to read.
    fn no_accounts(&self);
    /// The provider says the calendar API is switched off in the person's
    /// own project. Said once, not at every tick.
    fn api_off(&self, service: String, enable_url: String);
}

/// What the keeper reads and sends through: the copy, the network and
/// the accounts. The core answers; a test answers with what it likes.
pub trait Source {
    fn network(&self) -> bool;
    fn window_open(&self) -> bool;
    fn accounts(&self) -> LocalBoxFuture<'static, Vec<AccountId>>;
    fn refresh_due(
        &self,
        accounts: Vec<AccountId>,
        now: EpochMillis,
        window_open: bool,
    ) -> LocalBoxFuture<'static, Result<Refreshed, anyhow::Error>>;
    /// Sends the account's queue. The changes it dropped come back also
    /// when a later step failed, since the person hears of each of them.
    fn send(
        &self,
        account_id: AccountId,
    ) -> LocalBoxFuture<'static, (Vec<TurnedDown>, Option<anyhow::Error>)>;
}

/// The core's copy, as the keeper reads it.
pub struct CoreSource(pub Rc<Core>);

impl Source for CoreSource {
    fn network(&self) -> bool {
        self.0.network()
    }

    fn window_open(&self) -> bool {
        self.0.window_open()
    }

    fn accounts(&self) -> LocalBoxFuture<'static, Vec<AccountId>> {
        let core = Rc::clone(&self.0);
        async move {
            core.read(mailrs_store::accounts::list_accounts)
                .await
                .map(|accounts| accounts.iter().map(|a| a.id).collect())
                .unwrap_or_default()
        }
        .boxed_local()
    }

    fn refresh_due(
        &self,
        accounts: Vec<AccountId>,
        now: EpochMillis,
        window_open: bool,
    ) -> LocalBoxFuture<'static, Result<Refreshed, anyhow::Error>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        async move {
            core.call(async move { copy.refresh_due(&accounts, now, window_open).await })
                .await
        }
        .boxed_local()
    }

    fn send(
        &self,
        account_id: AccountId,
    ) -> LocalBoxFuture<'static, (Vec<TurnedDown>, Option<anyhow::Error>)> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        async move {
            let sent = core
                .call(async move {
                    Ok::<_, mailrs_sync::SyncError>(copy.send_reporting(account_id).await)
                })
                .await;
            match sent {
                Ok((turned_down, failed)) => (turned_down, failed.map(Into::into)),
                Err(err) => (Vec::new(), Some(err)),
            }
        }
        .boxed_local()
    }
}

/// The keeper: one per app, ticked by the app's own timer.
pub struct Keeper {
    source: Rc<dyn Source>,
    hears: Rc<dyn Hears>,
    /// The switched-off API was already told, until a read works again.
    told: Cell<bool>,
}

impl Keeper {
    pub fn new(source: Rc<dyn Source>, hears: Rc<dyn Hears>) -> Keeper {
        Keeper {
            source,
            hears,
            told: Cell::new(false),
        }
    }

    /// One pass: reads each account that is due. `true` when the copy was
    /// read.
    pub async fn tick(&self) -> bool {
        if !self.source.network() {
            self.hears.offline();
            return false;
        }
        let accounts = self.source.accounts().await;
        if accounts.is_empty() {
            self.hears.no_accounts();
            return false;
        }
        let window_open = self.source.window_open();
        let now = mailrs_sync::now_millis();
        let read = self.source.refresh_due(accounts, now, window_open).await;
        self.hears.ended(read.is_ok());
        match read {
            Ok(refreshed) => {
                self.told.set(false);
                for turned_down in &refreshed.turned_down {
                    tracing::info!(event = %turned_down.event, "a calendar change was turned down");
                }
                if !refreshed.needs_permission.is_empty() {
                    tracing::info!(
                        accounts = ?refreshed.needs_permission,
                        "calendar permission missing"
                    );
                }
                self.hears.refreshed(what_changed(&refreshed));
                true
            }
            Err(err) => {
                // A Calendar API switched off in the person's own project
                // refuses every read until it is turned on. The person
                // hears it once, not at every refresh.
                if let Some((service, url)) = api_off(&err)
                    && !self.told.replace(true)
                {
                    self.hears.api_off(service, url);
                }
                tracing::warn!(%err, "could not read the calendars");
                false
            }
        }
    }

    /// Sends one account's queued calendar changes now rather than at
    /// the next tick, then tells the listener what the provider turned
    /// down. Offline, the queue waits for the network to return.
    pub async fn push(&self, account_id: AccountId) {
        if !self.source.network() {
            return;
        }
        let (turned_down, failed) = self.source.send(account_id).await;
        if let Some(err) = &failed {
            tracing::info!(%err, "calendar changes wait for the next try");
        }
        // A failed send still tells of the changes it dropped first.
        if failed.is_none() || !turned_down.is_empty() {
            self.hears.refreshed(what_changed(&Refreshed {
                turned_down,
                ..Refreshed::default()
            }));
        }
    }
}

/// The API and its enable page, when `err` is Google saying the Cloud
/// project has that API switched off.
pub fn api_off(err: &anyhow::Error) -> Option<(String, String)> {
    use mailrs_gmail::GmailError;
    use mailrs_sync::{BackendError, SyncError};
    match err.downcast_ref::<SyncError>() {
        Some(SyncError::Backend(BackendError::ApiDisabled {
            service,
            enable_url,
        })) => Some((service.clone(), enable_url.clone())),
        // A call that went to Google without the sync crate in between,
        // such as signing in, still answers in Gmail's own type.
        _ => match err.downcast_ref::<GmailError>()? {
            GmailError::ApiDisabled {
                service,
                enable_url,
            } => Some((service.clone(), enable_url.clone())),
            _ => None,
        },
    }
}

/// What a toast says about a change the provider turned down.
pub fn turned_down_words(turned_down: &TurnedDown) -> String {
    if let Some(file) = &turned_down.left_out {
        return fill(
            &gettext(
                "“{title}” was saved without “{file}”, which moved or was deleted before it could upload",
            ),
            &[("title", &turned_down.title), ("file", file)],
        );
    }
    if turned_down.without_teams {
        return fill(
            &gettext(
                "“{title}” was saved without a Teams meeting, because Microsoft would not add one",
            ),
            &[("title", &turned_down.title)],
        );
    }
    if !turned_down.kept_theirs.is_empty() {
        let parts: Vec<&str> = turned_down.kept_theirs.iter().map(String::as_str).collect();
        return fill(
            &gettext(
                "Someone else changed {field} on “{title}” at the same time; their version was kept",
            ),
            &[
                ("field", &crate::protection::joined(&parts)),
                ("title", &turned_down.title),
            ],
        );
    }
    match &turned_down.reason {
        None => fill(
            &gettext("Your change to “{title}” was not saved because it changed elsewhere"),
            &[("title", &turned_down.title)],
        ),
        Some(reason) => fill(
            &gettext("Your change to “{title}” was not saved: {reason}"),
            &[("title", &turned_down.title), ("reason", reason)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use mailrs_sync::{BackendError, SyncError};

    use super::*;

    fn turned_down(reason: Option<&str>) -> TurnedDown {
        TurnedDown {
            account_id: 1,
            calendar: "primary".into(),
            event: "e1".into(),
            title: "Dentist".into(),
            reason: reason.map(str::to_string),
            left_out: None,
            kept_theirs: Vec::new(),
            without_teams: false,
        }
    }

    #[test]
    fn a_refused_teams_meeting_is_named_with_the_event() {
        let refused = TurnedDown {
            without_teams: true,
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&refused),
            "“Dentist” was saved without a Teams meeting, because Microsoft would not add one"
        );
    }

    #[test]
    fn a_save_that_kept_another_app_s_part_names_it() {
        let one = TurnedDown {
            kept_theirs: vec!["the time".into()],
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&one),
            "Someone else changed the time on “Dentist” at the same time; their version was kept"
        );
        let two = TurnedDown {
            kept_theirs: vec!["the title".into(), "the time".into()],
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&two),
            "Someone else changed the title and the time on “Dentist” at the same time; their version was kept"
        );
    }

    #[test]
    fn a_file_that_moved_before_its_upload_is_named_with_the_event() {
        let left = TurnedDown {
            left_out: Some("Notes.txt".into()),
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&left),
            "“Dentist” was saved without “Notes.txt”, which moved or was deleted before it could upload"
        );
    }

    #[test]
    fn a_change_made_elsewhere_names_the_event() {
        assert_eq!(
            turned_down_words(&turned_down(None)),
            "Your change to “Dentist” was not saved because it changed elsewhere"
        );
    }

    #[test]
    fn a_refused_change_names_the_reason() {
        assert_eq!(
            turned_down_words(&turned_down(Some("the calendar is read-only"))),
            "Your change to “Dentist” was not saved: the calendar is read-only"
        );
    }

    /// A source that answers what it is told and counts what it is asked.
    struct Fake {
        network: Cell<bool>,
        accounts: Vec<AccountId>,
        reads: RefCell<Vec<Result<Refreshed, String>>>,
        asked: Cell<u32>,
        sent: Cell<u32>,
        /// Whether a push drops a change, and whether it then fails.
        drops: Cell<bool>,
        send_fails: Cell<bool>,
    }

    impl Fake {
        fn new(reads: Vec<Result<Refreshed, String>>) -> Rc<Fake> {
            Rc::new(Fake {
                network: Cell::new(true),
                accounts: vec![1],
                reads: RefCell::new(reads),
                asked: Cell::new(0),
                sent: Cell::new(0),
                drops: Cell::new(true),
                send_fails: Cell::new(false),
            })
        }
    }

    impl Source for Rc<Fake> {
        fn network(&self) -> bool {
            self.network.get()
        }

        fn window_open(&self) -> bool {
            true
        }

        fn accounts(&self) -> LocalBoxFuture<'static, Vec<AccountId>> {
            let accounts = self.accounts.clone();
            async move { accounts }.boxed_local()
        }

        fn refresh_due(
            &self,
            _accounts: Vec<AccountId>,
            _now: EpochMillis,
            _window_open: bool,
        ) -> LocalBoxFuture<'static, Result<Refreshed, anyhow::Error>> {
            self.asked.set(self.asked.get() + 1);
            let next = self.reads.borrow_mut().remove(0);
            async move {
                next.map_err(|service| {
                    anyhow::Error::new(SyncError::Backend(BackendError::ApiDisabled {
                        service,
                        enable_url: "https://example.test/enable".into(),
                    }))
                })
            }
            .boxed_local()
        }

        fn send(
            &self,
            _account_id: AccountId,
        ) -> LocalBoxFuture<'static, (Vec<TurnedDown>, Option<anyhow::Error>)> {
            self.sent.set(self.sent.get() + 1);
            let dropped = match self.drops.get() {
                true => vec![turned_down(None)],
                false => Vec::new(),
            };
            let failed = self
                .send_fails
                .get()
                .then(|| anyhow::anyhow!("the server went away"));
            async move { (dropped, failed) }.boxed_local()
        }
    }

    #[derive(Default)]
    struct Ears {
        refreshed: RefCell<Vec<Changed>>,
        ended: RefCell<Vec<bool>>,
        offline: Cell<u32>,
        told: RefCell<Vec<String>>,
    }

    impl Hears for Ears {
        fn refreshed(&self, changed: Changed) {
            self.refreshed.borrow_mut().push(changed);
        }
        fn ended(&self, ok: bool) {
            self.ended.borrow_mut().push(ok);
        }
        fn offline(&self) {
            self.offline.set(self.offline.get() + 1);
        }
        fn no_accounts(&self) {}
        fn api_off(&self, service: String, _enable_url: String) {
            self.told.borrow_mut().push(service);
        }
    }

    fn keeper(fake: &Rc<Fake>) -> (Keeper, Rc<Ears>) {
        let ears = Rc::new(Ears::default());
        let keeper = Keeper::new(Rc::new(Rc::clone(fake)), Rc::clone(&ears) as _);
        (keeper, ears)
    }

    #[tokio::test]
    async fn a_refresh_that_found_events_reloads_and_redraws_the_next_event() {
        let found = Refreshed {
            events: 2,
            ..Refreshed::default()
        };
        let fake = Fake::new(vec![Ok(found)]);
        let (keeper, ears) = keeper(&fake);
        assert!(keeper.tick().await);
        let changed = ears.refreshed.borrow()[0].clone();
        assert!(changed.reload && changed.next_event && changed.threads && changed.reminders);
        assert_eq!(*ears.ended.borrow(), [true]);
    }

    #[tokio::test]
    async fn a_refresh_that_found_nothing_changes_nothing() {
        let fake = Fake::new(vec![Ok(Refreshed::default())]);
        let (keeper, ears) = keeper(&fake);
        keeper.tick().await;
        assert_eq!(ears.refreshed.borrow()[0], Changed::default());
    }

    #[tokio::test]
    async fn a_new_calendar_reloads_without_redrawing_the_next_event() {
        let changed = what_changed(&Refreshed {
            calendars_changed: true,
            ..Refreshed::default()
        });
        assert!(changed.reload);
        assert!(!changed.next_event && !changed.threads);
    }

    #[tokio::test]
    async fn a_switched_off_calendar_is_told_once_until_a_read_works() {
        let fake = Fake::new(vec![
            Err("Google Calendar API".into()),
            Err("Google Calendar API".into()),
            Ok(Refreshed::default()),
            Err("Google Calendar API".into()),
        ]);
        let (keeper, ears) = keeper(&fake);
        keeper.tick().await;
        keeper.tick().await;
        assert_eq!(ears.told.borrow().len(), 1, "the second refusal is quiet");
        keeper.tick().await;
        keeper.tick().await;
        assert_eq!(ears.told.borrow().len(), 2, "a read that worked re-arms it");
        assert_eq!(*ears.ended.borrow(), [false, false, true, false]);
    }

    #[tokio::test]
    async fn nothing_is_read_without_a_network() {
        let fake = Fake::new(Vec::new());
        fake.network.set(false);
        let (keeper, ears) = keeper(&fake);
        assert!(!keeper.tick().await);
        assert_eq!(fake.asked.get(), 0);
        assert_eq!(ears.offline.get(), 1);
    }

    #[tokio::test]
    async fn a_push_offline_waits() {
        let fake = Fake::new(Vec::new());
        fake.network.set(false);
        let (keeper, ears) = keeper(&fake);
        keeper.push(1).await;
        assert_eq!(fake.sent.get(), 0);
        assert!(ears.refreshed.borrow().is_empty());
    }

    #[tokio::test]
    async fn a_push_that_was_turned_down_says_so_and_reloads() {
        let fake = Fake::new(Vec::new());
        let (keeper, ears) = keeper(&fake);
        keeper.push(1).await;
        let changed = ears.refreshed.borrow()[0].clone();
        assert!(changed.reload);
        assert!(!changed.next_event);
        assert_eq!(changed.turned_down.len(), 1);
    }
    #[tokio::test]
    async fn a_push_that_failed_still_tells_what_it_dropped() {
        let fake = Fake::new(Vec::new());
        fake.send_fails.set(true);
        let (keeper, ears) = keeper(&fake);
        keeper.push(1).await;
        assert_eq!(ears.refreshed.borrow()[0].turned_down.len(), 1);
        fake.drops.set(false);
        keeper.push(1).await;
        assert_eq!(
            ears.refreshed.borrow().len(),
            1,
            "a failure that dropped nothing has nothing to say"
        );
    }
}
