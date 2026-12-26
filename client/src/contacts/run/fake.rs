//! A port and a desk for the tests: the book is a list of prepared reads,
//! and each read can be held back until the test lets it go.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use chrono::NaiveDate;
use mailrs_domain::{Account, AccountState};
use mailrs_store::address_book::{self, Contact, MailWith};
use tokio::sync::Notify;

use super::*;
use crate::contacts::ops::fake::Fake;
use crate::format::{AccountName, set_account_labels};

/// A book of two accounts and some people.
pub fn stored(people: &[(AccountId, &str, &str)]) -> Stored {
    Stored {
        contacts: people
            .iter()
            .map(|(account, name, email)| Contact {
                account_id: *account,
                resource: format!("r/{account}/{email}"),
                name: Some((*name).into()),
                emails: vec![(*email).into()],
                ..Contact::default()
            })
            .collect(),
        links: Vec::new(),
        correspondents: Vec::new(),
        images: Vec::new(),
        seen: HashMap::new(),
    }
}

pub fn context() -> Context {
    set_account_labels(HashMap::from([
        (
            1,
            AccountName {
                short: "Work".into(),
                full: "work".into(),
            },
        ),
        (
            2,
            AccountName {
                short: "Fernwood".into(),
                full: "fern".into(),
            },
        ),
    ]));
    Context {
        accounts: [(1, "a@x.example"), (2, "b@x.example")]
            .iter()
            .map(|(id, email)| Account {
                mail_off: false,
                id: *id,
                email: email.to_string(),
                state: AccountState::Ok,
                provider: Default::default(),
                provider_name: None,
            })
            .collect(),
        demo: false,
        settings: Settings {
            contact_accounts: vec!["a@x.example".into(), "b@x.example".into()],
            ..Settings::default()
        },
        local: HashSet::new(),
    }
}

pub struct FakePort {
    /// The store the writes go to and a load falls back to.
    pub(crate) store: Fake,
    pub changes: RefCell<Vec<Change>>,
    pub settings: RefCell<Settings>,
    loads: RefCell<VecDeque<Result<Stored, String>>>,
    load_gate: RefCell<Option<Rc<Notify>>>,
    mail_gate: RefCell<Option<Rc<Notify>>>,
    pub mail: RefCell<HashMap<String, MailWith>>,
    pub key: bool,
    pub reads: RefCell<Vec<String>>,
    pub off: RefCell<Option<ApiOff>>,
}

impl FakePort {
    pub fn new(loads: Vec<Result<Stored, String>>) -> Rc<FakePort> {
        Rc::new(FakePort {
            store: Fake::new(false),
            changes: RefCell::default(),
            settings: RefCell::new(context().settings),
            loads: RefCell::new(loads.into()),
            load_gate: RefCell::default(),
            mail_gate: RefCell::default(),
            mail: RefCell::default(),
            key: false,
            reads: RefCell::default(),
            off: RefCell::default(),
        })
    }

    /// Puts `people` in the store, which a load reads when no prepared one
    /// is left.
    pub fn over_store(people: &[(AccountId, &str, &str)]) -> Rc<FakePort> {
        let port = FakePort::new(Vec::new());
        let book = stored(people);
        address_book::save(&port.store.conn.lock().unwrap(), &book.contacts).unwrap();
        port
    }

    /// The next load waits for the test to let it go.
    pub fn hold_load(&self) -> Rc<Notify> {
        let gate = Rc::new(Notify::new());
        *self.load_gate.borrow_mut() = Some(gate.clone());
        gate
    }

    /// The next mail read waits for the test to let it go.
    pub fn hold_mail(&self) -> Rc<Notify> {
        let gate = Rc::new(Notify::new());
        *self.mail_gate.borrow_mut() = Some(gate.clone());
        gate
    }

    pub fn count(&self, what: &str) -> usize {
        self.reads.borrow().iter().filter(|r| *r == what).count()
    }
}

impl Port for Rc<FakePort> {
    fn load(&self) -> Answer<'_, Result<Stored, String>> {
        self.reads.borrow_mut().push("load".into());
        let next = self.loads.borrow_mut().pop_front().unwrap_or_else(|| {
            book::read_stored(&self.store.conn.lock().unwrap()).map_err(|e| e.to_string())
        });
        let gate = self.load_gate.borrow_mut().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            next
        })
    }

    fn context(&self) -> Context {
        Context {
            settings: self.settings.borrow().clone(),
            ..context()
        }
    }

    fn mail(&self, emails: Vec<String>) -> Answer<'_, MailWith> {
        self.reads.borrow_mut().push("mail".into());
        let found = self
            .mail
            .borrow()
            .get(&emails[0])
            .cloned()
            .unwrap_or_default();
        let gate = self.mail_gate.borrow_mut().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            found
        })
    }

    fn key(&self, _emails: Vec<String>) -> Answer<'_, bool> {
        self.reads.borrow_mut().push("key".into());
        let has = self.key;
        Box::pin(async move { has })
    }

    fn today(&self) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 19).unwrap()
    }

    fn api_off(&self) -> Option<ApiOff> {
        self.off.borrow().clone()
    }

    fn now(&self) -> mailrs_domain::EpochMillis {
        1_000
    }

    fn change(&self, change: Change) {
        self.changes.borrow_mut().push(change.clone());
        change.apply_to(&mut self.settings.borrow_mut());
    }
}

impl ops::Port for Rc<FakePort> {
    fn demo(&self) -> bool {
        self.store.demo()
    }

    fn photo_dir(&self) -> std::path::PathBuf {
        self.store.photo_dir()
    }

    fn new_key(&self) -> String {
        self.store.new_key()
    }

    async fn write<T, F>(&self, change: F) -> anyhow::Result<T>
    where
        F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.store.write(change).await
    }

    async fn put_photo(&self, path: std::path::PathBuf, bytes: Vec<u8>) -> anyhow::Result<()> {
        self.store.put_photo(path, bytes).await
    }

    async fn books(&self, account: AccountId) -> anyhow::Result<Vec<(String, String)>> {
        self.store.books(account).await
    }

    async fn create(
        &self,
        account: AccountId,
        fields: mailrs_gmail::ContactFields,
    ) -> anyhow::Result<mailrs_sync::Permitted<Contact>> {
        self.store.create(account, fields).await
    }

    async fn update(
        &self,
        account: AccountId,
        resource: String,
        fields: mailrs_gmail::ContactFields,
    ) -> anyhow::Result<mailrs_sync::Permitted<Contact>> {
        self.store.update(account, resource, fields).await
    }

    async fn remove(&self, contact: Contact) -> anyhow::Result<()> {
        self.store.remove(contact).await
    }
}

/// What the window was told to draw, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Drawn {
    Sidebar(Sidebar),
    List(ListData),
    Page(PageData),
    Banner(Option<ApiOff>),
    Lane(Option<Lane>),
    Birthdays,
    ContactsChanged,
    ImagesChanged,
}

#[derive(Default)]
pub struct FakeDesk {
    pub drawn: RefCell<Vec<Drawn>>,
}

impl FakeDesk {
    pub fn new() -> Rc<FakeDesk> {
        Rc::default()
    }

    pub fn lists(&self) -> Vec<ListData> {
        self.drawn
            .borrow()
            .iter()
            .filter_map(|d| match d {
                Drawn::List(l) => Some(l.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn pages(&self) -> Vec<PageData> {
        self.drawn
            .borrow()
            .iter()
            .filter_map(|d| match d {
                Drawn::Page(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn count(&self, what: fn(&Drawn) -> bool) -> usize {
        self.drawn.borrow().iter().filter(|d| what(d)).count()
    }

    /// The lane as it stands: the last thing said about it.
    pub fn lane_now(&self) -> Option<Lane> {
        self.drawn
            .borrow()
            .iter()
            .rev()
            .find_map(|d| match d {
                Drawn::Lane(l) => Some(l.clone()),
                _ => None,
            })
            .flatten()
    }

    pub fn last_list(&self) -> ListData {
        self.lists().pop().expect("a list was drawn")
    }

    pub fn last_page(&self) -> PageData {
        self.pages().pop().expect("a page was drawn")
    }
}

impl Desk for Rc<FakeDesk> {
    fn sidebar(&self, sidebar: Sidebar) {
        self.drawn.borrow_mut().push(Drawn::Sidebar(sidebar));
    }

    fn list(&self, list: ListData) {
        self.drawn.borrow_mut().push(Drawn::List(list));
    }

    fn page(&self, page: PageData) {
        self.drawn.borrow_mut().push(Drawn::Page(page));
    }

    fn banner(&self, off: Option<ApiOff>) {
        self.drawn.borrow_mut().push(Drawn::Banner(off));
    }

    fn lane(&self, lane: Option<Lane>) {
        self.drawn.borrow_mut().push(Drawn::Lane(lane));
    }

    fn birthdays_changed(&self) {
        self.drawn.borrow_mut().push(Drawn::Birthdays);
    }

    fn contacts_changed(&self) {
        self.drawn.borrow_mut().push(Drawn::ContactsChanged);
    }

    fn images_changed(&self) {
        self.drawn.borrow_mut().push(Drawn::ImagesChanged);
    }
}

/// A run over a fake port and desk.
pub type FakeRun = ContactsRun<Rc<FakePort>, Rc<FakeDesk>>;

/// A run over a fake port and desk, with the handles to both.
pub fn run_of(loads: Vec<Result<Stored, String>>) -> (FakeRun, Rc<FakePort>, Rc<FakeDesk>) {
    let port = FakePort::new(loads);
    let desk = FakeDesk::new();
    (ContactsRun::new(port.clone(), desk.clone()), port, desk)
}
