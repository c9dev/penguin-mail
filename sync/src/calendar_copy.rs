//! The calendar's local copy: every calendar of every account whose
//! provider offers one, read into the store and kept fresh, so the
//! calendar view, the assistant and the invitation card read events
//! without asking the provider.
//!
//! The app calls [`CalendarCopy::refresh_due`] on a timer. Each account is
//! read every minute while the window is open and every five while only
//! the tray runs; its calendar list every half hour, and a calendar the
//! person hid at the slow, five-minute rate even while the window is
//! open. A calendar is read whole once, from a year back, and after that
//! only what changed since the provider's sync token. An expired token
//! reads it whole again, which replaces what the store held for it.
//! When the person goes further back, [`CalendarCopy::reach_back`] fetches
//! that range on its own, once, and the copy remembers how far it reaches.
//!
//! An account that granted `calendar.events` but not the list scope
//! still gets its primary calendar, addressed by the
//! account's own address, which needs no list permission; sign-in asks
//! for the list scope too, so a shared or subscribed calendar joins it. An
//! account without `calendar.events` costs one list call and one read,
//! then nothing until half an hour passes or the person signs it in again.

use std::collections::{HashMap, HashSet};
use std::mem::{Discriminant, discriminant};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mailrs_domain::calendar::series::{self, Picked, RepeatScope, Step};
use mailrs_domain::calendar::{self, Access, Calendar, Event, Notify, Occurrence};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, AccountState, EpochMillis};
use mailrs_store::Db;
use mailrs_store::calendar as store;

use crate::calendar_reach::missing_range;
use crate::certificate::{self, Part};
use crate::settings::Permitted;
use crate::{AccountServices, Accounts, AnyCalendar, BackendError, CalendarService, SyncError};

mod attach;
pub mod birthdays;
pub mod event_change;
mod list;
mod read;

pub use read::Listed;

pub use list::new_calendar_id;

pub const READ_EVERY_OPEN: EpochMillis = 60_000;
pub const READ_EVERY_TRAY: EpochMillis = 5 * 60_000;
pub const LIST_EVERY: EpochMillis = 30 * 60_000;
pub const FIRST_READ_BACK: EpochMillis = 365 * 24 * 60 * 60_000;
/// How long [`CalendarCopy::ready`] leaves an account alone after a first
/// read that did not leave the copy synced. It matches the timer's
/// cadence while the window is open, so an account whose read keeps
/// failing costs the clash and series lines one read a minute at most,
/// the same as the timer already spends on it.
pub const READY_RETRY: EpochMillis = READ_EVERY_OPEN;

/// Pages one calendar read walks before it stops. A whole read past this
/// keeps what it read and where it stopped, and the next read goes on from
/// there. A read of changes past it keeps its token and reads them again.
const PAGE_LIMIT: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// Events stored or removed.
    pub events: usize,
    /// Whether the account's list of calendars changed: one added,
    /// removed or renamed at the provider. The sidebar reads the list
    /// again even when no event moved.
    pub calendars_changed: bool,
    /// Accounts whose calendars the provider would not hand over until
    /// the person grants the permission.
    pub needs_permission: Vec<AccountId>,
    /// Changes the provider turned down while the queue went out ahead of
    /// this read (`send`, called once per account before it is read).
    pub turned_down: Vec<TurnedDown>,
}

/// A change made here that the provider turned down. The copy now holds
/// the provider's version, so the window can say what happened. Named
/// apart from the glossary's Clash, which avoids "conflict".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnedDown {
    pub account_id: AccountId,
    pub calendar: String,
    pub event: String,
    pub title: String,
    /// `None` when the event changed elsewhere first; otherwise the
    /// provider's reason, such as the calendar turning read-only.
    pub reason: Option<String>,
    /// The title of a file attached while offline that had moved before
    /// the queue could upload it. The change itself went out, without the
    /// file; `reason` is then `None`.
    pub left_out: Option<String>,
    /// The parts of the event, in plain words, that another app changed
    /// while this change waited, where the provider kept its version. The
    /// rest of the change went out; `reason` is then `None`.
    pub kept_theirs: Vec<String>,
    /// The provider refused the Teams meeting asked for with a new
    /// invitation, which was saved without one. `reason` is then `None`.
    pub without_teams: bool,
}

/// Whether the server answered a read with a refusal it will repeat: a
/// CalDAV 403, or Google's, rather than a missing permission the person
/// can grant.
pub(crate) fn is_forbidden(err: &BackendError) -> bool {
    matches!(err, BackendError::Forbidden(_))
        || matches!(
            err,
            BackendError::Gmail(mailrs_gmail::GmailError::Http { status: 403, .. })
        )
}

/// An id for an event made on this computer. Google takes a client's own
/// id when it is 5 to 1024 characters of base 32 hex, which lets the copy
/// store the event under the id it will keep.
pub fn new_event_id() -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuv";
    let mut id = String::from("pm");
    for _ in 0..30 {
        id.push(DIGITS[rand::random_range(0..DIGITS.len())] as char);
    }
    id
}

/// How many server faults one queued change may meet before it counts as
/// refused. The app sends the queue every 15 seconds, so this is about four
/// hours of tries. A server that is down answers 502 to 504, which does not
/// count, so this is a change the server can never take, and the ones
/// behind it get to go.
pub(crate) const MOST_FAULTS: u32 = 960;

/// The two queues a calendar account has, each with row numbers of its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Queue {
    Events,
    List,
}

pub struct CalendarCopy<A: Accounts> {
    accounts: Arc<A>,
    db: Db,
    last_list: Mutex<HashMap<AccountId, EpochMillis>>,
    last_read: Mutex<HashMap<AccountId, EpochMillis>>,
    /// Pages one calendar read walks before it stops: [`PAGE_LIMIT`], and
    /// fewer in a test.
    pages_per_read: usize,
    /// Which kind of calendar server each account's list was last read
    /// from in this run. A different one (CalDAV, then JMAP Calendars)
    /// means the account's calendars moved, so the list is read again
    /// before any queued change goes out.
    listed_from: Mutex<HashMap<AccountId, Discriminant<AnyCalendar>>>,
    /// When each account was last found to lack `calendar.events` itself.
    refused: Mutex<HashMap<AccountId, EpochMillis>>,
    /// The calendars whose server refused to let the account read them:
    /// a shared calendar listed but closed to it, as SmarterMail does.
    /// A refusal repeats at every tick until the list changes, so such a
    /// calendar waits for the next list before it is asked for again.
    forbidden: Mutex<HashSet<(AccountId, String)>>,
    /// When `ready` last tried a first read that left the account's copy
    /// unsynced, so the next reader within [`READY_RETRY`] answers from
    /// the copy as it stands rather than trying again.
    tried: Mutex<HashMap<AccountId, EpochMillis>>,
    /// Held for the length of one `refresh_due` pass, so a tick that is
    /// still reading a large calendar is never joined by a second one
    /// reading it again and sending the same change twice. `send` waits on it instead of
    /// walking past it, since a person's own edit should still go out.
    running: tokio::sync::Mutex<()>,
    /// Held while a range older than the copy reaches is fetched, so a
    /// second ask for the same range waits, then finds it held and reads
    /// nothing.
    reaching: tokio::sync::Mutex<()>,
    /// The rows of held changes, which a read leaves alone as it leaves
    /// queued ones. One entry per step, so two changes touching one row
    /// each release only their own. Shared with the store's writer, where
    /// a send's answer checks it.
    held: Arc<Mutex<Vec<HeldKey>>>,
    /// The provider's answers to sends that finished on a row a held
    /// change owns. The write that applies a send's answer leaves such a
    /// row alone and keeps the answer here: a commit queues the held change
    /// against the answer's etag, and a revert puts the answer back in
    /// place of the row as it was before the hold.
    landed: Arc<Mutex<Vec<Landed>>>,
    /// How many times each queued change met a server fault, by its queue
    /// and its row. A restart starts the count again, which only gives the
    /// change more tries.
    faults: Mutex<HashMap<(Queue, i64), u32>>,
    /// The one held change whose Undo toast is up. Holding another commits
    /// it first. Locked for the whole of `hold`, `commit` and `revert`, so
    /// two of them never interleave their writes.
    waiting: tokio::sync::Mutex<Option<Held>>,
    /// Numbers each held change, so a commit or revert of one that was
    /// already committed can tell.
    serial: AtomicU64,
}

/// A change written to the copy and not queued yet, while its Undo toast
/// is up. Undo reverts it; the toast closing commits it. Only one waits at
/// a time: holding another commits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub account_id: AccountId,
    pub steps: Vec<Step>,
    /// Each row the steps touched, as it was, with a removed series'
    /// changed occurrences.
    before: Vec<Event>,
    /// Whether the provider mails the guests about every step.
    notify: Notify,
    serial: u64,
}

impl Held {
    fn keys(&self) -> Vec<HeldKey> {
        held_keys(self.account_id, &self.steps)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HeldKey {
    account_id: AccountId,
    calendar: String,
    id: String,
    /// The step takes the event off, so a read keeps its changed
    /// occurrences out too.
    removal: bool,
}

fn held_keys(account_id: AccountId, steps: &[Step]) -> Vec<HeldKey> {
    let mut keys = Vec::with_capacity(steps.len());
    for step in steps {
        let (calendar, id) = step.key();
        // A move leaves its old calendar as a removal would, so a read of
        // that calendar keeps the event and its changed occurrences out.
        if let Step::Move { from, .. } = step {
            keys.push(HeldKey {
                account_id,
                calendar: from.clone(),
                id: id.clone(),
                removal: true,
            });
        }
        keys.push(HeldKey {
            account_id,
            calendar,
            id,
            removal: matches!(step, Step::Remove { .. }),
        });
    }
    keys
}

/// Releases a held change's keys when dropped, whether its write worked,
/// failed, or its caller went away part way.
struct Release<'a> {
    held: &'a Mutex<Vec<HeldKey>>,
    keys: Vec<HeldKey>,
}

impl Release<'_> {
    fn new(held: &Mutex<Vec<HeldKey>>, keys: Vec<HeldKey>) -> Release<'_> {
        held.lock()
            .expect("copy poisoned")
            .extend(keys.iter().cloned());
        Release { held, keys }
    }

    /// Keeps the keys held after this guard goes, for a change that stays
    /// waiting on its toast.
    fn keep(mut self) {
        self.keys.clear();
    }
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        let mut held = self.held.lock().expect("copy poisoned");
        for key in &self.keys {
            if let Some(at) = held.iter().position(|k| k == key) {
                held.swap_remove(at);
            }
        }
    }
}

/// Whether these are the services of a calendar account whose server
/// refused its password. A mail account whose calendar server did still
/// reads and sends as before: its mail works, and Preferences says why
/// the calendar does not.
fn awaits_sign_in(services: &AccountServices) -> bool {
    !services.serves_mail()
        && services
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.login_refused().is_some())
}

impl<A: Accounts> CalendarCopy<A> {
    pub fn new(accounts: Arc<A>, db: Db) -> Self {
        CalendarCopy {
            accounts,
            db,
            last_list: Mutex::new(HashMap::new()),
            last_read: Mutex::new(HashMap::new()),
            pages_per_read: PAGE_LIMIT,
            listed_from: Mutex::new(HashMap::new()),
            refused: Mutex::new(HashMap::new()),
            forbidden: Mutex::new(HashSet::new()),
            tried: Mutex::new(HashMap::new()),
            running: tokio::sync::Mutex::new(()),
            reaching: tokio::sync::Mutex::new(()),
            held: Arc::new(Mutex::new(Vec::new())),
            landed: Arc::new(Mutex::new(Vec::new())),
            faults: Mutex::new(HashMap::new()),
            waiting: tokio::sync::Mutex::new(None),
            serial: AtomicU64::new(0),
        }
    }

    /// Makes one calendar read stop after `pages`, for a test of a read too
    /// long for one pass.
    #[cfg(test)]
    pub(crate) fn with_pages_per_read(mut self, pages: usize) -> Self {
        self.pages_per_read = pages;
        self
    }

    /// Forgets what the account was refused and when it was last read,
    /// so the next tick reads it at once. The app calls this once the
    /// person signs the account in again, which is how a permission is
    /// granted.
    pub fn permission_changed(&self, account_id: AccountId) {
        self.refused
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
        self.forget_forbidden(account_id);
        self.last_list
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
        self.last_read
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
    }

    /// Forgets all this run kept about a removed account: when it was
    /// listed and read, from which kind of server, and what it was
    /// refused. SQLite gives a removed account's id to the next account
    /// added, which would otherwise wait out the old one's times with no
    /// calendars to show.
    pub fn forget(&self, account_id: AccountId) {
        self.permission_changed(account_id);
        self.listed_from
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
        self.tried
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
    }

    /// Lets the account's refused calendars be asked for again, once a
    /// new list may have changed what the server lets it read.
    fn forget_forbidden(&self, account_id: AccountId) {
        self.forbidden
            .lock()
            .expect("copy poisoned")
            .retain(|(account, _)| *account != account_id);
    }

    /// Whether the account turned out to lack the calendar permission less
    /// than [`LIST_EVERY`] ago, so asking again would only spend a call on
    /// a refusal.
    fn refused_lately(&self, account_id: AccountId, now: EpochMillis) -> bool {
        self.refused
            .lock()
            .expect("copy poisoned")
            .get(&account_id)
            .is_some_and(|at| now - at < LIST_EVERY)
    }

    /// Refreshes each account whose last read is older than the cadence
    /// for the window being open or not. Skips the whole pass, rather
    /// than any one account, while a pass from an earlier tick is still
    /// running.
    pub async fn refresh_due(
        &self,
        accounts: &[AccountId],
        now: EpochMillis,
        window_open: bool,
    ) -> Result<Refreshed, SyncError> {
        let Ok(_run) = self.running.try_lock() else {
            return Ok(Refreshed::default());
        };
        let every = if window_open {
            READ_EVERY_OPEN
        } else {
            READ_EVERY_TRAY
        };
        let mut total = Refreshed::default();
        for &account_id in accounts {
            // An account still starting, signed out or just removed has
            // nothing to read with, and the app ticks every 15 seconds.
            let Some(services) = self.accounts.services(account_id) else {
                continue;
            };
            // A calendar account whose server refused its password would
            // be refused again at every tick. It waits for the person to
            // sign in again, which starts it on new services. Whatever
            // met the refusal, a read, the queue or a change the person
            // made, the account says so here.
            if awaits_sign_in(&services) {
                self.report(account_id, AccountState::NeedsReauth).await;
                continue;
            }
            // Queued changes go out before the account is read, so an
            // edit made here shows up in what comes back rather than
            // waiting for the read after it. Calls
            // the version that assumes the run lock is already held,
            // since `send`'s own lock is not reentrant.
            let (turned_down, failed) = self.send_locked(account_id).await;
            total.turned_down.extend(turned_down);
            if let Some(err) = failed {
                tracing::warn!(account = account_id, %err, "could not send the calendar queue");
            }
            let last = self
                .last_read
                .lock()
                .expect("copy poisoned")
                .get(&account_id)
                .copied();
            if last.is_some_and(|last| now - last < every) || self.refused_lately(account_id, now) {
                continue;
            }
            match self.refresh(account_id, now).await {
                Ok(Permitted::Done(one)) => {
                    total.events += one.events;
                    total.calendars_changed |= one.calendars_changed;
                }
                Ok(Permitted::NeedsPermission) => total.needs_permission.push(account_id),
                // One account's trouble, such as one not yet running, one
                // signed out or one just removed, must not stop the
                // accounts after it from being read.
                Err(err) => {
                    tracing::warn!(account = account_id, %err, "could not refresh the calendar copy");
                    // A revoked sign-in fails the same way until the person
                    // signs in again, so it waits for the cadence instead of
                    // failing, and logging, at every 15-second tick. Other
                    // failures, such as the network, try again next tick.
                    if matches!(err, SyncError::Backend(BackendError::NeedsReauth)) {
                        self.last_read
                            .lock()
                            .expect("copy poisoned")
                            .insert(account_id, now);
                    }
                }
            }
        }
        Ok(total)
    }

    /// Reads the account's calendar list when it is due, then the changes
    /// to each of its calendars. An account whose provider offers no
    /// calendar answers `Done` with nothing read, quietly: IMAP today, and
    /// any other provider without one tomorrow (the provider-neutrality
    /// rule).
    pub async fn refresh(
        &self,
        account_id: AccountId,
        now: EpochMillis,
    ) -> Result<Permitted<Refreshed>, SyncError> {
        let Some(calendar) = self.calendar(account_id)? else {
            return Ok(Permitted::Done(Refreshed::default()));
        };
        // Nobody waits on a refresh; it runs behind the person's own
        // calls.
        let read = crate::background(self.refresh_calendars(&calendar, account_id, now)).await;
        certificate::heard(
            &*self.accounts,
            account_id,
            Part::Calendar,
            read.as_ref().err(),
        )
        .await;
        // A mail account's loop says how the account is doing. A calendar
        // account has no loop, and this read is what spoke to its server.
        match self
            .accounts
            .services(account_id)
            .filter(|services| !services.serves_mail())
        {
            Some(services) if awaits_sign_in(&services) => {
                self.report(account_id, AccountState::NeedsReauth).await
            }
            Some(_) if read.is_ok() => self.report(account_id, AccountState::Ok).await,
            Some(_) => {
                if let Err(SyncError::Backend(BackendError::Certificate(_))) = &read {
                    self.report(account_id, AccountState::NeedsCertificate)
                        .await;
                }
            }
            _ => {}
        }
        read
    }

    /// Records how a calendar account is doing, once: nothing is written
    /// while the store already says so, since the tick comes every
    /// fifteen seconds.
    async fn report(&self, account_id: AccountId, state: AccountState) {
        let Some(sync) = self.accounts.account(account_id) else {
            return;
        };
        let held = self
            .db
            .read(move |c| mailrs_store::accounts::account(c, account_id))
            .await;
        if matches!(held, Ok(Some(account)) if account.state == state) {
            return;
        }
        if let Err(err) = sync.set_state(state).await {
            tracing::warn!(account = account_id, %err, "could not record how the calendar account is doing");
        }
    }

    /// Reads the account's calendars now when the copy has never read
    /// its primary calendar, and waits for the read; answers at once when
    /// it has. Every reader of the copy calls this first, so a question
    /// asked in the first minute after an account is added gets the
    /// calendar's answer rather than an empty one. `NeedsPermission` when
    /// the account withholds the calendar.
    ///
    /// A first read that fails, or ends with the copy still unsynced, is
    /// not tried again for [`READY_RETRY`]: a reader in that time answers
    /// `Done` and reads the copy as it stands, often empty, without a
    /// call. A reader that arrives while another's first read is still
    /// going does the same rather than starting a second one.
    pub async fn ready(
        &self,
        account_id: AccountId,
        now: EpochMillis,
    ) -> Result<Permitted<()>, SyncError> {
        if self.db.read(move |c| store::synced(c, account_id)).await? {
            return Ok(Permitted::Done(()));
        }
        if self.refused_lately(account_id, now) {
            return Ok(Permitted::NeedsPermission);
        }
        {
            let mut tried = self.tried.lock().expect("copy poisoned");
            if tried
                .get(&account_id)
                .is_some_and(|at| (now - at).abs() < READY_RETRY)
            {
                return Ok(Permitted::Done(()));
            }
            tried.insert(account_id, now);
        }
        let read = self.refresh(account_id, now).await;
        if self.db.read(move |c| store::synced(c, account_id)).await? {
            self.tried
                .lock()
                .expect("copy poisoned")
                .remove(&account_id);
        }
        Ok(match read? {
            Permitted::Done(_) => Permitted::Done(()),
            Permitted::NeedsPermission => Permitted::NeedsPermission,
        })
    }

    /// Sends the account's queue now rather than leaving a change made
    /// here to wait for the next tick, as ADR 0001 wants and as the
    /// window's own push does (`App::push_calendar`, which calls
    /// [`Self::send`]). Spawned rather than awaited, so the caller's
    /// answer does not wait on the network round trip; a failed send
    /// leaves the change queued for the next tick, as any other network
    /// failure does.
    pub fn send_soon(self: &Arc<Self>, account_id: AccountId) {
        let copy = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(err) = copy.send(account_id).await {
                tracing::warn!(account = account_id, %err, "could not send a calendar change made here");
            }
        });
    }

    async fn refresh_calendars(
        &self,
        calendar: &AnyCalendar,
        account_id: AccountId,
        now: EpochMillis,
    ) -> Result<Permitted<Refreshed>, SyncError> {
        if self.refused_lately(account_id, now) {
            return Ok(Permitted::NeedsPermission);
        }
        let withheld = self
            .accounts
            .services(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))?
            .withheld();
        // The person unticked the calendar scope itself: nothing here is
        // reachable, so this costs no call and touches no stored row.
        // Recording the refusal makes the next tick wait LIST_EVERY too,
        // the same cadence a refusal Google itself answered gets below.
        if withheld.calendar {
            self.refused
                .lock()
                .expect("copy poisoned")
                .insert(account_id, now);
            return Ok(Permitted::NeedsPermission);
        }
        let list_due = self
            .last_list
            .lock()
            .expect("copy poisoned")
            .get(&account_id)
            .is_none_or(|last| now - last >= LIST_EVERY)
            || !self.listed_from_here(account_id, calendar);
        let before = match list_due {
            true => Some(
                self.db
                    .read(move |c| store::calendars(c, account_id))
                    .await?,
            ),
            false => None,
        };
        if list_due {
            // Recorded before the call, so a refusal still waits
            // LIST_EVERY instead of asking again on the very next tick.
            self.last_list
                .lock()
                .expect("copy poisoned")
                .insert(account_id, now);
            if withheld.calendar_list {
                // The list scope alone is missing: the primary calendar
                // needs no list call, so skip straight to it.
                let address = self.address(account_id).await?;
                let fallback = vec![primary_fallback(&address)];
                self.db
                    .write(move |c| store::save_calendars(c, account_id, &fallback))
                    .await?;
            } else {
                match calendar.calendars().await {
                    Ok(list) => {
                        let everywhere = self.hides_everywhere(account_id)?;
                        let ids: HashSet<String> = list.iter().map(|c| c.id.clone()).collect();
                        self.db
                            .write(move |c| {
                                store::note_list(c, account_id, &ids)?;
                                mailrs_store::calendar_list::save_calendar_list(
                                    c, account_id, &list,
                                )?;
                                // Hides made before the account could change
                                // its list go to Google now, once.
                                if everywhere {
                                    mailrs_store::calendar_list::queue_local_hides(c, account_id)?;
                                }
                                Ok(())
                            })
                            .await?;
                        self.listed_from
                            .lock()
                            .expect("copy poisoned")
                            .insert(account_id, discriminant(calendar));
                        self.forget_forbidden(account_id);
                    }
                    Err(BackendError::NeedsPermission) => {
                        let address = self.address(account_id).await?;
                        let fallback = vec![primary_fallback(&address)];
                        self.db
                            .write(move |c| store::save_calendars(c, account_id, &fallback))
                            .await?;
                    }
                    // A list that did not come, for want of the network or
                    // the API, is read again next time rather than after
                    // LIST_EVERY: a copy never read has no calendars to
                    // read without it.
                    Err(err) => {
                        self.last_list
                            .lock()
                            .expect("copy poisoned")
                            .remove(&account_id);
                        return Err(err.into());
                    }
                }
            }
        }
        self.last_read
            .lock()
            .expect("copy poisoned")
            .insert(account_id, now);
        let calendars: Vec<Calendar> = self
            .db
            .read(move |c| store::calendars(c, account_id))
            .await?;
        let mut refreshed = Refreshed {
            calendars_changed: before.is_some_and(|before| before != calendars),
            ..Refreshed::default()
        };
        for entry in calendars {
            // Google has no calendar under an id made here until the queue
            // sends it; a read would only answer 404.
            if calendar::list::is_local(&entry.id) {
                continue;
            }
            if self
                .forbidden
                .lock()
                .expect("copy poisoned")
                .contains(&(account_id, entry.id.clone()))
            {
                continue;
            }
            if !entry.shown {
                let id = entry.id.clone();
                let synced_at = self
                    .db
                    .read(move |c| store::synced_at(c, account_id, &id))
                    .await?;
                let stale = synced_at.is_none_or(|synced_at| now - synced_at >= READ_EVERY_TRAY);
                if !stale {
                    continue;
                }
            }
            match self
                .read_calendar(calendar, account_id, &entry.id, now)
                .await
            {
                Ok(Permitted::Done(count)) => refreshed.events += count,
                // One calendar's trouble must not leave the calendars after
                // it unread. A calendar removed elsewhere answers 404 until
                // the list is read again, so that is read on the next tick.
                Err(SyncError::Backend(BackendError::NotFound)) => {
                    tracing::info!(
                        account = account_id,
                        calendar = entry.id,
                        "a calendar is gone; reading the list again"
                    );
                    self.last_list
                        .lock()
                        .expect("copy poisoned")
                        .remove(&account_id);
                }
                // The network or the rate limit would stop every other
                // calendar the same way.
                Err(SyncError::Backend(err)) if err.is_transient() => return Err(err.into()),
                // The server lists the calendar but will not let this
                // account read it. It would say so again every tick, so
                // it is said once, and the calendar waits for the next
                // list.
                Err(SyncError::Backend(err)) if is_forbidden(&err) => {
                    tracing::warn!(
                        account = account_id,
                        calendar = entry.id,
                        %err,
                        "the server refuses to let this account read a calendar; leaving it until the next list"
                    );
                    self.forbidden
                        .lock()
                        .expect("copy poisoned")
                        .insert((account_id, entry.id.clone()));
                }
                // The person has to be asked, so the refresh fails with it.
                Err(err @ SyncError::Backend(BackendError::Certificate(_))) => return Err(err),
                Err(err) if !matches!(err, SyncError::Store(_)) => {
                    tracing::warn!(account = account_id, calendar = entry.id, %err, "could not read a calendar");
                }
                Err(err) => return Err(err),
                Ok(Permitted::NeedsPermission) => {
                    // Google cannot say which scope a refusal is for, so
                    // the list call alone could not tell a missing list
                    // scope from a missing calendar.events. This read
                    // can: the account has no calendar to read, and the
                    // fallback calendar would only ask again every minute.
                    self.refused
                        .lock()
                        .expect("copy poisoned")
                        .insert(account_id, now);
                    self.db
                        .write(move |c| store::save_calendars(c, account_id, &[]))
                        .await?;
                    return Ok(Permitted::NeedsPermission);
                }
            }
        }
        Ok(Permitted::Done(refreshed))
    }

    /// Reads one calendar's changes and stores each page as it arrives, so
    /// a read that fails part way has changed only rows the next read
    /// writes again: the sync token moves only once the last page is in.
    async fn read_calendar(
        &self,
        calendar: &AnyCalendar,
        account_id: AccountId,
        id: &str,
        now: EpochMillis,
    ) -> Result<Permitted<usize>, SyncError> {
        let held = {
            let id = id.to_string();
            self.db
                .read(move |c| store::token(c, account_id, &id))
                .await?
        };
        // A whole read goes back as far as the copy already does, so a
        // token the server lost does not drop the older ranges the person
        // fetched: the sweep after it keeps only what the read repeated.
        let reach = {
            let id = id.to_string();
            self.db
                .read(move |c| store::reach(c, account_id, &id))
                .await?
        };
        let mut time_min = reach.map_or(now - FIRST_READ_BACK, |reach| {
            reach.min(now - FIRST_READ_BACK)
        });
        // The moment this read started, marked on every row it writes, so
        // a whole read can tell a row no later page repeated from one
        // still current (`store::sweep`).
        let mut mark = now;
        // A whole read too long for one pass goes on where the last one
        // stopped, with that pass's mark and range.
        let mut resumed = None;
        let mut token = match held.as_deref().and_then(store::resumed_read) {
            Some(read) => {
                (mark, time_min) = (read.mark, read.from);
                resumed = Some(read.page);
                None
            }
            None => held,
        };
        let mut retried = false;
        'whole: loop {
            let whole = token.is_none();
            let mut page: Option<String> = resumed.take();
            let mut resuming = page.is_some();
            let mut count = 0usize;
            for _ in 0..self.pages_per_read {
                let answer = calendar
                    .event_changes(id, token.as_deref(), page.as_deref(), time_min)
                    .await;
                let got = match answer {
                    Ok(got) => got,
                    Err(BackendError::NeedsPermission) => return Ok(Permitted::NeedsPermission),
                    // Only the call that reads changes can say the server
                    // lost its place; elsewhere a 404 means an event is
                    // gone.
                    Err(BackendError::StateLost) if !retried => {
                        retried = true;
                        token = None;
                        mark = now;
                        continue 'whole;
                    }
                    // A page the provider no longer knows starts the read
                    // over next time, rather than failing every time.
                    Err(err) if resuming && !err.is_transient() => {
                        let calendar_id = id.to_string();
                        self.db
                            .write(move |c| {
                                store::set_token(c, account_id, &calendar_id, None, now)
                            })
                            .await?;
                        return Err(err.into());
                    }
                    Err(err) => return Err(err.into()),
                };
                resuming = false;
                let last_page = got.next_page.is_none();
                count += got.events.len() + got.removed.len();
                let (events, removed, next_sync, whole_series) =
                    (got.events, got.removed, got.next_sync, got.whole_series);
                let calendar_id = id.to_string();
                // Taken before the write, since the lock must not be held
                // across an await.
                let held = self.held_in(account_id, id);
                self.db
                    .write(move |c| {
                        store_page(
                            c,
                            account_id,
                            &calendar_id,
                            held,
                            events,
                            removed,
                            whole_series,
                            mark,
                        )?;
                        if last_page {
                            if whole {
                                store::sweep(c, account_id, &calendar_id, mark)?;
                                store::set_reach(c, account_id, &calendar_id, time_min)?;
                            }
                            store::set_token(
                                c,
                                account_id,
                                &calendar_id,
                                next_sync.as_deref(),
                                now,
                            )?;
                        }
                        Ok(())
                    })
                    .await?;
                match got.next_page {
                    Some(next) => page = Some(next),
                    None => return Ok(Permitted::Done(count)),
                }
            }
            // A whole read keeps where it stopped, so the next one goes on
            // from there rather than from the start again.
            if let (true, Some(page)) = (whole, page) {
                let (calendar_id, held) = (
                    id.to_string(),
                    store::ResumedRead {
                        mark,
                        from: time_min,
                        page,
                    }
                    .text(),
                );
                self.db
                    .write(move |c| store::set_token(c, account_id, &calendar_id, Some(&held), now))
                    .await?;
                tracing::info!(
                    account = account_id,
                    calendar = id,
                    "a calendar read goes on next time after {} pages",
                    self.pages_per_read
                );
            } else {
                tracing::warn!(
                    account = account_id,
                    calendar = id,
                    "gave up reading a calendar after {} pages",
                    self.pages_per_read
                );
            }
            return Ok(Permitted::Done(count));
        }
    }

    /// Whether any shown calendar of `accounts` lacks events back to
    /// `from`. The window asks this before `reach_back`, so it shows its
    /// loading line only for a fetch that will happen.
    pub async fn older_missing(
        &self,
        accounts: &[AccountId],
        from: EpochMillis,
    ) -> Result<bool, SyncError> {
        let accounts = accounts.to_vec();
        Ok(self
            .db
            .read(move |c| {
                for account_id in accounts {
                    for entry in store::calendars(c, account_id)?
                        .into_iter()
                        .filter(|e| e.shown)
                    {
                        let reach = store::reach(c, account_id, &entry.id)?;
                        if missing_range(reach, from).is_some() {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            })
            .await?)
    }

    /// Fetches, for every shown calendar of `accounts`, the events back to
    /// `from` that the copy does not hold yet, and keeps them. A range is
    /// a read of its own with `timeMin` and `timeMax`; it never touches a
    /// calendar's sync token, and the change reads that follow name only
    /// what changed, so they leave these rows as they are. What each
    /// calendar now reaches is recorded, so no range is fetched twice.
    /// Returns how many events were stored or removed. An offline or
    /// rate-limited read stops the rest and answers the error, having
    /// recorded nothing for the calendar it stopped on.
    pub async fn reach_back(
        &self,
        accounts: &[AccountId],
        from: EpochMillis,
    ) -> Result<usize, SyncError> {
        let mut total = 0;
        for &account_id in accounts {
            let Some(calendar) = self.calendar(account_id)? else {
                continue;
            };
            let shown: Vec<Calendar> = self
                .db
                .read(move |c| store::calendars(c, account_id))
                .await?
                .into_iter()
                .filter(|e| e.shown)
                .collect();
            for entry in shown {
                match crate::background(self.reach_calendar(&calendar, account_id, &entry.id, from))
                    .await
                {
                    Ok(Permitted::Done(count)) => total += count,
                    Ok(Permitted::NeedsPermission) => {}
                    Err(SyncError::Backend(BackendError::NotFound)) => {}
                    Err(SyncError::Backend(err)) if err.is_transient() => return Err(err.into()),
                    Err(err) if !matches!(err, SyncError::Store(_)) => {
                        tracing::warn!(account = account_id, calendar = entry.id, %err, "could not read an older range");
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        Ok(total)
    }

    async fn reach_calendar(
        &self,
        calendar: &AnyCalendar,
        account_id: AccountId,
        id: &str,
        from: EpochMillis,
    ) -> Result<Permitted<usize>, SyncError> {
        let _turn = self.reaching.lock().await;
        let reach = {
            let id = id.to_string();
            self.db
                .read(move |c| store::reach(c, account_id, &id))
                .await?
        };
        let Some((start, end)) = missing_range(reach, from) else {
            return Ok(Permitted::Done(0));
        };
        let mark = crate::now_millis();
        let mut page: Option<String> = None;
        let mut count = 0usize;
        for _ in 0..PAGE_LIMIT {
            let got = match calendar.event_range(id, start, end, page.as_deref()).await {
                Ok(got) => got,
                Err(BackendError::NeedsPermission) => return Ok(Permitted::NeedsPermission),
                Err(err) => return Err(err.into()),
            };
            let last_page = got.next_page.is_none();
            count += got.events.len() + got.removed.len();
            let calendar_id = id.to_string();
            let held = self.held_in(account_id, id);
            let (events, removed, next, whole_series) =
                (got.events, got.removed, got.next_page, got.whole_series);
            // The sync token on the last page belongs to this range's own
            // filter, so it is dropped: the calendar keeps its own.
            self.db
                .write(move |c| {
                    store_page(
                        c,
                        account_id,
                        &calendar_id,
                        held,
                        events,
                        removed,
                        whole_series,
                        mark,
                    )?;
                    if last_page {
                        store::set_reach(c, account_id, &calendar_id, start)?;
                    }
                    Ok(())
                })
                .await?;
            match next {
                Some(next) => page = Some(next),
                None => return Ok(Permitted::Done(count)),
            }
        }
        // The pages ran out of patience before the range did: what was
        // stored stays, and the reach is not moved, so the next ask reads
        // the range again.
        tracing::warn!(
            account = account_id,
            calendar = id,
            "gave up reading an older range after {PAGE_LIMIT} pages"
        );
        Ok(Permitted::Done(count))
    }

    /// Stores `event` as waiting and queues it for the provider. The view
    /// shows it at once; `send` mails it out. `event` queues as a
    /// `Create` only when it carries no stored etag, is no occurrence of a
    /// series, and nothing is already queued for it, so a brand-new event edited twice before a
    /// send is created once and changed the second time, never created
    /// twice. An empty etag alone would not say that: an event already
    /// queued as a create has none either.
    ///
    /// The queue's own tests write through this seam; the app and the
    /// assistant go through [`Self::change`].
    #[cfg(test)]
    pub(crate) async fn save(
        &self,
        account_id: AccountId,
        mut event: Event,
    ) -> Result<(), SyncError> {
        event.pending = true;
        give_uid(&mut event);
        let now = crate::now_millis();
        self.db
            .write(move |c| {
                let already_queued =
                    store::pending_ids(c, account_id, &event.calendar)?.contains(&event.id);
                // An occurrence has no etag before its first change, and
                // its id, which holds `_`, is not one a create may use.
                let kind = if event.etag.is_empty() && event.series.is_none() && !already_queued {
                    store::ChangeKind::Create
                } else {
                    store::ChangeKind::Save
                };
                store::save_events(c, account_id, std::slice::from_ref(&event), now)?;
                store::enqueue(c, account_id, kind, &event)
            })
            .await?;
        Ok(())
    }

    /// Takes the event off the copy and queues its removal, which tells
    /// the guests unless the account is only a guest itself
    /// ([`calendar::removal_notify`]).
    ///
    /// The queue's own tests write through this seam; the app and the
    /// assistant go through [`Self::change`].
    #[cfg(test)]
    pub(crate) async fn remove(
        &self,
        account_id: AccountId,
        calendar: &str,
        id: &str,
    ) -> Result<(), SyncError> {
        let (calendar, id) = (calendar.to_string(), id.to_string());
        self.db
            .write(move |c| {
                let held = store::event(c, account_id, &calendar, &id)?.unwrap_or_else(|| Event {
                    calendar: calendar.clone(),
                    id: id.clone(),
                    ..Event::default()
                });
                store::remove_events(c, account_id, &calendar, std::slice::from_ref(&id))?;
                let notify = calendar::removal_notify(&held, Notify::Guests);
                store::enqueue_after(
                    c,
                    account_id,
                    store::ChangeKind::Remove,
                    &held,
                    None,
                    None,
                    notify,
                )
                .map(drop)
            })
            .await?;
        Ok(())
    }

    /// Sends the account's queue in order, waiting behind a refresh
    /// already under way, since a person's own edit should still go out.
    /// A change the provider turns down leaves the queue and comes back as
    /// a `TurnedDown`, with the provider's version in the copy. A failure
    /// that may pass, such as the network going, or one about the whole
    /// account stops the send and leaves that change and the rest queued
    /// for next time.
    pub async fn send(&self, account_id: AccountId) -> Result<Vec<TurnedDown>, SyncError> {
        match self.send_reporting(account_id).await {
            (_, Some(err)) => Err(err),
            (turned_down, None) => Ok(turned_down),
        }
    }

    /// [`Self::send`] that hands over the changes it dropped also when a
    /// later step fails, since the person has to hear of each of them.
    pub async fn send_reporting(
        &self,
        account_id: AccountId,
    ) -> (Vec<TurnedDown>, Option<SyncError>) {
        let _run = self.running.lock().await;
        self.send_locked(account_id).await
    }

    /// `send`'s body, for a caller that already holds `running`:
    /// `refresh_due` takes it once for the whole pass and calls this
    /// directly, since the lock is not reentrant.
    async fn send_locked(&self, account_id: AccountId) -> (Vec<TurnedDown>, Option<SyncError>) {
        let mut turned_down = Vec::new();
        let failed = self.send_queue(account_id, &mut turned_down).await.err();
        (turned_down, failed)
    }

    /// Walks the queue. Each change turned down goes into `turned_down` as
    /// it happens, so an error later in the walk does not lose it.
    async fn send_queue(
        &self,
        account_id: AccountId,
        turned_down: &mut Vec<TurnedDown>,
    ) -> Result<(), SyncError> {
        let Some(calendar) = self.calendar(account_id)? else {
            return Ok(());
        };
        // The list goes first: an event below may sit on a calendar made
        // here, which has Google's id only once its creation went out.
        self.send_list(&calendar, account_id, turned_down).await?;
        self.retry_waiting_for_access(account_id).await?;
        self.note_switch(&calendar, account_id).await?;
        let mut after = 0;
        while let Some(change) = self
            .db
            .read(move |c| store::next_change(c, account_id, after))
            .await?
        {
            let seq = change.seq;
            after = seq;
            if let Some(old) = store::left_behind(&change.calendar) {
                match self.db.write(move |c| store::settle_left(c, account_id, seq)).await? {
                    store::Left::Waiting => {}
                    // The same row, now naming the new server's event.
                    store::Left::Moved => after = seq - 1,
                    store::Left::Kept => turned_down.push(TurnedDown {
                        account_id,
                        calendar: old.to_string(),
                        event: change.event.clone(),
                        title: title_of(&change),
                        reason: Some(gettext("this account's calendars moved to another server, which does not have this event")),
                        left_out: None,
                        kept_theirs: Vec::new(),
                        without_teams: false,
                    }),
                }
                continue;
            }
            if change.kind == store::ChangeKind::Move {
                let turned_before = turned_down.len();
                if let Some(first) = self.send_move(&calendar, &change, turned_down).await? {
                    after = after.min(first - 1);
                }
                if turned_down.len() > turned_before {
                    after = 0;
                }
                continue;
            }
            if change.kind == store::ChangeKind::Answer {
                let turned_before = turned_down.len();
                self.send_answer(&calendar, &change, turned_down).await?;
                if turned_down.len() > turned_before {
                    after = 0;
                }
                continue;
            }
            let create = change.kind == store::ChangeKind::Create;
            // The body as it went out, once the queue has uploaded its
            // waiting files, and the files that had moved.
            let mut attempted = change.body.clone();
            let mut left_out = Vec::new();
            let answer = match change.kind {
                store::ChangeKind::Remove => calendar
                    .remove_event(
                        &change.calendar,
                        &change.event,
                        change.etag.as_deref(),
                        change.notify,
                    )
                    .await
                    .map(|()| None),
                // A move and an answer went out above.
                store::ChangeKind::Create
                | store::ChangeKind::Save
                | store::ChangeKind::Move
                | store::ChangeKind::Answer => {
                    let Some(body) = change.body.clone() else {
                        // A row `enqueue` gives a Create or Save always
                        // carries a body; one that does not has nothing
                        // left to send.
                        self.db.write(move |c| store::dequeue(c, seq)).await?;
                        continue;
                    };
                    match self.prepare_attachments(&calendar, &change, body).await? {
                        Err(err) => Err(err),
                        Ok((body, missing)) => {
                            attempted = Some(body.clone());
                            left_out = missing;
                            match calendar
                                .put_event(&body, change.etag.as_deref(), create, change.notify)
                                .await
                            {
                                // The id is one this computer made, so a 409
                                // means an earlier send of this create reached
                                // Google and its answer was lost. An edit made
                                // since sits in the body, so it goes out as a
                                // change.
                                Err(BackendError::Changed) if create => {
                                    calendar.put_event(&body, None, false, change.notify).await
                                }
                                other => other,
                            }
                            .map(Some)
                        }
                    }
                }
            };
            let answer = self.count_fault(Queue::Events, seq, answer);
            let turned_before = turned_down.len();
            match (change.kind, answer) {
                (_, Ok(Some(mut sent))) => {
                    sent.pending = false;
                    let kept_theirs = std::mem::take(&mut sent.kept_theirs);
                    let teams_refused = sent.teams_refused;
                    let mut attempted = attempted
                        .clone()
                        .expect("a create or save always has a body");
                    let new_etag = sent.etag.clone();
                    // A provider may name a new event or a changed occurrence
                    // itself, as Graph does.
                    let renamed = (sent.id != attempted.id).then(|| attempted.id.clone());
                    if renamed.is_some() {
                        attempted.id = sent.id.clone();
                    }
                    let (held, landed) = (Arc::clone(&self.held), Arc::clone(&self.landed));
                    let (local, provider_id) = (renamed.clone(), attempted.id.clone());
                    // The held change, which `commit` and `revert` read, has
                    // to follow the rename together with the rows, so none
                    // of them runs between the two.
                    let mut waiting_change = match &local {
                        Some(_) => Some(self.waiting.lock().await),
                        None => None,
                    };
                    let waiting = self
                        .db
                        .write(move |c| {
                            // Every row and queued change moves to the
                            // provider's id first, so the comparison below
                            // and any later change name the event the
                            // provider knows.
                            if let Some(local) = &renamed {
                                store::rename_event(
                                    c,
                                    account_id,
                                    &attempted.calendar,
                                    local,
                                    &attempted.id,
                                )?;
                            }
                            // An edit or a delete made while this change
                            // was in flight wins over the answer.
                            if store::finish_change(c, account_id, seq, &attempted, &new_etag)? {
                                // A held change owns the row, and its commit
                                // or revert settles it with this answer.
                                let owned = owns(&held, account_id, &sent.calendar, &sent.id)
                                    || renamed.as_deref().is_some_and(|local| {
                                        owns(&held, account_id, &sent.calendar, local)
                                    });
                                if owned {
                                    keep_landed(&landed, account_id, sent);
                                } else {
                                    store::save_events(
                                        c,
                                        account_id,
                                        &[sent],
                                        crate::now_millis(),
                                    )?;
                                }
                            }
                            store::first_waiting_on(c, seq)
                        })
                        .await?;
                    if let Some(local) = &local {
                        let calendar = &change.calendar;
                        for key in self.held.lock().expect("copy poisoned").iter_mut() {
                            if key.account_id == account_id
                                && key.calendar == *calendar
                                && key.id == *local
                            {
                                key.id.clone_from(&provider_id);
                            }
                        }
                        if let Some(Some(held)) = waiting_change.as_deref_mut()
                            && held.account_id == account_id
                        {
                            store::rename_in_hold(
                                &mut held.steps,
                                &mut held.before,
                                calendar,
                                local,
                                &provider_id,
                            );
                        }
                    }
                    drop(waiting_change);
                    // A change waiting on this one that the send already
                    // walked past, because it sat earlier in the queue,
                    // goes out now.
                    if let Some(first) = waiting {
                        after = after.min(first - 1);
                    }
                    turned_down.extend(left_out.drain(..).map(|file| TurnedDown {
                        account_id,
                        calendar: change.calendar.clone(),
                        event: change.event.clone(),
                        title: title_of(&change),
                        reason: None,
                        left_out: Some(file),
                        kept_theirs: Vec::new(),
                        without_teams: false,
                    }));
                    if teams_refused {
                        turned_down.push(TurnedDown {
                            account_id,
                            calendar: change.calendar.clone(),
                            event: change.event.clone(),
                            title: title_of(&change),
                            reason: None,
                            left_out: None,
                            kept_theirs: Vec::new(),
                            without_teams: true,
                        });
                    }
                    if !kept_theirs.is_empty() {
                        turned_down.push(TurnedDown {
                            account_id,
                            calendar: change.calendar.clone(),
                            event: change.event.clone(),
                            title: title_of(&change),
                            reason: None,
                            left_out: None,
                            kept_theirs,
                            without_teams: false,
                        });
                    }
                }
                // Gone already or not, the removal is done.
                (_, Ok(None)) | (store::ChangeKind::Remove, Err(BackendError::NotFound)) => {
                    let waiting = self
                        .db
                        .write(move |c| {
                            store::finish_removal(c, account_id, seq)?;
                            store::first_waiting_on(c, seq)
                        })
                        .await?;
                    if let Some(first) = waiting {
                        after = after.min(first - 1);
                    }
                }
                (store::ChangeKind::Save, Err(BackendError::NotFound)) => {
                    turned_down.push(
                        self.drop_gone(&change, gettext("deleted elsewhere"))
                            .await?,
                    );
                }
                (store::ChangeKind::Create, Err(BackendError::NotFound)) => {
                    // A new event's id cannot be missing, so it is the
                    // calendar that went: its rows in the queue outlive it.
                    turned_down.push(
                        self.drop_gone(&change, gettext("the calendar is gone"))
                            .await?,
                    );
                }
                (_, Err(BackendError::Changed)) => {
                    turned_down.push(self.take_theirs(&calendar, &change, None).await?);
                }
                (_, Err(BackendError::Refused(reason))) => {
                    turned_down.push(self.take_theirs(&calendar, &change, Some(reason)).await?);
                }
                (_, Err(err)) if holds_the_queue(&err) => return Err(err.into()),
                // Any other answer will come again for this change, so it
                // leaves the queue rather than hold every change behind it.
                (_, Err(err)) => {
                    turned_down.push(
                        self.take_theirs(&calendar, &change, Some(err.to_string()))
                            .await?,
                    );
                }
            }
            // A change turned down can put back an earlier edit that a
            // step waiting on it had folded into, in a row this send has
            // already walked past, or queue the old series' rules. Walk
            // the queue again so they go out now. A row behind `after`
            // has left, still waits, or holds an edit made while it was in
            // flight, which may go out again now.
            if turned_down.len() > turned_before {
                after = 0;
            }
        }
        Ok(())
    }

    /// What sending the row `seq` came to. A server fault holds the queue,
    /// so one the server meets every time would hold it for good: the
    /// [`MOST_FAULTS`]th answers as a refusal instead.
    fn count_fault<T>(
        &self,
        queue: Queue,
        seq: i64,
        sent: Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let mut faults = self.faults.lock().expect("copy poisoned");
        match &sent {
            Err(
                BackendError::ServerFault(_)
                | BackendError::Gmail(mailrs_gmail::GmailError::Http {
                    status: 500 | 501 | 505..,
                    ..
                }),
            ) => {
                let count = faults.entry((queue, seq)).or_default();
                *count += 1;
                if *count < MOST_FAULTS {
                    return sent;
                }
                faults.remove(&(queue, seq));
                Err(BackendError::Refused(gettext(
                    "The server could not take this request.",
                )))
            }
            Err(err) if holds_the_queue(err) => sent,
            _ => {
                faults.remove(&(queue, seq));
                sent
            }
        }
    }

    /// Whether the account's list was last read from the kind of server
    /// that serves its calendar now.
    fn listed_from_here(&self, account_id: AccountId, calendar: &AnyCalendar) -> bool {
        self.listed_from
            .lock()
            .expect("copy poisoned")
            .get(&account_id)
            == Some(&discriminant(calendar))
    }

    /// Reads the account's calendar list before its queue goes out, once
    /// per run and again whenever another kind of server serves its
    /// calendar, as when a server starts offering JMAP Calendars. The
    /// queue's changes on calendars the list lacks then wait for the new
    /// server's events ([`store::note_list`]), rather than going to it
    /// under the old server's ids, where a delete would read "not found"
    /// as done and an edit or an answer would be lost.
    async fn note_switch(
        &self,
        calendar: &AnyCalendar,
        account_id: AccountId,
    ) -> Result<(), SyncError> {
        if self.listed_from_here(account_id, calendar)
            || !self
                .db
                .read(move |c| store::has_queued(c, account_id))
                .await?
        {
            return Ok(());
        }
        let withheld = self
            .accounts
            .services(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))?
            .withheld();
        if withheld.calendar_list {
            return Ok(());
        }
        let ids: HashSet<String> = match calendar.calendars().await {
            Ok(list) => list.into_iter().map(|c| c.id).collect(),
            Err(BackendError::NeedsPermission) => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        self.db
            .write(move |c| store::note_list(c, account_id, &ids))
            .await?;
        self.listed_from
            .lock()
            .expect("copy poisoned")
            .insert(account_id, discriminant(calendar));
        // The copy's list is the old server's; read the new one next.
        self.last_list
            .lock()
            .expect("copy poisoned")
            .remove(&account_id);
        Ok(())
    }

    /// Sends one queued move. The changes of the event waiting on it go
    /// out against the version the move left, and answer for the copy
    /// themselves; with none waiting, the moved event goes in. Answers the
    /// first change waiting on the move, for the send to go back to. A
    /// move turned down drops what waits on it and reads the old calendar
    /// again, which puts the event back where it was.
    async fn send_move(
        &self,
        calendar: &AnyCalendar,
        change: &store::QueuedChange,
        turned_down: &mut Vec<TurnedDown>,
    ) -> Result<Option<i64>, SyncError> {
        let (account_id, seq) = (change.account_id, change.seq);
        let Some(body) = change.body.clone() else {
            // `enqueue_move` always writes a body; a row without one has
            // nowhere to go.
            self.db.write(move |c| store::dequeue(c, seq)).await?;
            return Ok(None);
        };
        let moving = Event {
            calendar: change.calendar.clone(),
            ..body.clone()
        };
        let sent = calendar
            .move_event(&moving, &body.calendar, change.notify)
            .await;
        match self.count_fault(Queue::Events, seq, sent) {
            Ok(mut sent) => {
                sent.pending = false;
                let (id, etag) = (change.event.clone(), sent.etag.clone());
                let waiting = self
                    .db
                    .write(move |c| {
                        if !store::finish_move(c, seq, &id, &etag)? {
                            store::save_events(c, account_id, &[sent], crate::now_millis())?;
                        }
                        store::first_waiting_on(c, seq)
                    })
                    .await?;
                Ok(waiting)
            }
            Err(BackendError::NotFound) => {
                turned_down.push(self.drop_gone(change, gettext("deleted elsewhere")).await?);
                Ok(None)
            }
            Err(err) if holds_the_queue(&err) => Err(err.into()),
            Err(BackendError::Changed) => {
                turned_down.push(self.take_theirs(calendar, change, None).await?);
                Ok(None)
            }
            Err(BackendError::Refused(reason)) => {
                turned_down.push(self.take_theirs(calendar, change, Some(reason)).await?);
                Ok(None)
            }
            Err(err) => {
                turned_down.push(
                    self.take_theirs(calendar, change, Some(err.to_string()))
                        .await?,
                );
                Ok(None)
            }
        }
    }

    /// Sends one queued answer. Google takes it on the event or the one
    /// occurrence the row names; a write the copy made of it waits only
    /// for the new version. An event gone from Google drops the answer
    /// with it, and any other refusal reads Google's version back.
    async fn send_answer(
        &self,
        calendar: &AnyCalendar,
        change: &store::QueuedChange,
        turned_down: &mut Vec<TurnedDown>,
    ) -> Result<(), SyncError> {
        let (account_id, seq) = (change.account_id, change.seq);
        let Some(reply) = change.answer.clone() else {
            // A row `enqueue_answer` wrote always carries its answer.
            self.db.write(move |c| store::dequeue(c, seq)).await?;
            return Ok(());
        };
        let sent = calendar
            .answer_event(
                &change.calendar,
                &change.event,
                &reply.me,
                reply.answer,
                reply.note.as_deref(),
            )
            .await;
        match self.count_fault(Queue::Events, seq, sent) {
            Ok(written) => {
                let (cal, id) = (change.calendar.clone(), change.event.clone());
                self.db
                    .write(move |c| {
                        store::finish_answer(c, account_id, seq, &cal, &id, &written.etag)
                    })
                    .await?;
            }
            Err(BackendError::NotFound) => {
                turned_down.push(self.drop_gone(change, gettext("deleted elsewhere")).await?)
            }
            Err(err) if holds_the_queue(&err) => return Err(err.into()),
            Err(BackendError::Refused(reason)) => {
                turned_down.push(self.take_theirs(calendar, change, Some(reason)).await?)
            }
            Err(err) => turned_down.push(
                self.take_theirs(calendar, change, Some(err.to_string()))
                    .await?,
            ),
        }
        Ok(())
    }

    /// Drops a change whose event, or whose calendar, the provider no
    /// longer has, and takes the event off the copy.
    async fn drop_gone(
        &self,
        change: &store::QueuedChange,
        reason: String,
    ) -> Result<TurnedDown, SyncError> {
        let account_id = change.account_id;
        let (seq, cal, id) = (change.seq, change.calendar.clone(), change.event.clone());
        self.db
            .write(move |c| {
                store::dequeue(c, seq)?;
                drop_waiting(c, account_id, seq)?;
                store::remove_events(c, account_id, &cal, std::slice::from_ref(&id))
            })
            .await?;
        Ok(TurnedDown {
            account_id,
            calendar: change.calendar.clone(),
            event: change.event.clone(),
            title: title_of(change),
            reason: Some(reason),
            left_out: None,
            kept_theirs: Vec::new(),
            without_teams: false,
        })
    }

    /// Drops a refused change and puts the provider's version of its
    /// event in the copy, or takes the event out when the provider has
    /// none.
    async fn take_theirs(
        &self,
        calendar: &AnyCalendar,
        change: &store::QueuedChange,
        reason: Option<String>,
    ) -> Result<TurnedDown, SyncError> {
        let account_id = change.account_id;
        let title = title_of(change);
        let reason = reason.map(|reason| refusal_words(change, reason));
        // The next read carries Google's version; forget the token so it
        // reads the calendar whole and cannot miss it.
        let (seq, cal, id) = (change.seq, change.calendar.clone(), change.event.clone());
        let restores = change.restores.clone();
        self.db
            .write(move |c| {
                store::dequeue(c, seq)?;
                for calendar in drop_waiting(c, account_id, seq)? {
                    store::set_token(c, account_id, &calendar, None, 0)?;
                }
                store::remove_events(c, account_id, &cal, std::slice::from_ref(&id))?;
                // Google took the cut and turned the new series down, so
                // the old series ends where the new one should have
                // begun. Its rules go back, against the version the cut
                // left, and the dates after the cut come back.
                if let Some(old) = restores {
                    let now = store::event(c, account_id, &old.calendar, &old.id)?
                        .unwrap_or_else(|| old.clone());
                    let whole = Event {
                        rules: old.rules,
                        pending: true,
                        ..now
                    };
                    store::save_events(
                        c,
                        account_id,
                        std::slice::from_ref(&whole),
                        crate::now_millis(),
                    )?;
                    store::enqueue(c, account_id, store::ChangeKind::Save, &whole)?;
                }
                store::set_token(c, account_id, &cal, None, 0)
            })
            .await?;
        // The token is cleared, so a read that fails here comes again at
        // the next tick. It must not hide that the change was dropped.
        let now = crate::now_millis();
        if let Err(err) = self
            .read_calendar(calendar, account_id, &change.calendar, now)
            .await
        {
            tracing::warn!(account = account_id, %err, "could not read the calendar after turning a change down");
        }
        Ok(TurnedDown {
            account_id,
            calendar: change.calendar.clone(),
            event: change.event.clone(),
            title,
            reason,
            left_out: None,
            kept_theirs: Vec::new(),
            without_teams: false,
        })
    }

    /// [`Self::hold_with`], telling the guests.
    ///
    /// The queue's own tests write through this seam; the app and the
    /// assistant go through [`Self::change`].
    #[cfg(test)]
    pub(crate) async fn hold(
        &self,
        account_id: AccountId,
        steps: Vec<Step>,
    ) -> Result<Permitted<Held>, SyncError> {
        self.hold_with(account_id, steps, Notify::Guests).await
    }

    /// Writes `steps` to the copy, marked waiting, and queues nothing. A
    /// change held before and still waiting is committed first, since only
    /// one Undo toast shows at a time. An account with no calendar answers
    /// `Unsupported`, and one whose calendar permission is withheld
    /// `NeedsPermission`, so the queue never takes a change it cannot send.
    /// `notify` says whether the provider mails the guests, and stays with
    /// the change through Undo, a restart and the queue.
    pub(crate) async fn hold_with(
        &self,
        account_id: AccountId,
        mut steps: Vec<Step>,
        notify: Notify,
    ) -> Result<Permitted<Held>, SyncError> {
        given_uids(&mut steps);
        if self.calendar(account_id)?.is_none() {
            return Err(SyncError::Backend(BackendError::Unsupported));
        }
        if self.withheld(account_id)? {
            return Ok(Permitted::NeedsPermission);
        }
        let mut waiting = self.waiting.lock().await;
        if let Some(prior) = waiting.take() {
            self.queue_held(prior).await?;
        }
        let keys = held_keys(account_id, &steps);
        let release = Release::new(&self.held, keys);
        let writes = steps.clone();
        let now = crate::now_millis();
        let before = self
            .db
            .write(move |c| {
                let before = write_steps(c, account_id, &writes, now)?;
                // Persisted in the same transaction as the rows, so a
                // crash or a quit before the Undo toast closes still has
                // this change to queue at the next start.
                store::save_holding(c, account_id, &writes, &before, notify)?;
                Ok(before)
            })
            .await?;
        release.keep();
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let held = Held {
            account_id,
            steps,
            before,
            notify,
            serial,
        };
        *waiting = Some(held.clone());
        Ok(Permitted::Done(held))
    }

    /// Queues what `held` wrote, for the next send. A change already
    /// committed, because another was held after it, stays as it is.
    pub async fn commit(&self, held: Held) -> Result<(), SyncError> {
        let mut waiting = self.waiting.lock().await;
        let Some(held) = waiting.take_if(|w| w.serial == held.serial) else {
            return Ok(());
        };
        self.queue_held(held).await
    }

    /// Puts back every row `held` touched, as it was, and queues nothing.
    /// A change already committed, because another was held after it,
    /// stays committed.
    pub async fn revert(&self, held: Held) -> Result<(), SyncError> {
        let mut waiting = self.waiting.lock().await;
        let Some(held) = waiting.take_if(|w| w.serial == held.serial) else {
            return Ok(());
        };
        let keys = held.keys();
        let _release = Release {
            held: &self.held,
            keys: keys.clone(),
        };
        let Held {
            account_id,
            steps,
            before,
            ..
        } = held;
        let now = crate::now_millis();
        let landed = Arc::clone(&self.landed);
        self.db
            .write(move |c| {
                // A row the change made, such as a new series or a first
                // changed occurrence, has no earlier version to put back.
                // `remove_events` would also take a series' changed
                // occurrences, which a save leaves alone, so only a row
                // missing from `before` goes this way.
                for step in &steps {
                    let (calendar, id) = step.key();
                    if !before.iter().any(|e| e.calendar == calendar && e.id == id) {
                        store::remove_events(c, account_id, &calendar, std::slice::from_ref(&id))?;
                    }
                }
                store::save_events(c, account_id, &before, now)?;
                // A send that finished while the change was held answered
                // for these rows, so they show what the provider took.
                store::save_events(c, account_id, &take_landed(&landed, &keys), now)?;
                store::clear_holding(c, account_id)?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Whether `held` is still the one change waiting on its Undo toast.
    /// A hold, commit or revert already under way answers `true`, so as
    /// not to say a change already gone before its own write lands. The
    /// view polls this while a toast is up: an assistant edit, which
    /// [`change`](Self::change) queues at once, commits the change waiting
    /// before it, same as holding a new one does, and the view then closes
    /// its toast instead of leaving an Undo that would do nothing.
    pub fn still_waiting(&self, held: &Held) -> bool {
        self.waiting
            .try_lock()
            .map(|w| w.as_ref().is_some_and(|w| w.serial == held.serial))
            .unwrap_or(true)
    }

    /// [`Self::apply_with`], telling the guests.
    ///
    /// The queue's own tests write through this seam; the app and the
    /// assistant go through [`Self::change`].
    #[cfg(test)]
    pub(crate) async fn apply(
        &self,
        account_id: AccountId,
        steps: Vec<Step>,
    ) -> Result<Permitted<()>, SyncError> {
        self.apply_with(account_id, steps, Notify::Guests).await
    }

    /// Writes `steps` and queues them at once, for a change with no Undo
    /// toast, such as one the assistant makes. Like `hold_with`, it commits
    /// a change still waiting on its toast first.
    ///
    /// The rows and the queue change in one transaction. A send that
    /// finishes between the two would find its own change still queued
    /// and write the provider's answer over the rows just written.
    pub(crate) async fn apply_with(
        &self,
        account_id: AccountId,
        mut steps: Vec<Step>,
        notify: Notify,
    ) -> Result<Permitted<()>, SyncError> {
        given_uids(&mut steps);
        if self.calendar(account_id)?.is_none() {
            return Err(SyncError::Backend(BackendError::Unsupported));
        }
        if self.withheld(account_id)? {
            return Ok(Permitted::NeedsPermission);
        }
        let mut waiting = self.waiting.lock().await;
        if let Some(prior) = waiting.take() {
            self.queue_held(prior).await?;
        }
        let now = crate::now_millis();
        self.db
            .write(move |c| {
                let before = write_steps(c, account_id, &steps, now)?;
                enqueue_steps(c, account_id, &steps, &before, notify)
            })
            .await?;
        Ok(Permitted::Done(()))
    }

    /// Commits the change still waiting on its Undo toast, if any: for the
    /// window closing or the app quitting.
    pub async fn commit_waiting(&self) -> Result<(), SyncError> {
        let mut waiting = self.waiting.lock().await;
        match waiting.take() {
            Some(held) => self.queue_held(held).await,
            None => Ok(()),
        }
    }

    /// Queues every change a hold left waiting when this run last
    /// stopped: no Undo toast survived a crash or a quit to close over
    /// it, so there is nothing left to revert, only to send. Call once at
    /// start, before the first read or send touches an account.
    pub async fn recover_holds(&self) -> Result<(), SyncError> {
        let found = self.db.read(store::holdings).await?;
        for (account_id, steps, before, notify) in found {
            if steps.is_empty() {
                continue;
            }
            let serial = self.serial.fetch_add(1, Ordering::Relaxed);
            self.queue_held(Held {
                account_id,
                steps,
                before,
                notify,
                serial,
            })
            .await?;
        }
        Ok(())
    }

    /// Queues a held change's steps ([`enqueue_steps`]) and releases its
    /// rows to reads.
    async fn queue_held(&self, held: Held) -> Result<(), SyncError> {
        let keys = held.keys();
        let _release = Release {
            held: &self.held,
            keys: keys.clone(),
        };
        let Held {
            account_id,
            mut steps,
            mut before,
            notify,
            ..
        } = held;
        let landed = Arc::clone(&self.landed);
        self.db
            .write(move |c| {
                // Taken in the same transaction as the queue row, so no
                // answer lands between the two and is lost.
                for answer in take_landed(&landed, &keys) {
                    with_etag(&mut steps, &mut before, &answer);
                }
                enqueue_steps(c, account_id, &steps, &before, notify)?;
                store::clear_holding(c, account_id)?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// The writes that make `edited` true of `occurrence`, and of the
    /// others in its series that `scope` covers. A one-off event, or no
    /// scope, saves the event as it is.
    /// An `edited` event on another calendar of the account moves there
    /// first, a series whole, and the other writes follow it.
    pub(crate) async fn change_steps(
        &self,
        account_id: AccountId,
        occurrence: &Occurrence,
        edited: Event,
        scope: Option<RepeatScope>,
    ) -> Result<Vec<Step>, SyncError> {
        let from = occurrence.event.calendar.clone();
        if edited.calendar == from {
            return self
                .change_steps_here(account_id, occurrence, edited, scope)
                .await;
        }
        let to = edited.calendar.clone();
        let id = occurrence
            .event
            .series
            .clone()
            .unwrap_or_else(|| occurrence.event.id.clone());
        let edited = Event {
            calendar: from.clone(),
            ..edited
        };
        let steps = self
            .change_steps_here(account_id, occurrence, edited, scope)
            .await?;
        Ok(series::to_calendar(steps, &from, &to, &id))
    }

    /// [`Self::change_steps`] for an edit that leaves the event on its
    /// calendar.
    async fn change_steps_here(
        &self,
        account_id: AccountId,
        occurrence: &Occurrence,
        edited: Event,
        scope: Option<RepeatScope>,
    ) -> Result<Vec<Step>, SyncError> {
        let Some(scope) = scope.filter(|_| series::in_series(&occurrence.event)) else {
            return Ok(vec![Step::Save(edited)]);
        };
        let Some((whole, changed)) = self.series_of(account_id, &occurrence.event).await? else {
            return Ok(vec![Step::Save(edited)]);
        };
        Ok(series::change(
            &whole,
            &changed,
            picked(occurrence),
            edited,
            scope,
            &new_event_id(),
        ))
    }

    /// The writes that delete `occurrence`, and the others `scope` covers.
    pub(crate) async fn delete_steps(
        &self,
        account_id: AccountId,
        occurrence: &Occurrence,
        scope: Option<RepeatScope>,
    ) -> Result<Vec<Step>, SyncError> {
        let alone = || {
            vec![Step::Remove {
                calendar: occurrence.event.calendar.clone(),
                id: occurrence.event.id.clone(),
            }]
        };
        let Some(scope) = scope.filter(|_| series::in_series(&occurrence.event)) else {
            return Ok(alone());
        };
        let Some((whole, changed)) = self.series_of(account_id, &occurrence.event).await? else {
            return Ok(alone());
        };
        Ok(series::delete(&whole, &changed, picked(occurrence), scope))
    }

    /// The series `event` belongs to, and its changed occurrences.
    async fn series_of(
        &self,
        account_id: AccountId,
        event: &Event,
    ) -> Result<Option<(Event, Vec<Event>)>, SyncError> {
        let calendar = event.calendar.clone();
        let id = event.series.clone().unwrap_or_else(|| event.id.clone());
        Ok(self
            .db
            .read(move |c| {
                Ok(match store::event(c, account_id, &calendar, &id)? {
                    Some(whole) => Some((
                        whole,
                        store::changed_occurrences(c, account_id, &calendar, &id)?,
                    )),
                    None => None,
                })
            })
            .await?)
    }

    /// The ids on one calendar that held changes write, and those they
    /// remove.
    fn held_in(&self, account_id: AccountId, calendar: &str) -> (Vec<String>, Vec<String>) {
        let held = self.held.lock().expect("copy poisoned");
        let mine = held
            .iter()
            .filter(|k| k.account_id == account_id && k.calendar == calendar);
        let ids = mine.clone().map(|k| k.id.clone()).collect();
        let removals = mine.filter(|k| k.removal).map(|k| k.id.clone()).collect();
        (ids, removals)
    }

    fn withheld(&self, account_id: AccountId) -> Result<bool, SyncError> {
        Ok(self
            .accounts
            .services(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))?
            .withheld()
            .calendar)
    }

    fn calendar(&self, account_id: AccountId) -> Result<Option<AnyCalendar>, SyncError> {
        Ok(self
            .accounts
            .services(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))?
            .calendar)
    }

    /// The account's own address, which names its primary calendar when
    /// the list scope is missing.
    async fn address(&self, account_id: AccountId) -> Result<String, SyncError> {
        Ok(self
            .db
            .read(move |c| mailrs_store::accounts::account(c, account_id))
            .await?
            .ok_or(SyncError::UnknownAccount(account_id))?
            .email)
    }
}

/// A provider's answer that finished on a row a held change owns.
struct Landed {
    account_id: AccountId,
    answer: Event,
}

/// Whether a held change owns event `id` on `calendar`.
fn owns(held: &Mutex<Vec<HeldKey>>, account_id: AccountId, calendar: &str, id: &str) -> bool {
    let held = held.lock().expect("copy poisoned");
    held.iter()
        .any(|k| k.account_id == account_id && k.calendar == calendar && k.id == id)
}

/// Keeps `answer` for the held change that owns its row, in place of an
/// earlier answer for the same row.
fn keep_landed(landed: &Mutex<Vec<Landed>>, account_id: AccountId, answer: Event) {
    let mut landed = landed.lock().expect("copy poisoned");
    landed.retain(|l| {
        !(l.account_id == account_id
            && l.answer.calendar == answer.calendar
            && l.answer.id == answer.id)
    });
    landed.push(Landed { account_id, answer });
}

/// Takes the answers that landed on the rows `keys` name.
fn take_landed(landed: &Mutex<Vec<Landed>>, keys: &[HeldKey]) -> Vec<Event> {
    let mut landed = landed.lock().expect("copy poisoned");
    let named = |l: &Landed| {
        keys.iter().any(|k| {
            k.account_id == l.account_id && k.calendar == l.answer.calendar && k.id == l.answer.id
        })
    };
    let (taken, kept): (Vec<Landed>, Vec<Landed>) = landed.drain(..).partition(named);
    *landed = kept;
    taken.into_iter().map(|l| l.answer).collect()
}

/// Gives every step and earlier row for `answer`'s event the etag the
/// provider answered with, so the held change goes out against the
/// version the provider now holds.
fn with_etag(steps: &mut [Step], before: &mut [Event], answer: &Event) {
    let same = |e: &Event| e.calendar == answer.calendar && e.id == answer.id;
    for step in steps.iter_mut() {
        if let Step::Save(event) | Step::Cancel(event) = step
            && same(event)
        {
            event.etag = answer.etag.clone();
        }
    }
    for event in before.iter_mut().filter(|e| same(e)) {
        event.etag = answer.etag.clone();
    }
}

/// Gives each new event among `steps` its UID before the copy or the
/// queue sees it, so both carry the same one, and a create tried again
/// after a lost answer finds the event the first try made.
fn given_uids(steps: &mut [Step]) {
    for step in steps {
        if let Step::Save(event) = step {
            give_uid(event);
        }
    }
}

/// [`given_uids`] for one event: a new one, with no version and no series.
fn give_uid(event: &mut Event) {
    if event.uid.trim().is_empty() && event.etag.is_empty() && event.series.is_none() {
        event.uid = calendar::made_uid(&event.id);
    }
}

/// Writes `steps` to the copy, marked waiting, and answers each row they
/// touched as it was, with a removed or moved series' changed
/// occurrences, for Undo to put back and the queue to name.
fn write_steps(
    c: &rusqlite::Connection,
    account_id: AccountId,
    steps: &[Step],
    now: EpochMillis,
) -> mailrs_store::Result<Vec<Event>> {
    let mut touched: Vec<(String, String)> = Vec::new();
    for step in steps {
        let key = step.key();
        if !touched.contains(&key) {
            touched.push(key);
        }
    }
    let removals: HashSet<(String, String)> = steps
        .iter()
        .filter(|s| matches!(s, Step::Remove { .. }))
        .map(Step::key)
        .collect();
    let mut before = Vec::new();
    for key in &touched {
        let (calendar, id) = key;
        before.extend(store::event(c, account_id, calendar, id)?);
        // Removing a series takes its changed occurrences off the copy
        // too, so Undo must have them to put back.
        if removals.contains(key) {
            before.extend(store::changed_occurrences(c, account_id, calendar, id)?);
        }
    }
    // A move takes the event off its old calendar, a series with its
    // changed occurrences, so Undo must have them all.
    for step in steps {
        if let Step::Move { from, id, .. } = step {
            before.extend(store::event(c, account_id, from, id)?);
            before.extend(store::changed_occurrences(c, account_id, from, id)?);
        }
    }
    for step in steps {
        match step {
            Step::Save(event) | Step::Cancel(event) => {
                let event = Event {
                    pending: true,
                    ..event.clone()
                };
                store::save_events(c, account_id, std::slice::from_ref(&event), now)?;
            }
            Step::Remove { calendar, id } => {
                store::remove_events(c, account_id, calendar, std::slice::from_ref(id))?;
            }
            Step::Move { from, to, id } => {
                let leaving: Vec<Event> = before
                    .iter()
                    .filter(|e| {
                        &e.calendar == from && (&e.id == id || e.series.as_ref() == Some(id))
                    })
                    .map(|e| Event {
                        calendar: to.clone(),
                        pending: &e.id == id,
                        ..e.clone()
                    })
                    .collect();
                store::remove_events(c, account_id, from, std::slice::from_ref(id))?;
                store::save_events(c, account_id, &leaving, now)?;
            }
        }
    }
    Ok(before)
}

/// Queues `steps`, whose rows were `before`. A new event goes out as a
/// create; an occurrence, which has no etag before its first change, as a
/// change of that occurrence. Each step waits on the one before it, so a
/// split's new series goes out only once Google took the cut, and its
/// removals only once Google took the new series; a step turned down
/// drops the steps after it. The new series carries the old one as it
/// was, to put back if Google takes the cut and turns the new series down.
fn enqueue_steps(
    c: &rusqlite::Connection,
    account_id: AccountId,
    steps: &[Step],
    before: &[Event],
    notify: Notify,
) -> mailrs_store::Result<()> {
    let cut_from = cut_series(steps, before);
    let mut lead = None;
    for step in steps {
        let seq = match step {
            Step::Save(event) => {
                let queued =
                    store::pending_ids(c, account_id, &event.calendar)?.contains(&event.id);
                let kind = if event.etag.is_empty() && event.series.is_none() && !queued {
                    store::ChangeKind::Create
                } else {
                    store::ChangeKind::Save
                };
                let event = Event {
                    pending: true,
                    ..event.clone()
                };
                let restores = cut_from.filter(|_| kind == store::ChangeKind::Create);
                store::enqueue_after(c, account_id, kind, &event, lead, restores, notify)?
            }
            // The cancelled row stays in the copy; the provider
            // gets a delete of that occurrence.
            Step::Cancel(event) => store::enqueue_after(
                c,
                account_id,
                store::ChangeKind::Remove,
                event,
                lead,
                None,
                notify,
            )?,
            Step::Remove { calendar, id } => {
                let prior = before
                    .iter()
                    .find(|e| &e.calendar == calendar && &e.id == id)
                    .cloned()
                    .unwrap_or_else(|| Event {
                        calendar: calendar.clone(),
                        id: id.clone(),
                        ..Event::default()
                    });
                store::enqueue_after(
                    c,
                    account_id,
                    store::ChangeKind::Remove,
                    &prior,
                    lead,
                    None,
                    notify,
                )?
            }
            Step::Move { from, to, id } => {
                let prior = before
                    .iter()
                    .find(|e| &e.calendar == from && &e.id == id)
                    .cloned()
                    .unwrap_or_else(|| Event {
                        id: id.clone(),
                        ..Event::default()
                    });
                let moving = Event {
                    calendar: to.clone(),
                    ..prior
                };
                store::enqueue_move(c, account_id, from, &moving, lead, notify)?
            }
        };
        lead = seq.or(lead);
    }
    Ok(())
}

/// Stores one page of a calendar read, leaving alone every event a queued
/// or held change of ours still owns, and every occurrence of a series on
/// its way out, which a read must not bring back to stand alone.
#[expect(
    clippy::too_many_arguments,
    reason = "each is part of one page and where it lands"
)]
pub(crate) fn store_page(
    c: &rusqlite::Connection,
    account_id: AccountId,
    calendar_id: &str,
    (held, held_removals): (Vec<String>, Vec<String>),
    mut events: Vec<Event>,
    mut removed: Vec<String>,
    whole_series: Vec<String>,
    mark: EpochMillis,
) -> mailrs_store::Result<()> {
    let mut pending = store::pending_ids(c, account_id, calendar_id)?;
    pending.extend(held);
    let mut removing = store::removing_ids(c, account_id, calendar_id)?;
    removing.extend(held_removals);
    events.retain(|e| {
        !pending.contains(&e.id) && !e.series.as_ref().is_some_and(|s| removing.contains(s))
    });
    removed.retain(|e| !pending.contains(e));
    store::save_events(c, account_id, &events, mark)?;
    store::remove_events(c, account_id, calendar_id, &removed)?;
    // A series the page gives whole names every changed occurrence it
    // still has, so any other the copy holds went elsewhere. A series with
    // a change of ours waiting keeps what it has until that change lands.
    for series in whole_series.iter().filter(|s| !pending.contains(*s)) {
        let kept: Vec<String> = events
            .iter()
            .filter(|e| e.series.as_ref() == Some(series))
            .map(|e| e.id.clone())
            .collect();
        store::keep_occurrences(c, account_id, calendar_id, series, &kept)?;
    }
    Ok(())
}

/// The occurrence a person picked: a changed occurrence knows its place
/// in the series, and a plain one starts where the series put it.
fn picked(occurrence: &Occurrence) -> Picked {
    Picked {
        original_start: occurrence.event.original_start.unwrap_or(occurrence.start),
        start: occurrence.start,
    }
}

/// Drops the changes waiting on the row `seq`, which the provider turned
/// down, and takes their events off the copy: a split's new series never
/// reached the provider, and the next whole read of each calendar
/// answered brings back what the provider still holds. An earlier edit a
/// dropped step had folded into stays queued and shows again. Answers
/// the calendars touched.
fn drop_waiting(
    c: &rusqlite::Connection,
    account_id: AccountId,
    seq: i64,
) -> mailrs_store::Result<HashSet<String>> {
    let mut calendars = HashSet::new();
    for dropped in store::drop_waiting_on(c, seq)? {
        match dropped {
            store::Dropped::Gone { calendar, event } => {
                store::remove_events(c, account_id, &calendar, std::slice::from_ref(&event))?;
                calendars.insert(calendar);
            }
            store::Dropped::Kept {
                body: Some(body), ..
            } => {
                let body = Event {
                    pending: true,
                    ..*body
                };
                store::save_events(
                    c,
                    account_id,
                    std::slice::from_ref(&body),
                    crate::now_millis(),
                )?;
            }
            store::Dropped::Kept { body: None, .. } => {}
        }
    }
    Ok(calendars)
}

/// The series as it was before `steps` cut it short, when they split it:
/// the first step saves an event `before` holds with other rules.
fn cut_series<'a>(steps: &[Step], before: &'a [Event]) -> Option<&'a Event> {
    let Some(Step::Save(cut)) = steps.first() else {
        return None;
    };
    before
        .iter()
        .find(|e| e.calendar == cut.calendar && e.id == cut.id)
        .filter(|old| !old.rules.is_empty() && old.rules != cut.rules)
}

/// The provider's reason for turning `change` down, in words the person
/// can act on. A new out-of-office or focus-time entry is refused on an
/// account Google Calendar does not offer them on, which nothing could
/// tell ahead of time for an address on its own domain; the words say
/// which accounts have them and keep the provider's own after.
fn refusal_words(change: &store::QueuedChange, reason: String) -> String {
    let status_entry = change.kind == store::ChangeKind::Create
        && change
            .body
            .as_ref()
            .is_some_and(|body| body.kind.decline().is_some());
    if !status_entry {
        return reason;
    }
    fill(
        &gettext(
            "Google Calendar offers out of office and focus time only on some work and school accounts ({reason})",
        ),
        &[("reason", &reason)],
    )
}

/// The title of the event a queued change writes, to say which one the
/// provider turned down.
fn title_of(change: &store::QueuedChange) -> String {
    match (&change.body, &change.answer) {
        (Some(body), _) => body.title.clone(),
        (None, Some(answer)) => answer.title.clone(),
        (None, None) => String::new(),
    }
}

/// Whether a failed send should stop and keep the change for the next
/// one: the network or the rate limit may pass, and a sign-in, a
/// permission or an API switched off concerns the account, not the
/// change, so dropping the change would lose it for nothing.
fn holds_the_queue(err: &BackendError) -> bool {
    err.is_transient()
        || matches!(
            err,
            BackendError::NeedsReauth
                | BackendError::NeedsPermission
                | BackendError::ApiDisabled { .. }
                | BackendError::Unsupported
        )
}

/// The lone calendar an account keeps once `calendar.events` is granted
/// but the list scope is not: Google answers the primary calendar under
/// the account's own address, and that address needs no list permission.
/// Only the list can say the calendar's zone, so it stays empty, and a new
/// event on it names no zone and takes the calendar's own on Google.
fn primary_fallback(address: &str) -> Calendar {
    Calendar {
        id: address.to_string(),
        name: address.to_string(),
        color: String::new(),
        access: Access::Owner,
        zone: String::new(),
        primary: true,
        shown: true,
        hidden: false,
        reminders: Vec::new(),
        all_day_reminders: None,
        ..Default::default()
    }
}
