//! The Tasks page of the Mac app: reads the store, makes the changes, keeps
//! what Undo takes back, and hands the page to a desk that draws it. What
//! the page shows is [`Page`]'s, and each change is [`change`]'s, which the
//! GTK page calls as well.

use std::cell::{Cell, RefCell};
use std::future::Future;

use chrono::{NaiveDate, NaiveTime};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::tasks::{self as store, Repeat, Step, Task};
pub use rusqlite::Connection;

use super::Undo;
use super::change::{self, Said};
use super::page::{Filter, Page};

/// How long a done task is kept.
pub const KEEP_DONE_DAYS: i64 = 30;
/// How long the Undo lane stays.
const LANE_SECONDS: u64 = 10;

/// The store and the clock, as the run reaches them.
pub trait Port {
    fn read<T, F>(&self, query: F) -> impl Future<Output = anyhow::Result<T>>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static;
    fn write<T, F>(&self, change: F) -> impl Future<Output = anyhow::Result<T>>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static;
    fn now(&self) -> EpochMillis;
    fn today(&self) -> NaiveDate;
    /// The longest stretch still free today, in words.
    fn free_time(&self, today: NaiveDate) -> impl Future<Output = Option<String>>;
}

/// What just happened, with Undo while there is something to take back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    pub words: String,
    pub undo: bool,
    /// Names this lane, so the clock of an older one does not take it down.
    pub token: u64,
    pub seconds: u64,
}

/// Where the page is drawn.
pub trait Desk {
    fn page(&self, page: &Page);
    fn lane(&self, lane: Option<Lane>);
    /// A task or a list changed: the marks in the mail list, the strips over
    /// a conversation, the calendar and the badge read again.
    fn changed(&self);
}

/// One change the open task's menus, steps or switch make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// The name and the notes as typed. An empty name keeps the old one.
    Text { title: String, notes: String },
    Remind(Option<NaiveTime>),
    Repeat(Option<Repeat>),
    List(i64),
    DoneOnReply(bool),
    AddStep(String),
    /// Ticks the step at this place, or opens it again.
    TickStep(usize),
    RemoveStep(usize),
}

impl Edit {
    fn apply(self, task: &mut Task) {
        match self {
            Edit::Text { title, notes } => {
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                if !title.is_empty() {
                    task.title = title;
                }
                task.notes = notes;
            }
            Edit::Remind(at) => task.remind = at,
            Edit::Repeat(repeat) => task.repeat = repeat,
            Edit::List(id) => task.list_id = id,
            Edit::DoneOnReply(on) => task.done_on_reply = on,
            Edit::AddStep(title) => {
                let title = title.trim().to_string();
                if !title.is_empty() {
                    task.steps.push(Step {
                        id: 0,
                        title,
                        done: false,
                    });
                }
            }
            Edit::TickStep(at) => {
                if let Some(step) = task.steps.get_mut(at) {
                    step.done = !step.done;
                }
            }
            Edit::RemoveStep(at) => {
                if at < task.steps.len() {
                    task.steps.remove(at);
                }
            }
        }
    }
}

/// What a change that did not reach the store says.
pub fn not_saved(reason: &str) -> String {
    fill(
        &gettext("Could not save the task: {reason}"),
        &[("reason", reason)],
    )
}

pub struct TasksRun<P, D> {
    port: P,
    desk: D,
    page: RefCell<Page>,
    undo: RefCell<Vec<Undo>>,
    /// The lane on screen.
    lane: Cell<u64>,
    /// Counts the reads, so an older one never draws over a newer.
    reads: Cell<u64>,
    loaded: Cell<bool>,
    closed: Cell<bool>,
}

impl<P: Port, D: Desk> TasksRun<P, D> {
    pub fn new(port: P, desk: D) -> Self {
        let today = port.today();
        TasksRun {
            port,
            desk,
            page: RefCell::new(Page::new(today)),
            undo: RefCell::default(),
            lane: Cell::new(0),
            reads: Cell::new(0),
            loaded: Cell::new(false),
            closed: Cell::new(false),
        }
    }

    /// The page left the screen: answers still on their way draw nothing.
    pub fn close(&self) {
        self.closed.set(true);
    }

    fn draw(&self) {
        self.page.borrow_mut().let_hidden_go();
        if !self.closed.get() && self.loaded.get() {
            self.desk.page(&self.page.borrow());
        }
    }

    fn say(&self, said: Said) {
        self.lane.set(self.lane.get() + 1);
        let undo = !said.undo.is_empty();
        *self.undo.borrow_mut() = said.undo;
        if !self.closed.get() {
            self.desk.lane(Some(Lane {
                words: said.words,
                undo,
                token: self.lane.get(),
                seconds: LANE_SECONDS,
            }));
        }
    }

    fn say_words(&self, words: String) {
        self.say(Said {
            words,
            undo: Vec::new(),
        });
    }

    /// The lane `token` names has had its time.
    pub fn lane_done(&self, token: u64) {
        if self.lane.get() == token {
            self.undo.borrow_mut().clear();
            if !self.closed.get() {
                self.desk.lane(None);
            }
        }
    }

    // Reading

    /// Reads the store and draws the page. The first read clears the tasks
    /// done more than [`KEEP_DONE_DAYS`] ago.
    pub async fn reload(&self) {
        let read = self.reads.get() + 1;
        self.reads.set(read);
        if !self.loaded.get() {
            let before = self.port.now() - KEEP_DONE_DAYS * 24 * 60 * 60 * 1000;
            if let Err(err) = self.port.write(move |c| store::prune_done(c, before)).await {
                tracing::warn!(%err, "could not clear old done tasks");
            }
        }
        let found = self
            .port
            .read(|c| Ok((store::lists(c)?, store::tasks(c)?)))
            .await;
        if self.reads.get() != read || self.closed.get() {
            return;
        }
        match found {
            Ok((lists, tasks)) => {
                {
                    let mut page = self.page.borrow_mut();
                    page.lists = lists;
                    page.tasks = tasks;
                    page.today = self.port.today();
                    page.settle();
                }
                self.loaded.set(true);
                self.draw();
                self.read_free_time().await;
            }
            Err(err) => self.say_words(fill(
                &gettext("Could not load tasks: {reason}"),
                &[("reason", &err.to_string())],
            )),
        }
    }

    async fn read_free_time(&self) {
        let today = self.page.borrow().today;
        let free = self.port.free_time(today).await;
        let news = {
            let mut page = self.page.borrow_mut();
            let news = page.today == today && page.free != free;
            if news {
                page.free = free;
            }
            news
        };
        if news {
            self.draw();
        }
    }

    // Moving around

    pub fn show(&self, filter: Filter) {
        {
            let mut page = self.page.borrow_mut();
            page.filter = filter;
            page.query = None;
            page.open = None;
            page.settle();
        }
        self.draw();
    }

    /// Searches for `query`, or closes the search with `None`.
    pub fn search(&self, query: Option<String>) {
        self.page.borrow_mut().query = query;
        self.draw();
    }

    /// Opens the pane of a task, or closes it.
    pub fn open(&self, id: Option<i64>) {
        {
            let mut page = self.page.borrow_mut();
            page.open = id.filter(|id| page.task(*id).is_some());
        }
        self.draw();
    }

    /// Shows one task with its pane, whatever the page showed: from a
    /// reminder, the calendar or the strip over a conversation.
    pub async fn show_task(&self, id: i64) {
        self.show(Filter::All);
        self.page.borrow_mut().open = Some(id);
        self.reload().await;
    }

    /// The page as it stands, for what the entry and the menus ask.
    pub fn with<T>(&self, read: impl FnOnce(&Page) -> T) -> T {
        read(&self.page.borrow())
    }

    // Changing

    /// Writes one change, says it and reads the page again. A failure goes
    /// to the lane, and the page goes back to what the store holds.
    async fn write<T: Send + 'static>(
        &self,
        change: impl FnOnce(&Connection) -> mailrs_store::Result<(T, Option<Said>)> + Send + 'static,
    ) -> Option<T> {
        let done = self.port.write(change).await;
        let value = match done {
            Ok((value, said)) => {
                if let Some(said) = said {
                    self.say(said);
                }
                self.desk.changed();
                Some(value)
            }
            Err(err) => {
                self.say_words(not_saved(&err.to_string()));
                None
            }
        };
        self.reload().await;
        value
    }

    /// Makes the task `text` in the entry describes. False while it has no
    /// name.
    pub async fn add(&self, text: &str) -> bool {
        let task = self.page.borrow().draft(text).task(self.port.now());
        let Some(task) = task else { return false };
        self.make(task).await
    }

    pub async fn make(&self, task: Task) -> bool {
        self.write(move |c| Ok(((), Some(change::make(c, task)?))))
            .await
            .is_some()
    }

    /// Ticks a task, whose row stays until [`TasksRun::gone`], or opens a
    /// done one again.
    pub async fn tick(&self, id: i64) {
        let (today, now) = (self.port.today(), self.port.now());
        let was_done = {
            let mut page = self.page.borrow_mut();
            // A tick already on its way is not sent twice.
            if page.leaving.contains(&id) {
                return;
            }
            let Some(task) = page.tasks.iter_mut().find(|t| t.id == id) else {
                return;
            };
            let was_done = task.is_done();
            if !was_done {
                task.done_at = Some(now);
                page.leaving.insert(id);
            }
            was_done
        };
        if was_done {
            self.write(move |c| Ok((store::untick(c, id, None)?, None)))
                .await;
            return;
        }
        self.draw();
        self.write(move |c| Ok(((), change::tick(c, id, today, now)?.map(|(_, said)| said))))
            .await;
    }

    /// The row of a ticked task has faded: it leaves the page.
    pub fn gone(&self, id: i64) {
        if self.page.borrow_mut().leaving.remove(&id) {
            self.draw();
        }
    }

    fn task(&self, id: i64) -> Option<Task> {
        self.page.borrow().task(id).cloned()
    }

    pub async fn move_to(&self, id: i64, due: Option<NaiveDate>) {
        let Some(task) = self.task(id) else { return };
        let today = self.port.today();
        self.write(move |c| Ok(((), Some(change::move_to(c, &task, due, today)?))))
            .await;
    }

    pub async fn overdue_to_today(&self) {
        let (late, today) = (self.page.borrow().overdue(), self.port.today());
        if late.is_empty() {
            return;
        }
        self.write(move |c| Ok(((), Some(change::all_to_today(c, &late, today)?))))
            .await;
    }

    pub async fn edit(&self, id: i64, edit: Edit) {
        let Some(before) = self.task(id) else { return };
        let mut after = before.clone();
        let moved = match &edit {
            Edit::List(list) => self.page.borrow().list(*list).map(|l| l.name.clone()),
            _ => None,
        };
        edit.apply(&mut after);
        if after == before {
            return;
        }
        // The page holds the change at once, so a second edit made before
        // the store answers starts from it.
        if let Some(slot) = self.page.borrow_mut().tasks.iter_mut().find(|t| t.id == id) {
            *slot = after.clone();
        }
        self.write(move |c| {
            let undo = change::edit(c, &before, &after)?;
            let said = moved.map(|name| Said {
                words: fill(&gettext("Moved to the list “{name}”"), &[("name", &name)]),
                undo: vec![undo],
            });
            Ok(((), said))
        })
        .await;
    }

    pub async fn delete(&self, id: i64) {
        let Some(task) = self.task(id) else { return };
        self.write(move |c| Ok(((), Some(change::delete(c, &task)?))))
            .await;
    }

    pub async fn new_list(&self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let made = self
            .write(move |c| Ok((change::new_list(c, &name)?, None)))
            .await;
        if let Some(id) = made {
            self.show(Filter::List(id));
        }
    }

    pub async fn rename_list(&self, id: i64, name: &str) {
        let (list, name) = (self.page.borrow().list(id).cloned(), name.trim().to_string());
        let Some(list) = list.filter(|l| !name.is_empty() && l.name != name) else {
            return;
        };
        self.write(move |c| Ok(((), Some(change::rename_list(c, &list, &name)?))))
            .await;
    }

    pub async fn color_list(&self, id: i64, hue: usize) {
        let Some(list) = self.page.borrow().list(id).cloned() else {
            return;
        };
        self.write(move |c| Ok((change::color_list(c, &list, hue)?, None)))
            .await;
    }

    pub async fn delete_list(&self, id: i64) {
        let Some(list) = self.page.borrow().list(id).cloned() else {
            return;
        };
        self.write(move |c| Ok(((), Some(change::delete_list(c, &list)?))))
            .await;
    }

    /// Takes back what the lane `token` names, while it is the one up. A
    /// press that waited behind a slow change must not take that back.
    pub async fn undo_lane(&self, token: u64) {
        if self.lane.get() == token {
            self.undo().await;
        }
    }

    /// Takes back what the lane says.
    pub async fn undo(&self) {
        let undo = std::mem::take(&mut *self.undo.borrow_mut());
        if undo.is_empty() {
            return;
        }
        self.desk.lane(None);
        {
            // A row still fading comes back whole.
            let mut page = self.page.borrow_mut();
            for step in &undo {
                if let Undo::Untick(id, _) = step {
                    page.leaving.remove(id);
                }
            }
        }
        self.write(move |c| Ok((change::take_back(c, undo)?, None)))
            .await;
    }

    /// The conversation a task came from, while it is still there. Says so
    /// in the lane when it is gone.
    pub async fn message_of(&self, id: i64) -> Option<(AccountId, String)> {
        let link = self.task(id)?.link?;
        if let Some(account) = link.account_id {
            let thread = link.thread_id.clone();
            let there = self
                .port
                .read(move |c| store::thread_exists(c, account, &thread))
                .await;
            if matches!(there, Ok(true)) {
                return Some((account, link.thread_id));
            }
        }
        self.say_words(gettext(
            "This message is gone. The task keeps the sender and the subject.",
        ));
        None
    }
}

#[cfg(test)]
mod tests;
