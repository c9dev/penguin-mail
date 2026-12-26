//! The Tasks page the main window shows, drawn from the run in
//! `mailrs_client::tasks::run`. One handle is one page on screen; closing it
//! drops every answer still on its way.

use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use chrono::NaiveDate;
use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::settings::Space;
use mailrs_client::tasks::change::{self, Said};
use mailrs_client::tasks::keys;
use mailrs_client::tasks::page::{self, Page};
use mailrs_client::tasks::run::{Connection, Desk, Lane, Port, TasksRun};
use mailrs_domain::EpochMillis;

use super::records::{
    TaskColorData, TaskEditData, TaskFilterKind, TaskListQuestionData, TaskMarkData,
    TaskThreadData, TasksLaneData, TasksPageData, chips, day_of,
};
use crate::events::EngineEvent;
use crate::owner::Owned;
use crate::settings::KeyPressData;
use crate::{FfiError, PenguinMail};

/// Where the page goes. Swift implements it; every call comes on the
/// owner's thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait TasksSink: Send + Sync {
    /// The whole page, in place of what was drawn.
    fn page(&self, page: TasksPageData);
    /// The Undo lane, or none to take it down.
    fn lane(&self, lane: Option<TasksLaneData>);
}

/// What a key press on the Tasks page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TasksKeyKind {
    Search,
    Entry,
}

static NEXT_TASKS: AtomicU64 = AtomicU64::new(0);

pub(crate) type Run = TasksRun<OwnerPort, SinkDesk>;

/// The store, the clock and the calendar, as the run reaches them.
pub(crate) struct OwnerPort {
    owned: RcWeak<Owned>,
    core: Rc<Core>,
}

impl Port for OwnerPort {
    async fn read<T, F>(&self, query: F) -> anyhow::Result<T>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.core.read(query).await
    }

    async fn write<T, F>(&self, change: F) -> anyhow::Result<T>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.core.write(change).await
    }

    fn now(&self) -> EpochMillis {
        mailrs_sync::now_millis()
    }

    fn today(&self) -> NaiveDate {
        chrono::Local::now().date_naive()
    }

    async fn free_time(&self, today: NaiveDate) -> Option<String> {
        let hours = self.owned.upgrade()?.settings.settings().working_hours;
        let accounts = self
            .core
            .read(mailrs_store::accounts::list_accounts)
            .await
            .ok()?;
        let ids = accounts.iter().map(|a| a.id).collect();
        page::free_time(&self.core, ids, hours, today).await
    }
}

/// What the run draws, sent to Swift's sink.
pub(crate) struct SinkDesk {
    sink: Arc<dyn TasksSink>,
    owned: RcWeak<Owned>,
}

impl Desk for SinkDesk {
    fn page(&self, page: &Page) {
        self.sink.page(page.into());
    }

    fn lane(&self, lane: Option<Lane>) {
        self.sink.lane(lane.map(|l| TasksLaneData {
            words: l.words,
            undo: l.undo,
            token: l.token,
            seconds: l.seconds as u32,
        }));
    }

    fn changed(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.tasks_moved();
        }
    }
}

impl Owned {
    /// A task changed on the page itself, which reads again on its own: the
    /// switch's badge, the marks, the strips, the calendar and the next
    /// reminder follow.
    pub(crate) fn tasks_moved(&self) {
        self.listener.changed(EngineEvent::TasksChanged);
        self.wake_reminders();
        self.reload_calendars();
        self.spaces_changed();
    }

    /// A task changed somewhere else: every open page reads again too.
    pub(crate) fn tasks_changed(&self) {
        let open: Vec<_> = self.tasks_open.borrow().values().cloned().collect();
        for run in open {
            self.tasks.spawner().spawn(Box::pin(async move {
                run.reload().await;
            }));
        }
        self.tasks_moved();
    }
}

/// How many offers of Undo stay good. One toast shows at a time, so this
/// only bounds what a long session keeps.
const UNDOS_KEPT: usize = 20;

impl Owned {
    /// Says a change made outside the Tasks page in the main window, with
    /// Undo, and has everything that shows tasks read them again.
    pub(crate) fn offer_task_undo(&self, said: Said) {
        self.tasks_changed();
        let token = NEXT_TASKS.fetch_add(1, Ordering::Relaxed);
        {
            let mut undos = self.task_undos.borrow_mut();
            undos.insert(token, said.undo);
            while undos.len() > UNDOS_KEPT {
                undos.pop_first();
            }
        }
        self.listener.changed(EngineEvent::TasksSaid {
            line: said.words,
            token,
        });
    }
}

/// The Tasks page the main window shows. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct TasksHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the Tasks page: `sink` draws it once the store was read.
    pub async fn open_tasks(
        self: Arc<Self>,
        sink: Arc<dyn TasksSink>,
    ) -> Result<Arc<TasksHandle>, FfiError> {
        let key = NEXT_TASKS.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let port = OwnerPort {
                    owned: Rc::downgrade(&owned),
                    core: Rc::clone(&owned.core),
                };
                let desk = SinkDesk {
                    sink,
                    owned: Rc::downgrade(&owned),
                };
                let run = Rc::new(TasksRun::new(port, desk));
                owned.tasks_open.borrow_mut().insert(key, Rc::clone(&run));
                run.reload().await;
            })
        })
        .await?;
        Ok(Arc::new(TasksHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }

    /// Takes back the change `EngineEvent::TasksSaid` named. False when it
    /// was taken back already or could not be.
    pub async fn undo_tasks(&self, token: u64) -> Result<bool, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, bool> {
            Box::pin(async move {
                let Some(undo) = owned.task_undos.borrow_mut().remove(&token) else {
                    return false;
                };
                let done = owned.core.write(move |c| change::take_back(c, undo)).await;
                owned.tasks_changed();
                if let Err(err) = &done {
                    owned.tasks_undo_failed(&err.to_string());
                }
                done.is_ok()
            })
        })
        .await
    }

    /// What `press` asks for while Tasks shows. It answers at once, as a
    /// key monitor must say whether it took the press before it goes on.
    pub fn tasks_key(&self, press: KeyPressData, typing: bool) -> Option<TasksKeyKind> {
        if crate::calendar::on_screen() != Space::Tasks {
            return None;
        }
        let press = keys::Press {
            characters: &press.characters,
            command: press.command,
            option: press.option,
            control: press.control,
        };
        Some(match keys::key(&press, typing)? {
            keys::Key::Search => TasksKeyKind::Search,
            keys::Key::Entry => TasksKeyKind::Entry,
        })
    }

    /// The colors a list can take, in the palette's order.
    pub fn task_colors(&self) -> Vec<TaskColorData> {
        mailrs_client::calendar::editor::colour_names()
            .into_iter()
            .enumerate()
            .map(|(at, name)| TaskColorData {
                name,
                color: page::hue_color(at).to_string(),
            })
            .collect()
    }
}

impl TasksHandle {
    /// Runs `job` with this page's run, unless it has closed: then nothing
    /// runs and `closed` is answered.
    async fn on_open<T: Send + 'static>(
        &self,
        closed: T,
        job: impl FnOnce(Rc<Run>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Ok(closed);
        };
        let key = self.key;
        mail.run(move |owned| -> LocalBoxFuture<'static, T> {
            let run = owned.tasks_open.borrow().get(&key).cloned();
            match run {
                Some(run) => job(run),
                None => Box::pin(async move { closed }),
            }
        })
        .await
    }
}

#[uniffi::export]
impl TasksHandle {
    /// Reads the store and draws the page again, as a new day needs.
    pub async fn reload(&self) -> Result<(), FfiError> {
        self.on_open((), |run| Box::pin(async move { run.reload().await }))
            .await
    }

    /// Shows a view or a list.
    pub async fn show(&self, filter: TaskFilterKind) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.show(filter.into()) })
        })
        .await
    }

    /// Searches every task, or closes the search with none.
    pub async fn search(&self, query: Option<String>) -> Result<(), FfiError> {
        self.on_open((), move |run| Box::pin(async move { run.search(query) }))
            .await
    }

    /// Opens a task's pane, or closes the open one.
    pub async fn open(&self, id: Option<i64>) -> Result<(), FfiError> {
        self.on_open((), move |run| Box::pin(async move { run.open(id) }))
            .await
    }

    /// Shows one task on All Tasks, with its pane.
    pub async fn show_task(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.show_task(id).await })
        })
        .await
    }

    /// What the entry's `text` was read as: the day, the time and the list.
    pub async fn chips(&self, text: String) -> Result<Vec<TaskMarkData>, FfiError> {
        self.on_open(Vec::new(), move |run| {
            Box::pin(async move { run.with(|page| chips(page, &text)) })
        })
        .await
    }

    /// Makes the task `text` describes. False when it has no name.
    pub async fn add(&self, text: String) -> Result<bool, FfiError> {
        self.on_open(false, move |run| {
            Box::pin(async move { run.add(&text).await })
        })
        .await
    }

    /// Ticks a task, or opens a done one again. The row of a ticked task
    /// says `leaving` until [`TasksHandle::gone`].
    pub async fn tick(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.tick(id).await })
        })
        .await
    }

    /// The row of a ticked task has faded.
    pub async fn gone(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| Box::pin(async move { run.gone(id) }))
            .await
    }

    /// Moves a task to `day`, "YYYY-MM-DD", or takes its date away.
    pub async fn move_to(&self, id: i64, day: Option<String>) -> Result<(), FfiError> {
        let Some(due) = day_of(day) else {
            return Ok(());
        };
        self.on_open((), move |run| {
            Box::pin(async move { run.move_to(id, due).await })
        })
        .await
    }

    /// Moves a task to tomorrow.
    pub async fn move_to_tomorrow(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move {
                let tomorrow = run.with(|p| mailrs_client::tasks::words::after(p.today, 1));
                run.move_to(id, Some(tomorrow)).await;
            })
        })
        .await
    }

    /// Moves every overdue task on screen to today.
    pub async fn overdue_to_today(&self) -> Result<(), FfiError> {
        self.on_open((), |run| {
            Box::pin(async move { run.overdue_to_today().await })
        })
        .await
    }

    pub async fn edit(&self, id: i64, edit: TaskEditData) -> Result<(), FfiError> {
        let Some(edit) = edit.read() else {
            return Ok(());
        };
        self.on_open((), move |run| {
            Box::pin(async move { run.edit(id, edit).await })
        })
        .await
    }

    pub async fn delete(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.delete(id).await })
        })
        .await
    }

    /// Makes a list and shows it.
    pub async fn new_list(&self, name: String) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.new_list(&name).await })
        })
        .await
    }

    pub async fn rename_list(&self, id: i64, name: String) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.rename_list(id, &name).await })
        })
        .await
    }

    /// Gives a list the color at `hue` of [`PenguinMail::task_colors`].
    pub async fn color_list(&self, id: i64, hue: u32) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.color_list(id, hue as usize).await })
        })
        .await
    }

    /// What deleting a list asks first, or none for one with no tasks.
    pub async fn delete_list_question(
        &self,
        id: i64,
    ) -> Result<Option<TaskListQuestionData>, FfiError> {
        self.on_open(None, move |run| {
            Box::pin(async move {
                run.with(|page| page.delete_question(id))
                    .map(|q| TaskListQuestionData {
                        heading: q.heading,
                        body: q.body,
                        delete: q.delete,
                    })
            })
        })
        .await
    }

    pub async fn delete_list(&self, id: i64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.delete_list(id).await })
        })
        .await
    }

    /// Takes back what the lane `token` names, while it is still up.
    pub async fn undo(&self, token: u64) -> Result<(), FfiError> {
        self.on_open((), move |run| {
            Box::pin(async move { run.undo_lane(token).await })
        })
        .await
    }

    /// The lane `token` names has had its time.
    pub async fn lane_done(&self, token: u64) -> Result<(), FfiError> {
        self.on_open((), move |run| Box::pin(async move { run.lane_done(token) }))
            .await
    }

    /// The conversation a task came from. None when it is gone, which the
    /// lane says.
    pub async fn message_of(&self, id: i64) -> Result<Option<TaskThreadData>, FfiError> {
        self.on_open(None, move |run| {
            Box::pin(async move {
                let (account, thread) = run.message_of(id).await?;
                Some(TaskThreadData { account, thread })
            })
        })
        .await
    }

    /// Closes the page: answers still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(run) = owned.tasks_open.borrow_mut().remove(&key) {
                run.close();
            }
        });
    }
}

impl Drop for TasksHandle {
    fn drop(&mut self) {
        self.close();
    }
}
