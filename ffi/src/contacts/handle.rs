//! The Contacts space the main window shows, read through the Contacts run
//! of `mailrs_client` and drawn as records. One handle is one space on
//! screen; closing it drops every answer still on its way.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::contacts::book::{self, Stored};
use mailrs_client::contacts::lists::List;
use mailrs_client::contacts::ops::{self, CoreWriter};
use mailrs_client::contacts::run::{
    Answer, ApiOff, ContactsRun, Context, Desk, Lane, Leave, ListData, PageData, Port,
};
use mailrs_client::core::Core;
use mailrs_client::format::{set_account_colors, set_account_labels};
use mailrs_client::settings::Change;
use mailrs_domain::{Account, AccountId};
use mailrs_store::address_book::{self, Contact, MailWith};

use super::records::{
    ContactLaneData, ContactListData, ContactManyData, ContactPageData, ContactsQuestionData,
    ContactsSidebarData,
};
use crate::ApiOffData;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// Where the space goes. Swift implements it; every call comes on the
/// owner's thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait ContactsSink: Send + Sync {
    /// The sidebar: the lists, the groups and the accounts.
    fn sidebar(&self, sidebar: ContactsSidebarData);
    /// The list column, in place of what was drawn.
    fn list(&self, list: ContactListData);
    /// The page column, in place of what was drawn.
    fn page(&self, page: ContactPageData);
    /// The People API banner, or none to take it down.
    fn banner(&self, off: Option<ApiOffData>);
    /// The Undo lane, or none to take it down.
    fn lane(&self, lane: Option<ContactLaneData>);
    /// A move would lose what the form holds: ask, then answer through
    /// `ContactsHandle::left`.
    fn question(&self, question: ContactsQuestionData);
    /// The book changed: contacts were added, changed or deleted.
    fn changed(&self);
}

/// Lets this crate's tests hold an answer back until the space closed.
#[cfg(feature = "fake")]
pub trait ContactsHold: Send + Sync {
    /// Awaited once the work is done and before the answer is drawn.
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn ContactsHold>;

static NEXT_CONTACTS: AtomicU64 = AtomicU64::new(0);

type Run = ContactsRun<OwnerPort, SinkDesk>;

/// A Contacts space Swift has open, on the owner.
pub(crate) struct OpenContacts {
    sink: Arc<dyn ContactsSink>,
    run: RefCell<Option<Rc<Run>>>,
    pub(crate) closed: Cell<bool>,
}

impl OpenContacts {
    pub(crate) fn run(&self) -> Option<Rc<Run>> {
        self.run.borrow().clone()
    }
}

/// The copy, the mailbox and the key ring, as the run reaches them.
pub(crate) struct OwnerPort {
    owned: RcWeak<Owned>,
    core: Rc<Core>,
    /// The accounts as the last load read them.
    accounts: RefCell<Vec<Account>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

impl OwnerPort {
    /// A write changed the book: the composers' suggestions and the faces
    /// read it again. A space that closed while the write ran still gets
    /// here, so what the composers offer never keeps a deleted person.
    fn composers_stale(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.composing.people.stale();
            owned.faces.stale();
        }
    }

    #[cfg(feature = "fake")]
    async fn held(&self, what: &str) {
        if let Some(hold) = self.hold.as_ref().and_then(|h| h.answering(what)) {
            hold.await;
        }
    }

    #[cfg(not(feature = "fake"))]
    async fn held(&self, _what: &str) {}
}

impl Port for OwnerPort {
    fn storing(&self) -> Option<mailrs_client::sending::Busy> {
        Some(self.owned.upgrade()?.sending.storing())
    }

    fn load(&self) -> Answer<'_, Result<Stored, String>> {
        Box::pin(async move {
            let owned = self.owned.upgrade().ok_or("Contacts closed")?;
            let accounts = self
                .core
                .read(mailrs_store::accounts::list_accounts)
                .await
                .map_err(|e| e.to_string())?;
            let settings = owned.settings.settings();
            // Chips and words name accounts through these.
            set_account_labels(crate::recipients::labels(&accounts, &settings));
            set_account_colors(
                settings
                    .account_colors
                    .iter()
                    .filter_map(|(email, index)| {
                        let id = accounts.iter().find(|a| a.email == *email)?.id;
                        Some((id, *index))
                    })
                    .collect(),
            );
            super::records::set_photo_dir(self.core.contacts().photo_dir().to_owned());
            *self.accounts.borrow_mut() = accounts;
            let stored = book::load(&self.core).await.map_err(|e| e.to_string());
            self.held("load").await;
            stored
        })
    }

    fn context(&self) -> Context {
        let accounts = self.accounts.borrow().clone();
        let books = self.core.contacts();
        let local: HashSet<AccountId> = accounts
            .iter()
            .filter(|a| books.is_local(a.id))
            .map(|a| a.id)
            .collect();
        Context {
            settings: self
                .owned
                .upgrade()
                .map(|o| o.settings.settings())
                .unwrap_or_default(),
            demo: self.core.demo,
            accounts,
            local,
        }
    }

    fn mail(&self, emails: Vec<String>) -> Answer<'_, MailWith> {
        Box::pin(async move {
            let found = self
                .core
                .read(move |c| address_book::mail_with(c, &emails))
                .await
                .unwrap_or_default();
            self.held("mail").await;
            found
        })
    }

    fn key(&self, emails: Vec<String>) -> Answer<'_, bool> {
        Box::pin(async move {
            let held = self.core.gpg(move |pgp| pgp.keys_for(&emails)).await;
            self.held("key").await;
            held.is_ok_and(|keys| !keys.is_empty() && keys.iter().all(|k| k.key.is_some()))
        })
    }

    fn today(&self) -> chrono::NaiveDate {
        chrono::Local::now().date_naive()
    }

    fn api_off(&self) -> Option<ApiOff> {
        let keeper = self.owned.upgrade()?.contacts_keeper()?;
        keeper.off().map(|(service, enable_url)| ApiOff {
            service,
            enable_url,
        })
    }

    fn now(&self) -> mailrs_domain::EpochMillis {
        mailrs_sync::now_millis()
    }

    fn change(&self, change: Change) {
        if let Some(owned) = self.owned.upgrade() {
            owned.change_settings(change);
        }
    }
}

impl ops::Port for OwnerPort {
    fn demo(&self) -> bool {
        CoreWriter(&self.core).demo()
    }

    fn photo_dir(&self) -> std::path::PathBuf {
        CoreWriter(&self.core).photo_dir()
    }

    fn new_key(&self) -> String {
        CoreWriter(&self.core).new_key()
    }

    async fn write<T, F>(&self, change: F) -> anyhow::Result<T>
    where
        F: FnOnce(&ops::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        // The demo deletes through here, and a space that closed while a
        // write ran still gets its answer: the write stays written.
        self.held("write").await;
        let done = CoreWriter(&self.core).write(change).await?;
        self.composers_stale();
        Ok(done)
    }

    async fn put_photo(&self, path: std::path::PathBuf, bytes: Vec<u8>) -> anyhow::Result<()> {
        CoreWriter(&self.core).put_photo(path, bytes).await
    }

    async fn books(&self, account: AccountId) -> anyhow::Result<Vec<(String, String)>> {
        CoreWriter(&self.core).books(account).await
    }

    async fn create(
        &self,
        account: AccountId,
        fields: ops::ContactFields,
    ) -> anyhow::Result<mailrs_sync::Permitted<Contact>> {
        let made = CoreWriter(&self.core).create(account, fields).await?;
        self.composers_stale();
        Ok(made)
    }

    async fn update(
        &self,
        account: AccountId,
        resource: String,
        fields: ops::ContactFields,
    ) -> anyhow::Result<mailrs_sync::Permitted<Contact>> {
        let made = CoreWriter(&self.core)
            .update(account, resource, fields)
            .await?;
        self.composers_stale();
        Ok(made)
    }

    async fn remove(&self, contact: Contact) -> anyhow::Result<()> {
        self.held("remove").await;
        CoreWriter(&self.core).remove(contact).await?;
        self.composers_stale();
        Ok(())
    }
}

/// What the run draws, sent to Swift's sink.
pub(crate) struct SinkDesk {
    sink: Arc<dyn ContactsSink>,
    owned: RcWeak<Owned>,
}

impl Desk for SinkDesk {
    fn sidebar(&self, sidebar: mailrs_client::contacts::lists::Sidebar) {
        self.sink.sidebar(sidebar.into());
    }

    fn list(&self, list: ListData) {
        self.sink.list(list.into());
    }

    fn page(&self, page: PageData) {
        super::commands::note_page(&page);
        self.sink.page(page.into());
    }

    fn banner(&self, off: Option<ApiOff>) {
        self.sink.banner(off.map(|o| ApiOffData {
            service: o.service,
            enable_url: o.enable_url,
        }));
    }

    fn lane(&self, lane: Option<Lane>) {
        self.sink.lane(lane.map(|l| ContactLaneData {
            words: l.words,
            undo: l.undo,
            token: l.token,
            seconds: l.seconds as u32,
        }));
    }

    fn birthdays_changed(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.reload_calendars();
        }
    }

    fn contacts_changed(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.contacts_added();
        }
        self.sink.changed();
    }

    fn images_changed(&self) {}
}

impl Owned {
    /// The book changed: the composers' suggestions and the faces read
    /// the books again, and Swift hears of it.
    pub(crate) fn contacts_added(&self) {
        self.composing.people.stale();
        self.faces.stale();
        self.listener
            .changed(crate::events::EngineEvent::ContactsChanged);
    }

    /// Sends the delete the lane of `run` holds, before its window or the
    /// app goes. A quit waits for it, since the count is taken here and not
    /// when the job first runs.
    fn let_deletes_go(self: &Rc<Self>, run: Rc<Run>) {
        if !run.holds_deletes() {
            return;
        }
        let storing = self.sending.storing();
        let owned = Rc::clone(self);
        self.tasks.spawner().spawn(Box::pin(async move {
            run.send_held_deletes().await;
            drop(storing);
            owned.contacts_added();
            owned.reload_contacts();
        }));
    }

    /// [`Owned::let_deletes_go`] for every open Contacts.
    pub(crate) fn let_all_deletes_go(self: &Rc<Self>) {
        let open: Vec<_> = self.contacts_open.borrow().values().cloned().collect();
        for run in open.iter().filter_map(|contacts| contacts.run()) {
            self.let_deletes_go(run);
        }
    }

    /// Every open Contacts reads the book again.
    pub(crate) fn reload_contacts(&self) {
        let open: Vec<_> = self.contacts_open.borrow().values().cloned().collect();
        for contacts in open {
            if let Some(run) = contacts.run() {
                self.tasks.spawner().spawn(Box::pin(async move {
                    run.reload().await;
                }));
            }
        }
    }
}

/// The Contacts space the main window shows. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct ContactsHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// What the page column says while `count` rows are selected, and the
    /// words of the button that deletes them all.
    pub fn contacts_many_words(&self, count: u32) -> ContactManyData {
        let words = mailrs_client::contacts::lists::many_words(count as usize);
        ContactManyData {
            title: words.title,
            delete: words.delete,
        }
    }

    /// The mail search for every message to or from `emails`.
    pub fn contacts_mail_query(&self, emails: Vec<String>) -> String {
        mailrs_client::contacts::page::mail_query(&emails)
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the Contacts space: the sidebar, the list and the first
    /// person are sent to `sink` as they are read. The address books are
    /// read again, and a permission Google withheld is said.
    pub async fn open_contacts(
        self: Arc<Self>,
        sink: Arc<dyn ContactsSink>,
    ) -> Result<Arc<ContactsHandle>, FfiError> {
        self.open_contacts_with(sink, None).await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_contacts`], with `hold` deciding when each
    /// answer is drawn, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_contacts_holding(
        self: Arc<Self>,
        sink: Arc<dyn ContactsSink>,
        hold: Arc<dyn ContactsHold>,
    ) -> Result<Arc<ContactsHandle>, FfiError> {
        self.open_contacts_with(sink, Some(hold)).await
    }

    async fn open_contacts_with(
        self: Arc<Self>,
        sink: Arc<dyn ContactsSink>,
        #[cfg(feature = "fake")] hold: Option<Holding>,
        #[cfg(not(feature = "fake"))] _hold: Option<std::convert::Infallible>,
    ) -> Result<Arc<ContactsHandle>, FfiError> {
        let key = NEXT_CONTACTS.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let port = OwnerPort {
                    owned: Rc::downgrade(&owned),
                    core: Rc::clone(&owned.core),
                    accounts: RefCell::default(),
                    #[cfg(feature = "fake")]
                    hold,
                };
                let desk = SinkDesk {
                    sink: Arc::clone(&sink),
                    owned: Rc::downgrade(&owned),
                };
                let run = Rc::new(ContactsRun::new(port, desk));
                let open = Rc::new(OpenContacts {
                    sink,
                    run: RefCell::new(Some(Rc::clone(&run))),
                    closed: Cell::new(false),
                });
                super::commands::forget();
                owned.contacts_open.borrow_mut().insert(key, open);
                // The books are read again, asking for a permission that
                // is missing; the page reads the copy meanwhile.
                let reading = Rc::clone(&owned);
                owned.tasks.spawner().spawn(Box::pin(async move {
                    reading.read_contacts(true).await;
                }));
                owned.tasks.spawner().spawn(Box::pin(async move {
                    run.reload().await;
                }));
            })
        })
        .await?;
        Ok(Arc::new(ContactsHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }
}

impl ContactsHandle {
    /// Runs `job` on the owner's thread with this space's run, unless it
    /// has closed: then nothing runs and `closed` is answered.
    pub(super) async fn on_open<T: Send + 'static>(
        &self,
        closed: T,
        job: impl FnOnce(Rc<Run>, Arc<dyn ContactsSink>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Ok(closed);
        };
        let key = self.key;
        mail.run(move |owned| -> LocalBoxFuture<'static, T> {
            let open = owned
                .contacts_open
                .borrow()
                .get(&key)
                .filter(|open| !open.closed.get())
                .and_then(|open| Some((open.run()?, Arc::clone(&open.sink))));
            match open {
                Some((run, sink)) => job(run, sink),
                None => Box::pin(async move { closed }),
            }
        })
        .await
    }
}

/// Says a move's question to the sink, when the form holds typing.
pub(super) fn asked(sink: &Arc<dyn ContactsSink>, leave: Leave) {
    if let Leave::Ask(q) = leave {
        sink.question(ContactsQuestionData {
            heading: q.heading,
            body: q.body,
            keep: q.keep,
            discard: q.discard,
        });
    }
}

#[uniffi::export]
impl ContactsHandle {
    /// The sidebar as it stands now.
    pub async fn sidebar(&self) -> Result<Option<ContactsSidebarData>, FfiError> {
        self.on_open(None, |run, _| {
            Box::pin(async move { Some(run.sidebar().into()) })
        })
        .await
    }

    /// Shows a list by its id, such as `all`, `vips`, `group:Family` or
    /// `account:2`. A form that holds typing asks first.
    pub async fn show_list(&self, id: String) -> Result<(), FfiError> {
        let Some(list) = List::from_id(&id) else {
            return Ok(());
        };
        self.on_open((), move |run, sink| {
            Box::pin(async move { asked(&sink, run.show_list(list).await) })
        })
        .await
    }

    /// The search field changed.
    pub async fn search(&self, query: String) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.search(&query).await })
        })
        .await
    }

    /// Selects a row, or none. A form that holds typing asks first.
    pub async fn select(&self, id: Option<String>) -> Result<(), FfiError> {
        self.on_open((), move |run, sink| {
            Box::pin(async move { asked(&sink, run.select(id).await) })
        })
        .await
    }

    /// Reads the book again and draws everything again.
    pub async fn reload(&self) -> Result<(), FfiError> {
        self.on_open((), |run, _| Box::pin(async move { run.reload().await }))
            .await
    }

    /// The answer to a question the sink was asked: discard what the form
    /// holds and go on, or keep editing.
    pub async fn left(&self, discard: bool) -> Result<(), FfiError> {
        self.on_open((), move |run, _| {
            Box::pin(async move { run.left(discard).await })
        })
        .await
    }

    /// Closes the space: answers still on their way are dropped, and a
    /// delete the lane holds goes to its account.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let open = owned.contacts_open.borrow_mut().remove(&key);
            if let Some(open) = open {
                super::commands::forget();
                open.closed.set(true);
                if let Some(run) = open.run() {
                    run.close();
                    owned.let_deletes_go(run);
                }
            }
        });
    }
}

impl Drop for ContactsHandle {
    fn drop(&mut self) {
        self.close();
    }
}
