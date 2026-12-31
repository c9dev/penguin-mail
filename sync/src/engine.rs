//! Runs one sync loop per account and reports changes on a channel.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::FutureExt;
use mailrs_domain::{AccountId, AccountState, ChangeEvent};
use mailrs_store::Db;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::account::{DEFAULT_BODY_CACHE_BYTES, DEFAULT_WINDOW_DAYS};
use crate::certificate::Part;
use crate::raw_cache::{RAW_CACHE_BYTES, RawCache};
use crate::{
    AccountServices, AccountSync, AnyMail, BackendError, MailBackend, SyncError, background,
    backoff_delay, now_millis, poll_offset, with_jitter,
};

/// How often an account prunes, checks its inbox against Gmail's, and lists
/// its labels again. History says nothing about a label made, renamed or
/// recoloured elsewhere, so this is how the sidebar hears of one; a label
/// history does name is picked up by the replay at once.
const PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub poll_interval: Duration,
    pub max_backoff: Duration,
    pub window_days: i64,
    pub body_cache_bytes: i64,
    /// How many of each account's newest Inbox messages have their text
    /// fetched ahead of opening. Zero turns it off.
    pub body_prefetch_count: usize,
    /// Gap between backfill pages or prefetched bodies. A backfill page of
    /// 40 messages costs 805 quota units, about 12 seconds of
    /// an account's budget, so pages back to back leave the user nothing.
    /// The gap lets the bucket refill before anybody presses Delete.
    pub backfill_pause: Duration,
    /// The gap while the user is already waiting on the server.
    pub backfill_busy_pause: Duration,
    /// How long a crashed account loop waits before its one restart.
    pub restart_after: Duration,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            poll_interval: Duration::from_secs(30),
            max_backoff: Duration::from_secs(300),
            window_days: DEFAULT_WINDOW_DAYS,
            body_cache_bytes: DEFAULT_BODY_CACHE_BYTES,
            body_prefetch_count: 0,
            backfill_pause: Duration::from_millis(500),
            backfill_busy_pause: Duration::from_secs(5),
            restart_after: Duration::from_secs(30),
        }
    }
}

pub struct SyncEngine {
    db: Db,
    config: EngineConfig,
    events: async_channel::Sender<ChangeEvent>,
    running: Mutex<HashMap<AccountId, Running>>,
    /// Whether the computer has a network, as the app last heard it. Every
    /// account's loop reads the same flag.
    network: Arc<AtomicBool>,
    /// Whether the main window is open, which sets how often an account
    /// looks at mail nobody is watching.
    window_open: AtomicBool,
    give_back: AtomicBool,
    /// The raw messages of every account, under one byte budget.
    raw: Arc<Mutex<RawCache>>,
}

struct Running {
    sync: Arc<AccountSync>,
    poke: Arc<Notify>,
    task: JoinHandle<()>,
}

impl SyncEngine {
    pub fn new(db: Db, config: EngineConfig) -> (Self, async_channel::Receiver<ChangeEvent>) {
        let (events, receiver) = async_channel::bounded(crate::events::CHANNEL_EVENTS);
        (
            SyncEngine {
                db,
                config,
                events,
                running: Mutex::new(HashMap::new()),
                network: Arc::new(AtomicBool::new(true)),
                window_open: AtomicBool::new(true),
                give_back: AtomicBool::new(false),
                raw: Arc::new(Mutex::new(RawCache::new(RAW_CACHE_BYTES))),
            },
            receiver,
        )
    }

    /// Has the accounts started from now on rewrite the store once all of
    /// them followed a shorter window. Never set at app start.
    pub fn give_back_when_followed(&self) {
        self.give_back.store(true, Ordering::SeqCst);
    }

    /// Starts the account's loop, replacing one that is already running.
    /// Call it from inside a tokio runtime.
    ///
    /// An account with no mail gets no loop and is kept all the same, so
    /// its services answer for it.
    pub fn start_account(&self, account_id: AccountId, services: AccountServices) {
        services
            .mail
            .set_window_open(self.window_open.load(Ordering::SeqCst));
        let sync = Arc::new(
            AccountSync::new(account_id, services, self.db.clone(), self.events.clone())
                .with_limits(self.config.window_days, self.config.body_cache_bytes)
                .with_give_back(self.give_back.load(Ordering::SeqCst))
                .with_raw_cache(Arc::clone(&self.raw))
                .with_network(Arc::clone(&self.network)),
        );
        let poke = Arc::new(Notify::new());
        let mut running = self.lock();
        // The old loop may be in the middle of a POP3 check, and a server
        // that locks the maildrop refuses a second session until the first
        // one's connection closes. The new loop starts once the old task
        // has stopped and dropped its connection.
        let previous = running.remove(&account_id).map(|previous| {
            previous.task.abort();
            previous.task
        });
        let loop_ = supervise(
            Arc::clone(&sync),
            Arc::clone(&poke),
            Arc::clone(&self.network),
            self.config.clone(),
        );
        let task = tokio::spawn(async move {
            if let Some(previous) = previous {
                // Cancelled is the expected end; anything else ended it first.
                let _ = previous.await;
            }
            loop_.await;
        });
        running.insert(account_id, Running { sync, poke, task });
    }

    pub fn stop_account(&self, account_id: AccountId) {
        if let Some(running) = self.lock().remove(&account_id) {
            running.task.abort();
        }
        self.raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .forget(account_id);
    }

    /// Polls the account now instead of at the next interval.
    pub fn poke(&self, account_id: AccountId) {
        if let Some(running) = self.lock().get(&account_id) {
            running.sync.services().mail.check_now();
            running.poke.notify_one();
        }
    }

    pub fn poke_all(&self) {
        for running in self.lock().values() {
            running.sync.services().mail.check_now();
            running.poke.notify_one();
        }
    }

    /// Check for Mail from the person: pokes every account, and signs in
    /// again first on those that are offline, since their connection may
    /// be a dead socket that a poke alone would wait on.
    pub fn refresh_all(&self) {
        for running in self.lock().values() {
            if running.sync.is_offline() {
                running.sync.services().mail.reset_connections();
            }
        }
        self.poke_all();
    }

    /// Drops every account's connections and checks at once. The computer
    /// woke from sleep or changed network, so the sockets are not to be
    /// trusted.
    pub fn reconnect_all(&self) {
        for running in self.lock().values() {
            running.sync.services().mail.reset_connections();
        }
        self.poke_all();
    }

    /// Tells the loops whether the computer has a network. Without one a
    /// loop waits instead of asking Gmail and backing off again and again;
    /// a poke still sends it to Gmail once, since the app's view of the
    /// network can be wrong. Each change wakes the loops, so one that goes
    /// offline says so at once and one that comes back asks Gmail at once.
    pub fn set_network(&self, available: bool) {
        if self.network.swap(available, Ordering::SeqCst) != available {
            self.poke_all();
        }
    }

    /// Tells every account whether the main window is open. With only the
    /// tray running, an account looks at mailboxes other than its Inbox
    /// less often.
    pub fn set_window_open(&self, open: bool) {
        let was_open = self.window_open.swap(open, Ordering::SeqCst);
        for running in self.lock().values() {
            running.sync.services().mail.set_window_open(open);
            // The tray looks every few minutes; a window that opens now
            // should not show mail from before the last look.
            if open && !was_open {
                running.poke.notify_one();
            }
        }
    }

    /// Whether the engine currently thinks the main window is open.
    pub fn window_open(&self) -> bool {
        self.window_open.load(Ordering::SeqCst)
    }

    pub fn is_running(&self, account_id: AccountId) -> bool {
        self.lock()
            .get(&account_id)
            .is_some_and(|r| !r.task.is_finished())
    }

    /// The account's sync handle, for opening threads, loading bodies, and triage.
    pub fn account(&self, account_id: AccountId) -> Result<Arc<AccountSync>, SyncError> {
        self.lock()
            .get(&account_id)
            .map(|r| Arc::clone(&r.sync))
            .ok_or(SyncError::UnknownAccount(account_id))
    }

    pub fn shutdown(&self) {
        for (_, running) in self.lock().drain() {
            running.task.abort();
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<AccountId, Running>> {
        self.running.lock().expect("engine lock poisoned")
    }
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

enum Failure {
    Reauth,
    Retry {
        state: AccountState,
        retry_after: Option<Duration>,
    },
}

/// Whether the account signs in with a saved password rather than a token.
fn signs_in_with_password(services: &AccountServices) -> bool {
    matches!(services.mail, AnyMail::Imap(_) | AnyMail::Pop3(_))
}

/// What the account does about `err`, its `failures`th in a row.
fn verdict(services: &AccountServices, err: &SyncError, failures: u32) -> Failure {
    match (&services.mail, err) {
        (AnyMail::Ews(_), SyncError::Backend(BackendError::NeedsReauth)) => {
            exchange_refusal(failures)
        }
        _ => classify(err, signs_in_with_password(services)),
    }
}

/// How many refusals in a row an Exchange account takes before it asks for
/// a sign-in, and how long it waits between them. A Windows domain locks an
/// account after a handful of wrong passwords, and a changed password
/// looks the same as a server that lost its domain controller for a minute.
const EXCHANGE_REFUSALS: u32 = 3;
const EXCHANGE_WAIT: Duration = Duration::from_secs(5 * 60);

/// What an Exchange account does after its `failures`th refusal in a row.
fn exchange_refusal(failures: u32) -> Failure {
    match failures < EXCHANGE_REFUSALS {
        true => Failure::Retry {
            state: AccountState::BackingOff,
            retry_after: Some(EXCHANGE_WAIT),
        },
        false => Failure::Reauth,
    }
}

/// `password` says the account signs in with a saved password. A mail
/// server refuses every login while it restarts or updates, and the saved
/// password is still right afterwards, so a refusal there waits and tries
/// again instead of asking the person to sign in. A refused Google or
/// Microsoft token stays refused, so those accounts still ask.
fn classify(err: &SyncError, password: bool) -> Failure {
    match err {
        SyncError::Backend(BackendError::NeedsReauth) if password => Failure::Retry {
            state: AccountState::BackingOff,
            retry_after: None,
        },
        SyncError::Backend(BackendError::NeedsReauth) => Failure::Reauth,
        SyncError::Backend(BackendError::Certificate(_)) => Failure::Retry {
            state: AccountState::NeedsCertificate,
            retry_after: None,
        },
        SyncError::Backend(BackendError::Offline(_) | BackendError::ServerFault(_)) => {
            Failure::Retry {
                state: AccountState::Offline,
                retry_after: None,
            }
        }
        SyncError::Backend(BackendError::DownloadLimit) => Failure::Retry {
            state: AccountState::DownloadLimit,
            retry_after: Some(crate::error::DOWNLOAD_LIMIT_WAIT),
        },
        SyncError::Backend(BackendError::RateLimited(retry_after)) => Failure::Retry {
            state: AccountState::BackingOff,
            retry_after: *retry_after,
        },
        _ => Failure::Retry {
            state: AccountState::BackingOff,
            retry_after: None,
        },
    }
}

/// Runs the account's loop, and runs it again once, after a pause, if it
/// panics. A second panic stops the account and records it as stopped, so
/// the sidebar says so instead of the account going quiet.
async fn supervise(
    sync: Arc<AccountSync>,
    poke: Arc<Notify>,
    network: Arc<AtomicBool>,
    config: EngineConfig,
) {
    // An account with no mail has no change feed to follow and nothing to
    // backfill. Its calendar is read on the app's own timer, and the
    // calendar copy, which alone talks to its server, says how it is
    // doing. Here it says once that it started, then waits to be stopped.
    // Imported mail has no server either: it never goes offline, and its
    // writes are whole once the store has them. Only the look for
    // attachments runs on it, now, at each poke and
    // as often as a server is polled.
    if !sync.services().serves_mail() || sync.services().is_place() {
        if let Err(err) = sync.restate().await {
            tracing::warn!(account = sync.account_id(), error = %err, "could not read the account state");
        }
        while sync.services().is_place() {
            while looking_for_files(&sync).await.unwrap_or(false) {
                tokio::time::sleep(config.backfill_pause).await;
            }
            // Mail put back from the Trash, or by Undo, pokes nothing.
            let _ = tokio::time::timeout(config.poll_interval, poke.notified()).await;
        }
        return std::future::pending().await;
    }
    let mut crashed = false;
    loop {
        let started = std::time::Instant::now();
        let run = run_account(
            Arc::clone(&sync),
            Arc::clone(&poke),
            Arc::clone(&network),
            config.clone(),
        );
        if AssertUnwindSafe(run).catch_unwind().await.is_ok() {
            // The loop ends by itself only when Google rejects the refresh
            // token, and it has recorded that already.
            return;
        }
        // A crash long after the last one is a first crash again.
        if started.elapsed() > Duration::from_secs(60 * 60) {
            crashed = false;
        }
        if crashed {
            tracing::error!(
                account = sync.account_id(),
                "the sync loop crashed again; stopping the account"
            );
            report(&sync, AccountState::Stopped).await;
            return;
        }
        crashed = true;
        tracing::error!(
            account = sync.account_id(),
            "the sync loop crashed; starting it again"
        );
        tokio::time::sleep(config.restart_after).await;
    }
}

async fn run_account(
    sync: Arc<AccountSync>,
    poke: Arc<Notify>,
    network: Arc<AtomicBool>,
    config: EngineConfig,
) {
    let mut reported: Option<AccountState> = None;
    let mut failures: u32 = 0;
    let mut next_poll = Instant::now();
    // A restart within the hour picks up where the last run's hour left
    // off, rather than listing Gmail's inbox again straight away.
    let mut next_prune = Instant::now() + until_check(sync.checked_at().await, now_millis());
    // Six accounts start together but should not ask for their history on
    // the same second afterwards, so each one takes its own place in the
    // cycle from its second poll on.
    let mut stagger = poll_offset(sync.account_id(), config.poll_interval);
    // One watch runs across the loop's turns and starts again only when it
    // ends. A watch made anew at each turn would drop a waiting IDLE at
    // every poll and poke, and with it the connection. Gmail's never ends.
    let mail = &sync.services().mail;
    let (ended, mut watched) = mpsc::channel(1);
    // Full from the start, so the first watch waits for the first look that
    // works. Before that the account may be offline or its password refused.
    let _ = ended.try_send(());
    let mut watching = false;
    let turns = async {
        loop {
            if !network.load(Ordering::SeqCst) {
                if reported != Some(AccountState::Offline) {
                    reported = Some(AccountState::Offline);
                    report(&sync, AccountState::Offline).await;
                }
                // The network coming back pokes every loop, and so does Check
                // for Mail.
                poke.notified().await;
                next_poll = Instant::now();
            }
            // Everything this loop asks Gmail for is background work, so it
            // waits behind whatever the user is doing and leaves the account
            // budget the user's next action needs.
            match background(tick(
                &sync,
                &mut next_poll,
                &mut next_prune,
                &mut stagger,
                &config,
            ))
            .await
            {
                Ok(more_background) => {
                    failures = 0;
                    if !watching {
                        watching = true;
                        let _ = watched.try_recv();
                    }
                    crate::certificate::settle(sync.account_id(), Part::Mail);
                    if reported != Some(AccountState::Ok) {
                        reported = Some(AccountState::Ok);
                        report(&sync, AccountState::Ok).await;
                    }
                    if more_background {
                        // Backfill and prefetch have no hurry. A gap between
                        // requests keeps the account's budget from running at
                        // nothing, and a longer one gets out of the way of a
                        // user action that is already waiting.
                        let pause = match sync.foreground_waiting() {
                            true => config.backfill_busy_pause,
                            // Only the window pages go faster; reading mail
                            // for bookings and prefetching bodies keep the
                            // engine's pace.
                            false => match mail.backfill_pause() {
                                Some(pause) if sync.backfilling().await => pause,
                                _ => config.backfill_pause,
                            },
                        };
                        tokio::select! {
                            _ = tokio::time::sleep(pause) => {}
                            // Somebody asked for a refresh, which still wants
                            // history before the next page.
                            _ = poke.notified() => next_poll = Instant::now(),
                            // So does mail that arrives while history loads.
                            Some(()) = watched.recv() => next_poll = Instant::now(),
                        }
                        continue;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep_until(next_poll) => {}
                        _ = poke.notified() => next_poll = Instant::now(),
                        // A server that says when the Inbox changes wakes the
                        // loop at once. Gmail never does.
                        Some(()) = watched.recv() => next_poll = Instant::now(),
                    }
                }
                Err(err) => match verdict(sync.services(), &err, failures) {
                    Failure::Reauth => {
                        tracing::warn!(
                            account = sync.account_id(),
                            "Google rejected the refresh token; add the account again"
                        );
                        report(&sync, AccountState::NeedsReauth).await;
                        return;
                    }
                    Failure::Retry { state, retry_after } => {
                        tracing::warn!(account = sync.account_id(), error = %err, "sync failed; backing off");
                        if let SyncError::Backend(BackendError::Certificate(issue)) = &err {
                            crate::certificate::note(
                                sync.account_id(),
                                Part::Mail,
                                Arc::clone(issue),
                            );
                        } else {
                            crate::certificate::settle(sync.account_id(), Part::Mail);
                        }
                        if reported != Some(state) {
                            reported = Some(state);
                            report(&sync, state).await;
                        }
                        // Gmail hands every account the same Retry-After, so
                        // wait a jittered version of it rather than the number
                        // itself, or all six come back on the same tick.
                        let jitter = rand::random_range(-1.0..=1.0);
                        let delay = match retry_after {
                            Some(after) => with_jitter(after, jitter),
                            None => backoff_delay(failures, config.max_backoff, jitter),
                        };
                        failures = failures.saturating_add(1);
                        tokio::select! {
                            _ = tokio::time::sleep(delay) => {}
                            _ = poke.notified() => {}
                        }
                    }
                },
            }
        }
    };
    beside_the_watch(|| mail.watch(), ended, turns).await;
}

/// Runs `turns` with the account's watch beside it on the same task,
/// saying on `ended` each time one ends. The next one starts once `turns`
/// has read that, so an account that is offline or backing off does not
/// keep asking its server for a watch.
///
/// The watch is polled whenever the task wakes, not only while the loop
/// waits for it. A watch set aside while the loop looks at the account
/// stops wherever it was. When that was inside a lock the look needs,
/// such as the JMAP client's session read after a push stream failed in
/// a suspend, the look waits for ever on a holder that never runs again.
async fn beside_the_watch<W>(
    watch: impl Fn() -> W,
    ended: mpsc::Sender<()>,
    turns: impl Future<Output = ()>,
) where
    W: Future<Output = ()>,
{
    let watching = async {
        while let Ok(slot) = ended.reserve().await {
            watch().await;
            slot.send(());
        }
    };
    tokio::select! {
        () = turns => {}
        _ = watching => {}
    }
}

/// One pass: poll history when due, prune, check the inbox against
/// Gmail's and list the labels when due, then load one backfill page or
/// prefetch one body. The account's mail service may set its own gap between
/// polls, as an IMAP server with IDLE does. Returns true when more background
/// work remains. An account whose mailboxes are local lists them once an hour
/// and has no window to prune, page or prefetch.
pub(crate) async fn tick(
    sync: &AccountSync,
    next_poll: &mut Instant,
    next_prune: &mut Instant,
    stagger: &mut Duration,
    config: &EngineConfig,
) -> Result<bool, SyncError> {
    // An account whose mailboxes live only in the store is never pruned,
    // relisted or paged: the store is its only copy. It lists its
    // mailboxes once an hour, the first time before anything else, so the
    // Inbox exists before mail arrives.
    let local = sync.services().mail.capabilities().local_mailboxes;
    if local && Instant::now() >= *next_prune {
        sync.refresh_labels().await?;
        *next_prune = Instant::now() + PRUNE_INTERVAL;
        sync.set_checked_at(now_millis()).await?;
    }
    if Instant::now() >= *next_poll {
        sync.look_for_mail().await?;
        let every = sync
            .services()
            .mail
            .poll_interval()
            .unwrap_or(config.poll_interval);
        *next_poll = Instant::now() + every + std::mem::take(stagger);
    }
    // After the look at new mail, so a longer window never holds it up.
    sync.follow_window().await?;
    if local {
        // Mail that lives only in the store is read for bookings too, from
        // the store; there is nothing to prefetch or prune.
        let more = reading_for_bookings(sync).await?;
        return Ok(looking_for_files(sync).await? || more);
    }
    // Also after the look at new mail, for the same reason.
    sync.list_mailboxes_once().await?;
    if Instant::now() >= *next_prune {
        sync.prune(now_millis()).await?;
        sync.prune_bookings(now_millis()).await?;
        sync.reconcile_inbox().await?;
        sync.refresh_labels().await?;
        *next_prune = Instant::now() + PRUNE_INTERVAL;
        sync.set_checked_at(now_millis()).await?;
    }
    if sync.backfill_step().await? {
        return Ok(true);
    }
    let more = reading_for_bookings(sync).await?;
    let prefetched = sync
        .prefetch_bodies_step(config.body_prefetch_count)
        .await?;
    Ok(looking_for_files(sync).await? || prefetched || more)
}

/// One step of reading mail for bookings. A failure is logged and the tick
/// goes on, so a body that will not come never holds up the prefetch; a
/// sign-in that needs care is the exception, since the prefetch would meet
/// it too.
async fn reading_for_bookings(sync: &AccountSync) -> Result<bool, SyncError> {
    match sync.bookings_step().await {
        Err(
            err @ SyncError::Backend(
                crate::BackendError::NeedsReauth | crate::BackendError::NeedsPermission,
            ),
        ) => Err(err),
        Err(err) => {
            tracing::debug!(account = sync.account_id(), %err, "reading for bookings failed");
            Ok(false)
        }
        Ok(more) => Ok(more),
    }
}

/// One step of the look for attachments, as [`reading_for_bookings`] takes
/// a failure.
async fn looking_for_files(sync: &AccountSync) -> Result<bool, SyncError> {
    match sync.files_step().await {
        Err(
            err @ SyncError::Backend(
                crate::BackendError::NeedsReauth | crate::BackendError::NeedsPermission,
            ),
        ) => Err(err),
        Err(err) => {
            tracing::debug!(account = sync.account_id(), %err, "looking for attachments failed");
            Ok(false)
        }
        Ok(more) => Ok(more),
    }
}

/// How long to wait before the first prune and inbox check, given when
/// the last one ran: nothing when it never ran or ran an hour ago, else
/// the rest of that hour.
fn until_check(
    last: Option<mailrs_domain::EpochMillis>,
    now: mailrs_domain::EpochMillis,
) -> Duration {
    let Some(last) = last else {
        return Duration::ZERO;
    };
    let since = now.saturating_sub(last);
    if since < 0 {
        return Duration::ZERO;
    }
    PRUNE_INTERVAL.saturating_sub(Duration::from_millis(since as u64))
}

async fn report(sync: &AccountSync, state: AccountState) {
    if let Err(err) = sync.set_state(state).await {
        tracing::error!(account = sync.account_id(), error = %err, "could not record the account state");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * 60 * 1000;

    #[test]
    fn a_recent_check_waits_out_the_rest_of_its_hour() {
        let now = 10 * HOUR;
        assert_eq!(until_check(None, now), Duration::ZERO);
        assert_eq!(until_check(Some(now - 2 * HOUR), now), Duration::ZERO);
        assert_eq!(
            until_check(Some(now - HOUR / 4), now),
            Duration::from_secs(45 * 60)
        );
        // A clock that went backwards checks now rather than waiting.
        assert_eq!(until_check(Some(now + HOUR), now), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_look_gets_a_lock_the_watch_held_when_the_loop_turned_away() {
        let lock = tokio::sync::Mutex::new(());
        let inside = Notify::new();
        let (ended, mut watched) = mpsc::channel(1);
        let watch = || async {
            let _held = lock.lock().await;
            inside.notify_one();
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        let turns = async {
            inside.notified().await;
            // The look needs what the watch holds, as a JMAP call needs the
            // session the watch is reading.
            drop(lock.lock().await);
            watched.recv().await.expect("the watch says it ended");
        };
        tokio::time::timeout(
            Duration::from_secs(60),
            beside_the_watch(watch, ended, turns),
        )
        .await
        .expect("the watch went on and let go of the lock");
    }

    #[tokio::test(start_paused = true)]
    async fn a_watch_that_ends_while_the_loop_waits_is_not_started_again() {
        let started = std::cell::Cell::new(0);
        let (ended, mut watched) = mpsc::channel(1);
        // As offline, where every watch fails at once.
        let watch = || async { started.set(started.get() + 1) };
        let turns = async {
            tokio::time::sleep(Duration::from_secs(55 * 60)).await;
            assert_eq!(started.get(), 1, "tried again while the loop waited");
            watched.recv().await.expect("the loop still hears of it");
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(started.get(), 2, "and the next one starts then");
        };
        beside_the_watch(watch, ended, turns).await;
    }

    #[test]
    fn gmails_bandwidth_alert_waits_an_hour_in_its_own_state() {
        let alert = mailrs_imap::ImapError::BandwidthLimit {
            text: "[ALERT] Account exceeded command or bandwidth limits.".into(),
        };
        let err = SyncError::Backend(alert.into());
        let Failure::Retry { state, retry_after } = classify(&err, false) else {
            panic!("the account waits and tries again");
        };
        assert_eq!(state, AccountState::DownloadLimit);
        assert_eq!(retry_after, Some(crate::error::DOWNLOAD_LIMIT_WAIT));
    }

    #[test]
    fn an_untrusted_certificate_waits_for_the_person_and_keeps_its_state() {
        let issue = std::sync::Arc::new(mailrs_tls::CertIssue {
            host: "mail.mynet.test".into(),
            port: 993,
            der: vec![1],
            reason: mailrs_tls::Reason::UnknownIssuer,
            pinned: None,
        });
        let err = SyncError::Backend(BackendError::Certificate(issue.clone()));
        let Failure::Retry { state, .. } = classify(&err, true) else {
            panic!("a certificate waits");
        };
        assert_eq!(state, AccountState::NeedsCertificate);
        crate::certificate::note(77_001, Part::Mail, issue.clone());
        assert_eq!(crate::certificate::pending(77_001), Some(issue));
        crate::certificate::clear(77_001);
        assert_eq!(crate::certificate::pending(77_001), None);
    }

    #[test]
    fn another_servers_refusal_stays_a_plain_refusal() {
        let refused = mailrs_imap::ImapError::Refused("[OVERQUOTA] Quota exceeded".into());
        assert!(matches!(
            BackendError::from(refused),
            BackendError::Refused(_)
        ));
    }

    #[test]
    fn an_exchange_account_waits_out_a_few_refusals_and_then_asks() {
        for failures in 0..EXCHANGE_REFUSALS {
            assert!(matches!(
                exchange_refusal(failures),
                Failure::Retry {
                    state: AccountState::BackingOff,
                    retry_after: Some(EXCHANGE_WAIT)
                }
            ));
        }
        assert!(matches!(
            exchange_refusal(EXCHANGE_REFUSALS),
            Failure::Reauth
        ));
    }

    #[test]
    fn a_refused_password_waits_and_a_refused_token_asks() {
        let refused = SyncError::Backend(BackendError::NeedsReauth);
        assert!(matches!(
            classify(&refused, true),
            Failure::Retry {
                state: AccountState::BackingOff,
                retry_after: None
            }
        ));
        assert!(matches!(classify(&refused, false), Failure::Reauth));
    }
}
