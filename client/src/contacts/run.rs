//! The Contacts run: what the Contacts space reads and what it has on
//! screen, through two ports. [`Port`] is the copy on this computer, the
//! mailbox and the key ring; [`Desk`] is what the window draws.
//!
//! Every read can answer after the person moved on: a second load, a
//! click on another row, another list. A read starts with a [`Ticket`]
//! naming the load generation, the list and the row it was asked for, and
//! reaches its answer only through a [`Wanted`] for it, so a late answer
//! is dropped rather than drawn over the screen that replaced it.
//!
//! The run owns the state the window used to keep: the book, the list, the
//! search, the selection, the rows picked, the open pane, the mail and key
//! lines read for each person, and whether a form holds typing that a move
//! would lose. Nothing here touches a widget.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_store::address_book::{Contact, MailWith};

use super::book::{self, Data, Stored, Switches};
use super::form::{self, Open};
use super::lists::{self, Heading, List, Row, RowKind, Sidebar, Status};
use super::ops;
use super::page::{self, ContactKey, PersonPage};
use super::pairs::{self, FromPage, LinkPage, MergePage};
use super::people::Person;
use crate::settings::{Change, Settings};
pub use crate::wanted::Answer;
use crate::wanted::{Screen, Wanted};
pub use writes::{Saved, Undo};

mod writes;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;

/// What the run reads from outside, apart from the book.
#[derive(Debug, Clone)]
pub struct Context {
    pub accounts: Vec<Account>,
    pub demo: bool,
    pub settings: Settings,
    /// The accounts whose book is kept on this computer alone.
    pub local: HashSet<AccountId>,
}

/// The service that is off in the person's project, and the page that
/// turns it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOff {
    pub service: String,
    pub enable_url: String,
}

/// What the People API banner says and its two buttons: the first opens the
/// page that turns the API on, the second, once it was pressed, asks again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerWords {
    pub title: String,
    pub open: String,
    pub again: String,
}

pub fn banner_words() -> BannerWords {
    BannerWords {
        title: gettext("Turn on Contacts for your Google project"),
        open: gettext("Open Google Cloud"),
        again: gettext("Try Again"),
    }
}

/// The copy on this computer, the mailbox and the key ring, and the
/// writes of [`ops::Port`].
pub trait Port: ops::Port {
    /// Reads every table Contacts draws from.
    fn load(&self) -> Answer<'_, Result<Stored, String>>;
    /// The accounts, the settings and where each book lives, as of now.
    fn context(&self) -> Context;
    /// What the mailbox holds about `emails`.
    fn mail(&self, emails: Vec<String>) -> Answer<'_, MailWith>;
    /// Whether a key is held for every one of `emails`.
    fn key(&self, emails: Vec<String>) -> Answer<'_, bool>;
    /// Today, for the dates a page words.
    fn today(&self) -> NaiveDate;
    /// The service the contacts read found off, while it is.
    fn api_off(&self) -> Option<ApiOff>;
    /// Now, in milliseconds.
    fn now(&self) -> mailrs_domain::EpochMillis;
    /// Makes a change to the preferences: contacts on or off for an
    /// account, a VIP.
    fn change(&self, change: Change);
    /// Taken while a delete is on its way to an account, so a quit waits
    /// for it to land. `None` where nothing quits.
    fn storing(&self) -> Option<crate::sending::Busy> {
        None
    }
}

/// The lane under the window: words, and whether Undo is offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub words: String,
    pub undo: bool,
    /// Which lane this is. The window calls [`ContactsRun::lane_ended`]
    /// with it after `seconds`, and a newer lane outlives that call.
    pub token: u64,
    pub seconds: u64,
}

/// What the list column shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ListData {
    /// The list on screen, as `List::id` says it.
    pub list_id: String,
    pub heading: Heading,
    /// Words in place of rows, when the list has none or its account is
    /// off.
    pub status: Option<Status>,
    pub rows: Vec<Row>,
    pub selected: Option<String>,
    /// How many rows are picked, while Select is on.
    pub picked: Option<usize>,
    pub placeholder: String,
    pub search_visible: bool,
    /// The account whose list this is, when it is on and rows are not
    /// being picked: the list offers to turn it off.
    pub turn_off: Option<AccountId>,
    pub query: String,
}

/// What the page column shows.
#[derive(Debug, Clone, PartialEq)]
pub enum PageData {
    View(Box<PersonPage>),
    Merge(Box<MergePage>),
    Link(Box<LinkPage>),
    From(Box<FromPage>),
    Form(Box<Open>),
    /// Nothing is selected. With `list_only` the page column goes and
    /// the list takes the width, as a search that matches nobody does.
    Empty {
        list_only: bool,
    },
}

/// What the window draws.
pub trait Desk {
    fn sidebar(&self, sidebar: Sidebar);
    fn list(&self, list: ListData);
    fn page(&self, page: PageData);
    /// The People API banner, or none to hide it.
    fn banner(&self, off: Option<ApiOff>);
    /// The Undo lane, or none to hide it.
    fn lane(&self, lane: Option<Lane>);
    /// A birthday changed since the last load: the calendar redraws.
    fn birthdays_changed(&self);
    /// Contacts were added, changed or deleted: the composers refresh
    /// their suggestions.
    fn contacts_changed(&self);
    /// Remote images were allowed or blocked for some senders.
    fn images_changed(&self);
}

/// What is open in the page column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pane {
    View,
    Edit(ContactKey),
    New,
}

/// Where a move that waits for the form goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Then {
    List(List),
    Select(Option<String>),
    New,
    Edit(ContactKey),
    /// Back to the person, as Cancel does.
    View,
}

/// What a move that leaves the form asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub heading: String,
    pub body: String,
    pub keep: String,
    pub discard: String,
}

/// Whether a move went ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// It went ahead.
    Now,
    /// The form holds typing. The window asks, then calls
    /// [`ContactsRun::left`].
    Ask(Question),
}

/// A part of the screen a read fills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Load,
    Mail(String),
    Key(String),
}

/// One read: what it fills, and what was on screen when it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    place: Place,
    generation: u64,
    list: List,
    selected: Option<String>,
}

/// Both ports, which a [`Wanted`] reaches through.
pub struct Env<P, D> {
    pub port: P,
    pub desk: D,
}

/// What the run keeps.
pub struct State {
    pub data: Data,
    pub context: Context,
    pub switches: Switches,
    pub list: List,
    pub query: String,
    pub rows: Vec<Row>,
    pub people: Vec<Person>,
    pub selected: Option<String>,
    pub picked: Option<HashSet<String>>,
    pub pane: Pane,
    pub mail: HashMap<String, MailWith>,
    pub keys: HashMap<String, bool>,
    /// The contact a merge keeps, by the row's id.
    pub keep: HashMap<String, usize>,
    /// Whether a link shows the first contact's name, by the row's id.
    pub shown_a: HashMap<String, bool>,
    pub form_dirty: bool,
    /// The contact an edit form was opened on, as it stood then. A save
    /// compares the form against this, not against what a read brought
    /// in since: another device's change is not undone by an unrelated
    /// edit.
    pub form_original: Option<Contact>,
    /// What the lane on screen takes back, and which lane it is.
    pub undo: Option<writes::Undo>,
    pub lane_token: u64,
    /// Contacts deleted from the screen whose delete waits for the lane to
    /// close.
    pub deleting: Vec<Contact>,
    /// Contacts whose delete is on its way to their account.
    pub going: Vec<Contact>,
    /// Made when the form opens and sent at every Save, so a Save pressed
    /// again after a failure finishes the contact the first one made.
    pub form_key: String,
    /// Raised each time a form is drawn, so a save that ends after the form
    /// has gone knows it.
    pub form_id: u64,
    /// Bumped by each load; an answer for an older one is dropped.
    pub generation: u64,
    pub birthdays: Option<u64>,
}

/// The reads a page still owes after it was drawn.
struct Pending {
    mail: Option<(String, Vec<String>)>,
    key: Option<(String, Vec<String>)>,
}

/// The Contacts run.
pub struct ContactsRun<P: Port, D: Desk> {
    env: Env<P, D>,
    state: RefCell<State>,
    waiting: RefCell<Option<Then>>,
    closed: Cell<bool>,
}

impl<P: Port, D: Desk> Screen<Ticket> for ContactsRun<P, D> {
    fn is_showing(&self, t: &Ticket) -> bool {
        if self.closed.get() {
            return false;
        }
        let state = self.state.borrow();
        if state.generation != t.generation {
            return false;
        }
        match &t.place {
            Place::Load => true,
            Place::Mail(id) | Place::Key(id) => {
                state.list == t.list
                    && state.selected == t.selected
                    && state.selected.as_deref() == Some(id.as_str())
                    && state.pane == Pane::View
            }
        }
    }
}

impl<P: Port, D: Desk> ContactsRun<P, D> {
    pub fn new(port: P, desk: D) -> ContactsRun<P, D> {
        let context = port.context();
        ContactsRun {
            env: Env { port, desk },
            state: RefCell::new(State {
                data: empty_data(&context),
                context,
                switches: Switches::default(),
                list: List::All,
                query: String::new(),
                rows: Vec::new(),
                people: Vec::new(),
                selected: None,
                picked: None,
                pane: Pane::View,
                mail: HashMap::new(),
                keys: HashMap::new(),
                keep: HashMap::new(),
                shown_a: HashMap::new(),
                form_dirty: false,
                form_original: None,
                undo: None,
                lane_token: 0,
                deleting: Vec::new(),
                going: Vec::new(),
                form_key: String::new(),
                form_id: 0,
                generation: 0,
                birthdays: None,
            }),
            waiting: RefCell::new(None),
            closed: Cell::new(false),
        }
    }

    /// Reads what the run holds, for the window's own questions.
    pub fn with<R>(&self, read: impl FnOnce(&State) -> R) -> R {
        read(&self.state.borrow())
    }

    /// The window is gone: nothing more is drawn, and answers still on
    /// their way are dropped.
    pub fn close(&self) {
        self.closed.set(true);
    }

    fn wanted(&self, place: Place) -> Wanted<'_, Env<P, D>, Ticket> {
        let ticket = {
            let state = self.state.borrow();
            Ticket {
                place,
                generation: state.generation,
                list: state.list.clone(),
                selected: state.selected.clone(),
            }
        };
        Wanted::new(self, &self.env, ticket)
    }

    fn desk(&self) -> Option<&D> {
        (!self.closed.get()).then_some(&self.env.desk)
    }

    async fn say(&self, words: String) {
        self.tell(words, None).await;
    }

    /// Reads the book again and draws everything again.
    pub async fn reload(&self) {
        if self.closed.get() {
            return;
        }
        self.state.borrow_mut().generation += 1;
        let wanted = self.wanted(Place::Load);
        let Some(loaded) = wanted.wait(|e| e.port.load()).await else {
            return;
        };
        match loaded {
            Ok(mut stored) => {
                let context = self.env.port.context();
                let birthdays = {
                    let mut state = self.state.borrow_mut();
                    // What waits for the lane to close is already gone from
                    // the screen.
                    stored.contacts.retain(|c| {
                        !state
                            .deleting
                            .iter()
                            .chain(&state.going)
                            .any(|d| (d.account_id, &d.resource) == (c.account_id, &c.resource))
                    });
                    let built = book::build(
                        stored,
                        &context.accounts,
                        context.demo,
                        &context.settings,
                        &state.switches,
                        |id| context.local.contains(&id),
                    );
                    state.data = built.data;
                    state.context = context;
                    state.mail.clear();
                    state.keys.clear();
                    // The calendar redraws only when a birthday changed.
                    let told = state.birthdays.replace(built.birthdays);
                    told.is_some_and(|t| t != built.birthdays)
                };
                if birthdays && let Some(desk) = self.desk() {
                    desk.birthdays_changed();
                }
            }
            Err(reason) => {
                // Boxed, since the lane may let a held delete go, and that
                // reads the book again.
                let words = fill(
                    &gettext("Could not load contacts: {reason}"),
                    &[("reason", &reason)],
                );
                Box::pin(self.say(words)).await;
                return;
            }
        }
        self.rebuild().await;
    }

    /// Works the rows of the list out and draws the sidebar, the list and
    /// the page again.
    async fn rebuild(&self) {
        let pending = self.redraw();
        self.fill(pending).await;
    }

    /// The accounts Contacts shows.
    fn reads(state: &State, account: &Account) -> bool {
        book::reads(
            state.context.demo,
            &state.context.settings,
            &state.data.held,
            &state.switches,
            account,
        )
    }

    /// The accounts that keep contacts: where a new one can be saved.
    pub fn targets(&self) -> Vec<AccountId> {
        let state = self.state.borrow();
        state
            .data
            .accounts
            .iter()
            .filter(|a| Self::reads(&state, a))
            .map(|a| a.id)
            .collect()
    }

    fn redraw(&self) -> Option<Pending> {
        {
            let mut state = self.state.borrow_mut();
            state.context = self.env.port.context();
            let settings = state.context.settings.clone();
            let built = lists::rows(&state.data, &state.list, &state.query, &|e| {
                settings.is_vip(e)
            });
            state.people = built.people;
            state.rows = built.rows;
            // A selection that vanished falls to the first row, as the
            // mockup opens each list on its first row.
            state.selected = lists::keep_selection(&state.rows, state.selected.as_deref());
            if let Some(pick) = state.picked.take() {
                state.picked = Some(lists::still_rows(&state.rows, &pick));
            }
        }
        if let Some(desk) = self.desk() {
            desk.banner(self.env.port.api_off());
            desk.sidebar(self.sidebar());
        }
        self.draw_list();
        // A reload under an open form keeps what the person typed.
        (self.state.borrow().pane == Pane::View).then(|| self.draw_page())?
    }

    pub fn sidebar(&self) -> Sidebar {
        let state = self.state.borrow();
        let settings = state.context.settings.clone();
        lists::sidebar(&state.data, &|e| settings.is_vip(e), &|a| {
            Self::reads(&state, a)
        })
    }

    fn draw_list(&self) {
        let data = {
            let state = self.state.borrow();
            let picked = state.picked.as_ref();
            let rows: Vec<Row> = state
                .rows
                .iter()
                .map(|r| Row {
                    checked: picked.is_some_and(|p| p.contains(&r.id)),
                    ..r.clone()
                })
                .collect();
            let none_on = !state.data.accounts.iter().any(|a| Self::reads(&state, a));
            let reads = |a: &Account| Self::reads(&state, a);
            let shown = lists::shown(
                &state.data,
                &state.list,
                rows.is_empty(),
                &state.query,
                &reads,
                none_on,
            );
            let turn_off = match &state.list {
                List::Account(id) if picked.is_none() => state
                    .data
                    .accounts
                    .iter()
                    .find(|a| a.id == *id)
                    .filter(|a| reads(a))
                    .map(|a| a.id),
                _ => None,
            };
            ListData {
                list_id: state.list.id(),
                heading: lists::heading(&state.data, &state.list, rows.len(), &state.query, &reads),
                status: shown.status,
                selected: state.selected.clone(),
                picked: picked.map(HashSet::len),
                placeholder: lists::placeholder(&state.list),
                search_visible: shown.search_visible,
                turn_off,
                query: state.query.clone(),
                rows,
            }
        };
        if let Some(desk) = self.desk() {
            desk.list(data);
        }
    }

    /// Draws the page of the selected row, and says which reads it owes.
    fn draw_page(&self) -> Option<Pending> {
        let (page, pending) = {
            let state = self.state.borrow();
            let row = state
                .selected
                .as_ref()
                .and_then(|id| state.rows.iter().find(|r| &r.id == id));
            let Some(row) = row else {
                let list_only = state.query.is_empty();
                drop(state);
                if let Some(desk) = self.desk() {
                    desk.page(PageData::Empty { list_only });
                }
                return None;
            };
            let data = &state.data;
            let id = row.id.clone();
            let mut pending = Pending {
                mail: None,
                key: None,
            };
            let page = match row.kind {
                RowKind::Person(i) => {
                    let person = &state.people[i];
                    let settings = &state.context.settings;
                    let vip = book::is_vip(settings, person, &data.contacts);
                    let page = page::person_page(
                        data,
                        person,
                        &state.list,
                        vip,
                        self.env.port.today(),
                        state.mail.get(&id),
                        state.keys.get(&id).copied(),
                    );
                    if page.mail_pending {
                        pending.mail = Some((id.clone(), page.actions.all_mail.clone()));
                    }
                    if page.key_pending {
                        pending.key = Some((id.clone(), page.actions.all_mail.clone()));
                    }
                    PageData::View(Box::new(page))
                }
                RowKind::Merge(i) => PageData::Merge(Box::new(pairs::merge_page(
                    data,
                    &data.merges[i],
                    state.keep.get(&id).copied(),
                ))),
                RowKind::Pair(i) => PageData::Link(Box::new(pairs::link_page(
                    data,
                    &data.pairs[i],
                    state.shown_a.get(&id).copied().unwrap_or(true),
                ))),
                RowKind::Mail(i) => {
                    let c = &data.correspondents[i];
                    let seen = data.seen.get(&c.email.to_lowercase()).copied().unwrap_or(1);
                    let targets: Vec<AccountId> = data
                        .accounts
                        .iter()
                        .filter(|a| Self::reads(&state, a))
                        .map(|a| a.id)
                        .collect();
                    let mail_id = format!("c:{}", c.email.to_lowercase());
                    let page = pairs::from_page(
                        c,
                        seen,
                        &targets,
                        state.mail.get(&mail_id),
                        self.env.port.today(),
                    );
                    if page.mail_pending {
                        pending.mail = Some((mail_id, vec![c.email.clone()]));
                    }
                    PageData::From(Box::new(page))
                }
            };
            (page, pending)
        };
        if let Some(desk) = self.desk() {
            desk.page(page);
        }
        Some(pending)
    }

    /// Reads the mail and key lines a page was drawn without, and draws
    /// the page again as each arrives.
    async fn fill(&self, pending: Option<Pending>) {
        let Some(pending) = pending else { return };
        if let Some((id, emails)) = pending.mail {
            let wanted = self.wanted(Place::Mail(id.clone()));
            if let Some(found) = wanted.wait(|e| e.port.mail(emails)).await {
                self.state.borrow_mut().mail.insert(id, found);
                self.draw_page();
            }
        }
        if let Some((id, emails)) = pending.key {
            let wanted = self.wanted(Place::Key(id.clone()));
            if let Some(has) = wanted.wait(|e| e.port.key(emails)).await {
                self.state.borrow_mut().keys.insert(id, has);
                self.draw_page();
            }
        }
    }

    /// Draws the page again, as after a change to it.
    pub async fn page_changed(&self) {
        if self.state.borrow().pane != Pane::View {
            return;
        }
        let pending = self.draw_page();
        self.fill(pending).await;
    }

    /// The search field changed.
    pub async fn search(&self, text: &str) {
        self.state.borrow_mut().query = text.to_string();
        self.rebuild().await;
    }

    /// Sets the rows picked, or ends Select with none.
    pub fn pick(&self, ids: Option<Vec<String>>) {
        self.set_picked(ids);
        self.draw_list();
    }

    fn set_picked(&self, ids: Option<Vec<String>>) {
        let mut state = self.state.borrow_mut();
        state.picked = ids.map(|ids| {
            let all: HashSet<String> = ids.into_iter().collect();
            lists::still_rows(&state.rows, &all)
        });
    }

    /// Deletes the contact each of the rows `ids` shows, without turning
    /// Select on: a window that holds its own selection asks this way.
    pub async fn delete_rows(&self, ids: Vec<String>) {
        self.set_picked(Some(ids));
        self.delete_picked().await;
    }

    /// Records whether the form holds typing a move would lose.
    pub fn form_changed(&self, dirty: bool) {
        self.state.borrow_mut().form_dirty = dirty;
    }

    /// The contact a merge keeps, from the two the row names.
    pub async fn keep_contact(&self, id: &str, index: usize) {
        self.state.borrow_mut().keep.insert(id.to_string(), index);
        self.page_changed().await;
    }

    /// Whose name a link shows: the first contact's, or the second's.
    pub async fn show_name_of(&self, id: &str, first: bool) {
        self.state
            .borrow_mut()
            .shown_a
            .insert(id.to_string(), first);
        self.page_changed().await;
    }

    fn editing_dirty(&self) -> bool {
        let state = self.state.borrow();
        state.pane != Pane::View && state.form_dirty
    }

    /// Goes to `then`, unless a form holds typing: then it asks first.
    pub async fn leave(&self, then: Then) -> Leave {
        if self.editing_dirty() {
            *self.waiting.borrow_mut() = Some(then);
            return Leave::Ask(Question {
                heading: gettext("Discard Contact Changes?"),
                body: gettext("Your changes have not been saved to the account."),
                keep: gettext("Keep Editing"),
                discard: gettext("Discard"),
            });
        }
        self.proceed(then).await;
        Leave::Now
    }

    /// The answer to a [`Leave::Ask`]. Keeping puts the list back as it
    /// was, selection and all.
    pub async fn left(&self, discard: bool) {
        let then = self.waiting.borrow_mut().take();
        if discard {
            self.state.borrow_mut().form_dirty = false;
            if let Some(then) = then {
                self.proceed(then).await;
            }
        } else {
            self.draw_list();
        }
    }

    async fn proceed(&self, then: Then) {
        match then {
            Then::List(list) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.list = list;
                    state.selected = None;
                    state.pane = Pane::View;
                    state.picked = None;
                    state.query.clear();
                    state.form_dirty = false;
                }
                self.rebuild().await;
            }
            Then::Select(id) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.selected = id.filter(|id| state.rows.iter().any(|r| &r.id == id));
                    state.pane = Pane::View;
                    state.form_dirty = false;
                }
                self.draw_list();
                let pending = self.draw_page();
                self.fill(pending).await;
            }
            Then::View => {
                {
                    let mut state = self.state.borrow_mut();
                    state.pane = Pane::View;
                    state.form_dirty = false;
                }
                let pending = self.draw_page();
                self.fill(pending).await;
            }
            Then::New => {
                {
                    let mut state = self.state.borrow_mut();
                    state.pane = Pane::New;
                    state.form_dirty = false;
                }
                self.draw_form();
            }
            Then::Edit(key) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.pane = Pane::Edit(key);
                    state.form_dirty = false;
                }
                self.draw_form();
            }
        }
    }

    fn draw_form(&self) {
        let opened = {
            let state = self.state.borrow();
            let contact = match &state.pane {
                Pane::Edit((account, resource)) => state
                    .data
                    .contacts
                    .iter()
                    .find(|c| c.account_id == *account && &c.resource == resource)
                    .cloned(),
                _ => None,
            };
            if matches!(state.pane, Pane::Edit(_)) && contact.is_none() {
                None
            } else {
                let targets: Vec<AccountId> = state
                    .data
                    .accounts
                    .iter()
                    .filter(|a| Self::reads(&state, a))
                    .map(|a| a.id)
                    .collect();
                Some(form::open(&state.data, contact.as_ref(), &state.list, &targets))
            }
        };
        match opened {
            Some(opened) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.form_original = opened.original.clone();
                    state.form_key = ops::Port::new_key(&self.env.port);
                    state.form_id += 1;
                }
                if let Some(desk) = self.desk() {
                    desk.page(PageData::Form(Box::new(opened)));
                }
            }
            // The contact went while its form was opening: show the person.
            None => {
                self.state.borrow_mut().pane = Pane::View;
                self.draw_page();
            }
        }
    }

    pub async fn show_list(&self, list: List) -> Leave {
        self.leave(Then::List(list)).await
    }

    pub async fn select(&self, id: Option<String>) -> Leave {
        self.leave(Then::Select(id)).await
    }

    /// Opens the person who holds `email` in the whole list: the card on a
    /// sender's name says "Show in Contacts". A stranger moves nothing.
    pub async fn show_contact(&self, email: &str) -> Shown {
        // The space may have opened a moment ago, with its first read still
        // on the way: nobody can be found in a book that is not here yet.
        // A read that a newer one overtakes is dropped and leaves the book
        // empty, so ask again, a few times at most.
        for _ in 0..3 {
            if self.closed.get() || !self.state.borrow().data.contacts.is_empty() {
                break;
            }
            self.reload().await;
        }
        let id = {
            let state = self.state.borrow();
            let settings = state.context.settings.clone();
            let built = lists::rows(&state.data, &List::All, "", &|e| settings.is_vip(e));
            built.rows.iter().find_map(|row| match row.kind {
                RowKind::Person(i) => built.people[i]
                    .emails(&state.data.contacts)
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(email))
                    .then(|| row.id.clone()),
                _ => None,
            })
        };
        let Some(id) = id else {
            return Shown {
                found: false,
                leave: Leave::Now,
            };
        };
        // A form that holds typing asks before the list moves.
        let leave = self.show_list(List::All).await;
        if matches!(leave, Leave::Ask(_)) {
            return Shown { found: true, leave };
        }
        let leave = self.select(Some(id)).await;
        Shown { found: true, leave }
    }

    pub async fn begin_new(&self) -> Leave {
        self.leave(Then::New).await
    }

    /// Opens the form for `key`, or for the selected person's own contact.
    pub async fn begin_edit(&self, key: Option<ContactKey>) -> Leave {
        let key = key.or_else(|| {
            let state = self.state.borrow();
            let id = state.selected.as_ref()?;
            let row = state.rows.iter().find(|r| &r.id == id)?;
            let RowKind::Person(i) = row.kind else {
                return None;
            };
            let person = &state.people[i];
            let members =
                super::people::editable_members(person, &state.data.contacts, &state.data.links);
            let c = &state.data.contacts[*members.first()?];
            Some((c.account_id, c.resource.clone()))
        });
        match key {
            Some(key) => self.leave(Then::Edit(key)).await,
            None => Leave::Now,
        }
    }

    /// Cancel on a form: back to the person.
    pub async fn cancel_form(&self) -> Leave {
        self.leave(Then::View).await
    }
}

/// What [`ContactsRun::show_contact`] came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// Someone holds the address.
    pub found: bool,
    /// Whether a form holding typing asks before the move.
    pub leave: Leave,
}

/// A book with nothing in it, for before the first load.
fn empty_data(context: &Context) -> Data {
    book::build(
        Stored {
            contacts: Vec::new(),
            links: Vec::new(),
            correspondents: Vec::new(),
            images: Vec::new(),
            seen: HashMap::new(),
        },
        &context.accounts,
        context.demo,
        &context.settings,
        &Switches::default(),
        |id| context.local.contains(&id),
    )
    .data
}
