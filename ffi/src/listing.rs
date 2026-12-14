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

use mailrs_client::core::Core;
use mailrs_client::listing::feed::{Named, Refresh};
use mailrs_client::listing::on_screen::{Redraw, Revealed};
use mailrs_client::listing::{FollowAccount, ListingRun, Lists, Pane, Work};
use mailrs_client::wanted::Answer;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{
    Account, AccountId, Category, ChangeEvent, Folder, Label, Target, ThreadSummary,
};
use mailrs_sync::{Changed, Listing, Loaded, Mailbox, Scope, Stop, View};

use crate::PenguinMail;
use crate::accounts::{self, MailboxKey};
use crate::owner::{Owned, Preferences, TaskSpawner};

/// A thread, as Swift names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ThreadKey {
    pub account: i64,
    pub thread_id: String,
}

/// One row of the thread list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadRow {
    pub account: i64,
    pub thread_id: String,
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
    /// These rows left the mailbox.
    fn drop_rows(&self, gone: Vec<ThreadKey>);
    /// A mailbox is on its way: the spinner in place of the rows.
    fn loading(&self);
    /// Listing failed, in words for the person.
    fn failed(&self, reason: String);
}

/// Lets this crate's tests make a listing's answer arrive late: what
/// `listed` gives back is awaited after the core answered for `mailbox`
/// and before the run hears the answer.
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
    tasks: TaskSpawner,
    /// The accounts with mail and their labels, in the sidebar's order.
    accounts: RefCell<Vec<(Account, Vec<Label>)>>,
    /// The rows Swift holds, in the list's order.
    rows: RefCell<Vec<ThreadSummary>>,
}

impl OpenList {
    fn new(owned: &Rc<Owned>, sink: Arc<dyn ListSink>, hold: Option<Holding>) -> Rc<OpenList> {
        let shared = Rc::new(Shared {
            core: Rc::clone(&owned.core),
            settings: Rc::clone(&owned.settings),
            sink,
            tasks: owned.tasks.spawner(),
            accounts: RefCell::default(),
            rows: RefCell::default(),
        });
        let lists = CoreLists {
            core: Rc::clone(&owned.core),
            tasks: owned.tasks.spawner(),
            reader: RefCell::new(None),
            hold,
        };
        let category = owned.settings.settings().default_category;
        let run = Rc::new(ListingRun::new(
            category,
            Rc::new(ListPane(Rc::clone(&shared))),
            Rc::new(lists),
        ));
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

    /// An account was added or removed.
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
        let still = still_there(&self.run.mailbox(), &read.mail);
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

/// Whether `mailbox` is still there once the accounts read as `mail`: a
/// mailbox of one account goes with it, and a label goes when its account
/// no longer lists it. The GTK window's rule, which its own `still_there`
/// keeps.
fn still_there(mailbox: &Mailbox, mail: &[(Account, Vec<Label>)]) -> bool {
    match mailbox {
        Mailbox::Label {
            account_id,
            label_id,
            ..
        } => mail
            .iter()
            .any(|(a, labels)| a.id == *account_id && labels.iter().any(|l| &l.id == label_id)),
        _ => mailbox
            .account()
            .is_none_or(|id| mail.iter().any(|(a, _)| a.id == id)),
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
    }

    fn refreshing(&self, _refresh: &Refresh) {
        // Swift hears the same changes through its listener and reads the
        // counts again itself.
    }

    fn set_rows(&self, listing: Listing) {
        // Whether a next page follows, which `more` lists. The GTK list
        // shows its More button on a narrower rule, but asks for the next
        // page on scrolling whenever there is one.
        let more = listing.more;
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
        self.0
            .rows
            .borrow_mut()
            .retain(|row| !gone.contains(&Target::from_row(row)));
        let gone = gone
            .iter()
            .map(|target| ThreadKey {
                account: target.account_id,
                thread_id: target.thread_id.clone(),
            })
            .collect();
        self.0.sink.drop_rows(gone);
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

/// The store, the servers and the owner's tasks, as the listing run asks
/// them. The GTK window's adapter, `CoreLists`, makes the same calls; this
/// one waits and starts work on the owner instead of on GLib.
struct CoreLists {
    core: Rc<Core>,
    tasks: TaskSpawner,
    /// The mailbox whose first page set the cursors the next pages of a
    /// server mailbox read on.
    reader: RefCell<Option<(Mailbox, Arc<mailrs_client::core::Lists>)>>,
    hold: Option<Holding>,
}

impl CoreLists {
    /// Gives each first page its own cursors before work reaches the
    /// runtime, so an older task that starts later cannot reset them.
    fn reader(&self, mailbox: &Mailbox, held: &Loaded) -> Arc<mailrs_client::core::Lists> {
        let mut current = self.reader.borrow_mut();
        if held.count > 0 {
            if let Some((shown, reader)) = current.as_ref()
                && shown == mailbox
            {
                return Arc::clone(reader);
            }
            return Arc::new(self.core.lists().reader());
        }
        let reader = Arc::new(self.core.lists().reader());
        *current = Some((mailbox.clone(), Arc::clone(&reader)));
        reader
    }

    /// `answer`, once the test's hold lets it through.
    #[cfg(feature = "fake")]
    async fn held<T>(&self, mailbox: &Mailbox, answer: T) -> T {
        let held = self.hold.as_ref().and_then(|hold| hold.listed(mailbox));
        if let Some(held) = held {
            held.await;
        }
        answer
    }

    #[cfg(not(feature = "fake"))]
    async fn held<T>(&self, _mailbox: &Mailbox, answer: T) -> T {
        let _ = &self.hold;
        answer
    }
}

impl Lists for CoreLists {
    fn is_remote(&self, mailbox: &Mailbox, scope: &Scope) -> bool {
        self.core.lists().is_remote_in(mailbox, scope)
    }

    fn list(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        held: Loaded,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = if matches!(
            &mailbox,
            Mailbox::Label { .. } | Mailbox::Standard { .. } | Mailbox::Unified(_)
        ) && self.core.lists().is_remote_in(&mailbox, &scope)
        {
            self.reader(&mailbox, &held)
        } else {
            self.core.lists()
        };
        let asked = mailbox.clone();
        let call = self
            .core
            .call(async move { lists.list(&mailbox, &scope, &view, held).await });
        Box::pin(async move { self.held(&asked, call.await).await })
    }

    fn cached_page(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.core.lists();
        Box::pin(
            self.core
                .call(async move { lists.cached_page(&mailbox, &scope, &view).await }),
        )
    }

    fn stored_search(
        &self,
        query: String,
        only: Option<AccountId>,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.core.lists();
        Box::pin(
            self.core
                .call(async move { lists.stored_search(&query, only, &scope, &view).await }),
        )
    }

    fn server_search(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        stop: Stop,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.core.lists();
        Box::pin(self.core.call(async move {
            lists
                .list_until(&mailbox, &scope, &view, Loaded::nothing(), &stop)
                .await
        }))
    }

    fn changed(
        &self,
        mailbox: Mailbox,
        named: Vec<Named>,
        view: View,
    ) -> Answer<'_, Option<Changed>> {
        let lists = self.core.lists();
        let call = self
            .core
            .call(async move { lists.changed(&mailbox, &named, &view).await });
        Box::pin(async move { call.await.unwrap_or(None) })
    }

    fn gone_from(&self, folder: Folder, targets: Vec<Target>) -> Answer<'_, Vec<Target>> {
        let actions = self.core.actions();
        let call = self
            .core
            .call(async move { actions.gone_from(folder, &targets).await });
        Box::pin(async move { call.await.unwrap_or_default() })
    }

    fn account(&self, account_id: AccountId) -> Option<FollowAccount> {
        self.core.account(account_id).map(FollowAccount::of)
    }

    fn follow(
        &self,
        account_id: AccountId,
        server_mailbox: String,
    ) -> Answer<'_, anyhow::Result<()>> {
        let account = self.core.account(account_id);
        Box::pin(async move {
            let account = account.ok_or(mailrs_sync::SyncError::UnknownAccount(account_id))?;
            self.core
                .call(async move { account.follow_mailbox(&server_mailbox).await })
                .await
        })
    }

    fn preview(&self, target: Target) -> Answer<'_, anyhow::Result<Option<String>>> {
        let lists = self.core.lists();
        Box::pin(self.core.call(async move { lists.preview(target).await }))
    }

    fn sleep(&self, time: Duration) -> Answer<'_, ()> {
        // The core's runtime keeps the time; its task answers here.
        let timer = self
            .core
            .runtime()
            .spawn(async move { tokio::time::sleep(time).await });
        Box::pin(async move {
            let _ = timer.await;
        })
    }

    fn spawn(&self, work: Work) {
        self.tasks.spawn(work);
    }
}
