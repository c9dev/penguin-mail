//! The thread list, as Swift shows it: `client`'s listing run, with this
//! crate's adapters of its two ports.
//!
//! Each list Swift opens is a [`ListHandle`]. Its run, and both adapters,
//! live on the owner's thread in what the owner keeps there, and the
//! handle reaches them through the same path as every other call; nothing
//! of theirs crosses a thread. The [`ListSink`] is called on the owner's
//! thread.
//!
//! An answer for a mailbox that left the screen never reaches the sink:
//! the run hands every answer through its feed's ticket, which a newer
//! mailbox made stale, and drops it there, as it does for the GTK window.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::listing::core_lists::CoreLists;
use mailrs_client::listing::feed::{Named, Refresh};
use mailrs_client::listing::navigation::{Navigation, neighbour};
use mailrs_client::listing::on_screen::{Redraw, Revealed};
use mailrs_client::listing::{ListingRun, Lists, Pane};
use mailrs_client::press::aftermath::{Aftermath, Cause};
use mailrs_client::sending::Clock;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{Account, AccountId, Category, ChangeEvent, Label, Target, ThreadSummary};
use mailrs_sync::{Listing, Loaded, Mailbox, Outcome, Scope, View};

use crate::PenguinMail;
use crate::accounts::{self, MailboxKey};
use crate::events::{EngineEvent, EngineListener};
use crate::owner::{Owned, Preferences, TaskSpawner};

#[cfg(feature = "fake")]
mod held;

/// A thread, as Swift names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ThreadKey {
    pub account: i64,
    pub thread_id: String,
    /// The one message a row stands for when the list does not group
    /// conversations; None for the whole thread.
    pub message_id: Option<String>,
}

/// One row of the thread list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadRow {
    pub account: i64,
    pub thread_id: String,
    /// Set when the row stands for one message, as it does when the list
    /// does not group conversations.
    pub message_id: Option<String>,
    pub subject: String,
    /// Who sent the newest message, or, in Sent, whom it went to.
    pub from: String,
    pub snippet: String,
    /// When the newest message came, in milliseconds since the epoch.
    pub date: i64,
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
    /// How many messages the thread holds.
    pub count: u32,
}

impl From<ThreadSummary> for ThreadRow {
    fn from(row: ThreadSummary) -> ThreadRow {
        ThreadRow {
            account: row.account_id,
            thread_id: row.id,
            message_id: row.message_id,
            subject: row.subject,
            from: row.from,
            snippet: row.snippet,
            date: row.last_message_at,
            unread: row.unread,
            flagged: row.starred,
            attachments: row.has_attachments,
            count: u32::try_from(row.message_count).unwrap_or(0),
        }
    }
}

fn rows(rows: Vec<ThreadSummary>) -> Vec<ThreadRow> {
    rows.into_iter().map(ThreadRow::from).collect()
}

/// Where a list's rows go. Swift implements it; every call comes on the
/// owner's thread, so an implementation hops to its own actor. Each call
/// says what the rows are now, so the list on screen never has to work
/// out what changed.
#[uniffi::export(with_foreign)]
pub trait ListSink: Send + Sync {
    /// The first page of the mailbox, in place of every row, with the
    /// list's title. `more` says a next page follows.
    fn set_rows(&self, rows: Vec<ThreadRow>, title: String, more: bool);
    /// The next page, after the rows there.
    fn append(&self, rows: Vec<ThreadRow>, more: bool);
    /// Every row, as the list holds them now that some threads changed.
    fn replace(&self, rows: Vec<ThreadRow>);
    /// These rows left the mailbox. `next` is the row to open when the one
    /// the list was told is selected is among them, chosen as the GTK
    /// window does: the one after, or the one before when the reader was
    /// moving up and the setting follows their direction.
    fn drop_rows(&self, gone: Vec<ThreadKey>, next: Option<ThreadKey>);
    /// A mailbox is on its way: the spinner in place of the rows.
    fn loading(&self);
    /// Listing failed, in words for the person.
    fn failed(&self, reason: String);
    /// The list now shows `mailbox`: a search it started, or the mailbox
    /// it went back to when the search ended. Mail actions name it as the
    /// mailbox they were picked from.
    fn showing(&self, mailbox: MailboxKey);
}

/// Lets this crate's tests make a listing's answer arrive late: what
/// `listed` gives back is awaited after the core answered for `mailbox`
/// and before the run hears the answer. A search's stored rows are held
/// under its `Mailbox::Search`.
#[cfg(feature = "fake")]
pub trait Hold: Send + Sync {
    fn listed(&self, mailbox: &Mailbox) -> Option<futures::future::BoxFuture<'static, ()>>;
}

static NEXT_LIST: AtomicU64 = AtomicU64::new(0);

/// A thread list Swift has open. Dropping it closes the list.
#[derive(uniffi::Object)]
pub struct ListHandle {
    /// Weak, so an open list does not keep the core alive.
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens a thread list that hands its rows to `sink`. It lists
    /// nothing until a mailbox is shown.
    pub fn open_list(self: Arc<Self>, sink: Arc<dyn ListSink>) -> Arc<ListHandle> {
        self.open_list_with(sink, None)
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_list`], with `hold` deciding when each listing's
    /// answer reaches the run, for this crate's tests.
    #[cfg(feature = "fake")]
    pub fn open_list_holding(
        mail: &Arc<PenguinMail>,
        sink: Arc<dyn ListSink>,
        hold: Arc<dyn Hold>,
    ) -> Arc<ListHandle> {
        Arc::clone(mail).open_list_with(sink, Some(hold))
    }

    fn open_list_with(
        self: Arc<Self>,
        sink: Arc<dyn ListSink>,
        hold: Option<Holding>,
    ) -> Arc<ListHandle> {
        let key = NEXT_LIST.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let list = OpenList::new(owned, sink, hold);
            owned.lists.borrow_mut().insert(key, Rc::clone(&list));
            list.start();
        });
        Arc::new(ListHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn Hold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

#[uniffi::export]
impl ListHandle {
    /// Puts `mailbox` on screen and lists it.
    pub fn show(&self, mailbox: MailboxKey) {
        self.on_list(move |list| list.ask(Asked::Show(mailbox)));
    }

    /// Lists the next page, when there is one and none is on its way.
    pub fn more(&self) {
        self.on_list(|list| list.ask(Asked::More));
    }

    /// Lists the mailbox on screen again, leaving its rows up until the
    /// new ones land.
    pub fn reload(&self) {
        self.on_list(|list| list.ask(Asked::Reload));
    }

    /// Says which row the reader has open, or none. `by_reader` is true
    /// when the reader moved to it, which tells the list which way they
    /// are going, and false when the window moved the selection itself.
    /// The list uses the direction to choose the row to open when this
    /// one leaves.
    pub fn selected(&self, key: Option<ThreadKey>, by_reader: bool) {
        self.on_list(move |list| list.shared.select(key, by_reader));
    }

    /// The search field's text changed to `text`, as the GTK window's
    /// search entry says: a pause in typing searches the mail on this
    /// computer, and from three letters on the servers too, in the
    /// account on screen or in every account when the mailbox spans
    /// them. Empty text puts the mailbox back. An answer for text since
    /// changed never reaches the sink.
    pub fn typed(&self, text: String) {
        self.on_list(move |list| list.ask(Asked::Typed(text)));
    }

    /// Enter in the search field: searches for `text` at once, as far as
    /// the servers.
    pub fn search(&self, text: String) {
        self.on_list(move |list| list.ask(Asked::Search(text)));
    }

    /// The search field closed: a search still out stops, and the mailbox
    /// the search started from comes back.
    pub fn end_search(&self) {
        self.on_list(|list| list.ask(Asked::EndSearch));
    }
}

impl ListHandle {
    fn on_list(&self, job: impl FnOnce(&Rc<OpenList>) + Send + 'static) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let list = owned.lists.borrow().get(&key).cloned();
            if let Some(list) = list {
                job(&list);
            }
        });
    }
}

impl Drop for ListHandle {
    fn drop(&mut self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            owned.lists.borrow_mut().remove(&key);
        });
    }
}

/// What Swift asked a list for.
enum Asked {
    Show(MailboxKey),
    Typed(String),
    Search(String),
    EndSearch,
    More,
    Reload,
}

/// One open list on the owner: its run, and what both adapters share.
pub(crate) struct OpenList {
    run: Rc<ListingRun>,
    shared: Rc<Shared>,
    /// What Swift asked for before the accounts were first read, which a
    /// listing needs: kept in order until then. None once they were read.
    waiting: RefCell<Option<Vec<Asked>>>,
    /// The newest read of the accounts, so an older one that answers
    /// last changes nothing.
    reads: Cell<u64>,
    /// A read since the last one landed asked to list again.
    relist: Cell<bool>,
}

/// What the window holds in the GTK app, as both adapters read it.
struct Shared {
    core: Rc<Core>,
    settings: Rc<dyn Preferences>,
    sink: Arc<dyn ListSink>,
    /// Swift's listener, told when the sidebar's counts are stale.
    listener: Arc<dyn EngineListener>,
    tasks: TaskSpawner,
    /// The accounts with mail and their labels, in the sidebar's order.
    accounts: RefCell<Vec<(Account, Vec<Label>)>>,
    /// The rows Swift holds, in the list's order.
    rows: RefCell<Vec<ThreadSummary>>,
    /// The row the reader has open, as Swift last said.
    selection: RefCell<Option<ThreadKey>>,
    /// Which way the reader has been moving between rows.
    navigation: RefCell<Navigation>,
    /// The run, which says what the list shows once a search starts or
    /// ends. Weak, since the run holds this.
    run: RefCell<std::rc::Weak<ListingRun>>,
}

fn key_of(row: &ThreadSummary) -> ThreadKey {
    ThreadKey {
        account: row.account_id,
        thread_id: row.id.clone(),
        message_id: row.message_id.clone(),
    }
}

impl Shared {
    fn select(&self, key: Option<ThreadKey>, by_reader: bool) {
        let position = key.as_ref().and_then(|key| {
            self.rows
                .borrow()
                .iter()
                .position(|row| key_of(row) == *key)
        });
        // Advancing the selection is not a navigation gesture.
        match by_reader {
            true => self.navigation.borrow_mut().selected(position),
            false => self.navigation.borrow_mut().position = position,
        }
        *self.selection.borrow_mut() = key;
    }

    /// The row to open once `gone` leave, when the open one is among them:
    /// the one below, or the one above when the reader was moving up and
    /// the setting says to follow their direction, and the other side at
    /// the end of the list. The rule is the GTK list's.
    fn next_after(&self, gone: &[ThreadKey]) -> Option<ThreadKey> {
        let selected = self.selection.borrow().clone()?;
        if !gone.contains(&selected) {
            return None;
        }
        let keys: Vec<ThreadKey> = self.rows.borrow().iter().map(key_of).collect();
        let hole = keys.iter().position(|key| *key == selected)?;
        let remaining: Vec<&ThreadKey> = keys.iter().filter(|key| !gone.contains(key)).collect();
        let at = keys[..hole]
            .iter()
            .filter(|key| !gone.contains(key))
            .count();
        let follow = self.settings.settings().follow_selection_direction;
        let backwards = follow && self.navigation.borrow().backwards;
        // The leaving rows count as one row in the list the rule reads.
        let chosen = neighbour(remaining.len() + 1, at, at, backwards)?;
        remaining
            .get(if chosen < at { chosen } else { chosen - 1 })
            .map(|key| (*key).clone())
    }
}

impl OpenList {
    /// Where to land when `gone` leave; see [`Shared::next_after`].
    pub(crate) fn next_after(&self, gone: &[ThreadKey]) -> Option<ThreadKey> {
        self.shared.next_after(gone)
    }
}

impl OpenList {
    fn new(owned: &Rc<Owned>, sink: Arc<dyn ListSink>, hold: Option<Holding>) -> Rc<OpenList> {
        let shared = Rc::new(Shared {
            core: Rc::clone(&owned.core),
            settings: Rc::clone(&owned.settings),
            sink,
            listener: Arc::clone(&owned.listener),
            tasks: owned.tasks.spawner(),
            accounts: RefCell::default(),
            rows: RefCell::default(),
            selection: RefCell::default(),
            navigation: RefCell::default(),
            run: RefCell::default(),
        });
        let clock = OwnerClock {
            core: Rc::clone(&owned.core),
            tasks: owned.tasks.spawner(),
        };
        let lists = CoreLists::new(Rc::clone(&owned.core), Rc::new(clock));
        let lists: Rc<dyn Lists> = match hold {
            #[cfg(feature = "fake")]
            Some(hold) => Rc::new(held::HeldLists { lists, hold }),
            _ => Rc::new(lists),
        };
        let category = owned.settings.settings().default_category;
        let run = Rc::new(ListingRun::new(
            category,
            Rc::new(ListPane(Rc::clone(&shared))),
            lists,
        ));
        *shared.run.borrow_mut() = Rc::downgrade(&run);
        Rc::new(OpenList {
            run,
            shared,
            waiting: RefCell::new(Some(Vec::new())),
            reads: Cell::new(0),
            relist: Cell::new(false),
        })
    }

    /// Reads the accounts, then does what Swift asked for meanwhile.
    fn start(self: &Rc<Self>) {
        self.read_accounts(false);
    }

    fn ask(&self, asked: Asked) {
        if let Some(waiting) = self.waiting.borrow_mut().as_mut() {
            waiting.push(asked);
            return;
        }
        match asked {
            Asked::Show(key) => {
                let mailbox = key.mailbox(&self.shared.accounts.borrow());
                self.run.change(|screen| Some(screen.show(mailbox, false)));
            }
            Asked::Typed(text) => self.run.typed(&text),
            Asked::Search(text) => self.run.entered(&text),
            Asked::EndSearch => self.run.search_bar_closed(),
            Asked::More => self.run.scrolled_to_end(),
            Asked::Reload => self.run.reload(),
        }
    }

    /// Hands an engine event to the run, as the GTK window does.
    pub(crate) fn heard(self: &Rc<Self>, event: &ChangeEvent) {
        if self.waiting.borrow().is_some() {
            // Nothing is listed yet, and the first read sees the change.
            return;
        }
        match event {
            // An account going offline and back changes the sidebar, not
            // the rows.
            ChangeEvent::AccountStateChanged { .. } => self.read_accounts(false),
            ChangeEvent::LabelsChanged { .. } => self.read_accounts(true),
            ChangeEvent::ThreadsChanged {
                account_id,
                thread_ids,
            } => self.run.changed(
                thread_ids
                    .iter()
                    .map(|id| (*account_id, id.clone()))
                    .collect(),
            ),
            ChangeEvent::NewMail { .. } => self.run.everything(),
            ChangeEvent::LabelsPlaced { .. }
            | ChangeEvent::WriteFailed { .. }
            | ChangeEvent::WaitingOnGmail { .. }
            | ChangeEvent::ArchiveMade { .. } => {}
        }
    }

    /// Brings the list in line after `cause`, as the GTK window's
    /// `after_mail` does for its own: what [`Aftermath`] says the store's
    /// change events leave stale. Answers it, for what the owner does
    /// once for every list; None while nothing is listed yet.
    pub(crate) fn after_mail(
        self: &Rc<Self>,
        cause: Cause,
        outcome: &Outcome,
    ) -> Option<Aftermath> {
        if self.waiting.borrow().is_some() {
            return None;
        }
        let after = Aftermath::of(cause, &self.run.mailbox(), outcome);
        let done = &outcome.done;
        if after.drop_rows {
            ListPane(Rc::clone(&self.shared)).drop_rows(done);
        }
        if after.prune {
            self.run.prune(done.to_vec());
        }
        if after.relist_remote {
            self.shared.core.forget_remote();
            self.run.reload_remote();
        }
        if after.refresh {
            self.run.everything();
        }
        Some(after)
    }

    /// The mailbox on screen.
    pub(crate) fn mailbox(&self) -> Mailbox {
        self.run.mailbox()
    }

    /// Lists the mailbox on screen again.
    pub(crate) fn everything(self: &Rc<Self>) {
        if self.waiting.borrow().is_none() {
            self.run.everything();
        }
    }

    /// The accounts, or how the sidebar shows them, changed. The order
    /// they are listed in and the settings a listing reads may be new, so
    /// the mailbox on screen lists again.
    pub(crate) fn accounts_changed(self: &Rc<Self>) {
        self.read_accounts(true);
    }

    /// Reads the accounts and their labels and lets the run know which
    /// are still there, as the GTK window's `read_accounts` does. With
    /// `relist`, the mailbox on screen lists again.
    fn read_accounts(self: &Rc<Self>, relist: bool) {
        let read = self.reads.get() + 1;
        self.reads.set(read);
        self.relist.set(self.relist.get() || relist);
        let this = Rc::clone(self);
        self.shared.tasks.spawn(Box::pin(async move {
            let settings = this.shared.settings.settings();
            let answer = accounts::read(&this.shared.core, &settings).await;
            if this.reads.get() != read {
                return;
            }
            match answer {
                Ok(read) => this.accounts_read(read),
                Err(err) => {
                    tracing::warn!(error = %err, "could not read the accounts for a list");
                    // A list still waiting lists with what it has.
                    this.ready();
                }
            }
        }));
    }

    fn accounts_read(self: &Rc<Self>, read: accounts::Read) {
        let relist = self.relist.replace(false);
        self.run
            .accounts_live(&read.every.iter().copied().collect());
        let labels: HashSet<(AccountId, String)> = read
            .mail
            .iter()
            .flat_map(|(account, labels)| labels.iter().map(|l| (account.id, l.id.clone())))
            .collect();
        self.run.mailboxes_live(&labels);
        let still = mailrs_client::listing::on_screen::still_there(&self.run.mailbox(), &read.mail);
        *self.shared.accounts.borrow_mut() = read.mail;
        if self.waiting.borrow().is_some() {
            return self.ready();
        }
        match self.run.transition(|screen| screen.accounts_read(still)) {
            // Showing the inbox lists it.
            Some(redraw) => self.run.carry(redraw),
            None if relist => self.run.reload(),
            None => {}
        }
    }

    /// The accounts were read once: what Swift asked for runs now, in
    /// the order it asked.
    fn ready(&self) {
        let Some(waiting) = self.waiting.borrow_mut().take() else {
            return;
        };
        for asked in waiting {
            self.ask(asked);
        }
    }
}

/// The list, as the listing run reads and changes it. Reads answer from
/// what the list holds; changes go to the sink.
struct ListPane(Rc<Shared>);

impl ListPane {
    fn accounts(&self) -> Vec<Account> {
        self.0
            .accounts
            .borrow()
            .iter()
            .map(|(account, _)| account.clone())
            .collect()
    }

    fn offers(&self, account_id: AccountId) -> mailrs_sync::Offers {
        let running = self.0.core.account(account_id);
        mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()))
    }
}

impl Pane for ListPane {
    fn scope(&self) -> Scope {
        Scope::of_mail_accounts(&self.accounts())
    }

    fn view(&self, mailbox: &Mailbox, category: Category) -> View {
        let settings = self.0.settings.settings();
        let ids: Vec<AccountId> = self.accounts().iter().map(|a| a.id).collect();
        let splits =
            mailrs_client::offered::inbox_bar(settings.inbox_categories, mailbox, &ids, |id| {
                self.offers(id)
            })
            .is_some();
        accounts::view(&settings, splits.then_some(category))
    }

    fn follows(&self, mailbox: &Mailbox) -> Option<(AccountId, String)> {
        // A folder on an account whose mail sits in one mailbox at a time
        // is followed once listed, as in the GTK window.
        match mailbox {
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } if !self.offers(*account_id).labels => Some((*account_id, label_id.clone())),
            _ => None,
        }
    }

    fn loaded(&self) -> Loaded {
        Loaded::rows(&self.0.rows.borrow())
    }

    fn redraw(&self, redraw: &Redraw) {
        // Another mailbox, or another shape of the same one: its rows
        // are not there yet. The GTK window keeps the old rows up for the
        // moment a stored mailbox takes; Swift is told outright.
        if redraw.leave && redraw.list.is_some() {
            self.loading();
        }
        // The GTK window moves its sidebar's row, or clears it for a
        // search; Swift hears the mailbox the run now shows.
        if redraw.sidebar.is_some() {
            let run = self.0.run.borrow().upgrade();
            if let Some(key) = run.and_then(|run| MailboxKey::of(&run.mailbox())) {
                self.0.sink.showing(key);
            }
        }
    }

    fn refreshing(&self, _refresh: &Refresh) {
        // The GTK window reads its counts again whenever the store's
        // changes list it again; Swift reads them when told they are
        // stale. The changes reach the open conversations themselves.
        self.0.listener.changed(EngineEvent::CountsStale);
    }

    fn set_rows(&self, listing: Listing) {
        // Whether a next page follows, which `more` lists. The GTK list
        // shows its More button on a narrower rule, but asks for the next
        // page on scrolling whenever there is one.
        let more = listing.more;
        // A new mailbox starts without a direction, as the GTK list does.
        *self.0.navigation.borrow_mut() = Navigation::default();
        *self.0.rows.borrow_mut() = listing.rows.clone();
        self.0
            .sink
            .set_rows(rows(listing.rows), listing.title, more);
    }

    fn append(&self, listing: Listing) {
        let more = listing.more;
        self.0
            .rows
            .borrow_mut()
            .extend(listing.rows.iter().cloned());
        self.0.sink.append(rows(listing.rows), more);
    }

    fn replace(&self, changed: &[Named], fresh: Vec<ThreadSummary>, _title: &str, _subtitle: &str) {
        // As the GTK list does: the changed threads' rows go, and their
        // fresh rows go in where the list's order puts them.
        let sort = self.0.settings.settings().list_sort;
        let held = {
            let mut held = self.0.rows.borrow_mut();
            held.retain(|row| {
                !changed
                    .iter()
                    .any(|(account_id, id)| *account_id == row.account_id && *id == row.id)
            });
            for row in fresh {
                let at = held.partition_point(|kept| sort.cmp(kept, &row).is_lt());
                held.insert(at, row);
            }
            held.clone()
        };
        self.0.sink.replace(rows(held));
    }

    fn drop_rows(&self, gone: &[Target]) {
        // Chosen before the rows go, while the open one still has its place.
        let leaving: Vec<ThreadKey> = gone
            .iter()
            .map(|target| ThreadKey {
                account: target.account_id,
                thread_id: target.thread_id.clone(),
                message_id: target.message_id.clone(),
            })
            .collect();
        let next = self.0.next_after(&leaving);
        self.0
            .rows
            .borrow_mut()
            .retain(|row| !gone.contains(&Target::from_row(row)));
        self.0.sink.drop_rows(leaving, next);
    }

    fn preview_arrived(&self, _target: &Target, _text: &str) {
        // Swift asks for no previews yet.
    }

    fn loading(&self) {
        self.0.rows.borrow_mut().clear();
        self.0.sink.loading();
    }

    fn select(&self, _revealed: Revealed) {
        // Nothing opens a thread from outside the native window yet.
    }

    fn failed(&self, err: &anyhow::Error) {
        self.0.sink.failed(with_reason(
            &gettext("Could not load mail: {reason}"),
            err,
            &[],
        ));
    }
}

/// The owner's main loop, as the listing run's and the thread run's
/// clock: waits run on the core's runtime, and work starts among the
/// owner's tasks.
#[derive(Clone)]
pub(crate) struct OwnerClock {
    pub(crate) core: Rc<Core>,
    pub(crate) tasks: TaskSpawner,
}

impl Clock for OwnerClock {
    fn sleep(&self, time: Duration) -> LocalBoxFuture<'static, ()> {
        let timer = self
            .core
            .runtime()
            .spawn(async move { tokio::time::sleep(time).await });
        Box::pin(async move {
            let _ = timer.await;
        })
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        self.tasks.spawn(work);
    }
}
