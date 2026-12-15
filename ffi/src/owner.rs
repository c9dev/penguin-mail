//! The thread `Core` lives on, and how a call from any thread reaches it.
//!
//! `Core` is single-threaded: it hands out `Rc`s and its futures borrow
//! it. So one thread owns it and every call is a job sent there. Under
//! the GTK app that thread is GTK's main thread, reached through the
//! app's `Spawner`; a native host has `ffi` start a thread of its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::thread::JoinHandle;

use futures::StreamExt;
use futures::channel::mpsc;
use futures::executor::LocalPool;
use futures::future::LocalBoxFuture;
use futures::stream::FuturesUnordered;
use futures::task::LocalSpawnExt;
use mailrs_client::core::Core;
use mailrs_client::listing::Work;
use mailrs_client::open_thread::pictures::Inline;
use mailrs_client::sending::Sending;
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, ChangeEvent};

use crate::actions::Undos;
use crate::compose::{Composing, OwnSendSettings};
use crate::error::FfiError;
use crate::events::{self, EngineListener};
use crate::listing::{OpenList, OwnerClock};
use crate::thread::OpenConversation;

/// Runs work on the hosting app's main thread. The work arrives from any
/// thread; the future it makes runs as a local future on the main loop.
/// The GTK app implements it with `glib::MainContext::default().invoke`
/// and `spawn_local`, so `ffi` names no GLib.
pub trait Spawner: Send + Sync {
    fn spawn(&self, work: Box<dyn FnOnce() -> LocalBoxFuture<'static, ()> + Send>);
}

/// The person's settings, as the host keeps them: the GTK app hands over
/// its own, which change as Preferences changes them; the own thread
/// reads the file the app would. Called on the owner's thread.
pub trait Preferences {
    fn settings(&self) -> Settings;
    /// The name `account` sends under, when the host knows one the
    /// settings' send-as addresses do not hold: the GTK app asks Gmail.
    /// None leaves the name to those addresses.
    fn sender_name(&self, _account: AccountId) -> Option<String> {
        None
    }
    /// The host said the accounts, or how the sidebar shows them, changed:
    /// a copy of the settings is read again. The app's own need nothing.
    fn changed(&self) {}
}

/// The settings file, as the own thread last read it: when it opened and
/// whenever the host says the accounts or the sidebar changed.
struct SettingsFile {
    path: std::path::PathBuf,
    read: RefCell<Settings>,
}

impl SettingsFile {
    fn open(path: std::path::PathBuf) -> SettingsFile {
        let read = RefCell::new(Settings::open(&path).settings);
        SettingsFile { path, read }
    }
}

impl Preferences for SettingsFile {
    fn settings(&self) -> Settings {
        self.read.borrow().clone()
    }

    fn changed(&self) {
        // `load`, not `open`: a file that no longer parses was set aside
        // when the thread opened, and only that once.
        *self.read.borrow_mut() = Settings::load(&self.path);
    }
}

/// What the owner keeps on its own thread for the jobs it runs.
pub(crate) struct Owned {
    pub(crate) core: Rc<Core>,
    pub(crate) settings: Rc<dyn Preferences>,
    pub(crate) tasks: Tasks,
    /// The thread lists Swift has open, by their handle's key.
    pub(crate) lists: RefCell<HashMap<u64, Rc<OpenList>>>,
    /// The conversations Swift has open, by their handle's key.
    pub(crate) threads: RefCell<HashMap<u64, Rc<OpenConversation>>>,
    /// The inline pictures the conversations fetched, kept for the next
    /// opening, as one GTK window keeps them for its views.
    pub(crate) pictures: Rc<Inline>,
    /// The actions Swift started and may undo, by token.
    pub(crate) undos: Undos,
    /// The messages Swift writes, and the window that hears of its sends.
    pub(crate) composing: Rc<Composing>,
    /// The host's sending, which GTK's composers share, or the own
    /// thread's.
    pub(crate) sending: Rc<Sending>,
    /// Swift's listener, which a list or a conversation tells what the
    /// engine's events alone do not say.
    pub(crate) listener: Arc<dyn EngineListener>,
}

impl Owned {
    /// What the owner keeps, with the host's `sending`, or one of its own
    /// on its own clock when the host has none.
    pub(crate) fn new(
        core: Rc<Core>,
        settings: Rc<dyn Preferences>,
        sending: Option<Rc<Sending>>,
        listener: Arc<dyn EngineListener>,
    ) -> Owned {
        let tasks = Tasks::new();
        let composing = Rc::new(Composing::default());
        let sending = sending.unwrap_or_else(|| {
            let clock = OwnerClock {
                core: Rc::clone(&core),
                tasks: tasks.spawner(),
            };
            let settings = OwnSendSettings {
                core: Rc::clone(&core),
                settings: Rc::clone(&settings),
                composing: Rc::clone(&composing),
            };
            Sending::new(
                Rc::clone(&core),
                Rc::new(clock),
                Rc::new(settings),
                Rc::clone(&composing) as Rc<dyn mailrs_client::sending::SendNotices>,
            )
        });
        Owned {
            settings,
            tasks,
            lists: RefCell::default(),
            threads: RefCell::default(),
            pictures: Rc::new(Inline::new(Rc::clone(&core))),
            undos: Undos::default(),
            composing,
            sending,
            listener,
            core,
        }
    }

    /// Hands an engine event to every open list and conversation.
    pub(crate) fn heard(&self, event: &ChangeEvent) {
        for list in self.open_lists() {
            list.heard(event);
        }
        for thread in self.open_threads() {
            thread.heard(event);
        }
    }

    /// The accounts, or how the sidebar shows them, changed: the settings
    /// and every open list read them again.
    pub(crate) fn accounts_changed(&self) {
        self.settings.changed();
        for list in self.open_lists() {
            list.accounts_changed();
        }
        for thread in self.open_threads() {
            thread.accounts_changed();
        }
    }

    /// A copy, so a list may open or close another while it is told.
    pub(crate) fn open_lists(&self) -> Vec<Rc<OpenList>> {
        self.lists.borrow().values().cloned().collect()
    }

    pub(crate) fn open_threads(&self) -> Vec<Rc<OpenConversation>> {
        self.threads.borrow().values().cloned().collect()
    }
}

/// Starts a future among the owner's [`Tasks`].
#[derive(Clone)]
pub(crate) struct TaskSpawner(mpsc::UnboundedSender<Work>);

impl TaskSpawner {
    pub(crate) fn spawn(&self, work: Work) {
        // Refused only once the runner went with the owner.
        let _ = self.0.unbounded_send(work);
    }
}

/// Futures started on the owner that nobody waits for, such as a list's
/// next page. The owner has no executor `ffi` can reach when the GTK app
/// hosts it, so one long job, started with the owner, runs them all.
pub(crate) struct Tasks {
    queue: mpsc::UnboundedSender<Work>,
    runner: RefCell<Option<mpsc::UnboundedReceiver<Work>>>,
}

impl Tasks {
    fn new() -> Tasks {
        let (queue, runner) = mpsc::unbounded();
        Tasks {
            queue,
            runner: RefCell::new(Some(runner)),
        }
    }

    /// Starts futures here from anything that keeps the returned handle.
    pub(crate) fn spawner(&self) -> TaskSpawner {
        TaskSpawner(self.queue.clone())
    }

    /// Runs every future spawned here, for as long as the owner runs it.
    /// Only the first call gets the queue; a second runs nothing.
    pub(crate) fn run(&self) -> LocalBoxFuture<'static, ()> {
        let Some(mut queue) = self.runner.borrow_mut().take() else {
            return Box::pin(async {});
        };
        let mut running = FuturesUnordered::<Work>::new();
        Box::pin(futures::future::poll_fn(move |cx| {
            while let Poll::Ready(Some(work)) = queue.poll_next_unpin(cx) {
                running.push(work);
            }
            // Ready(None) once every future ended; the queue's waker
            // brings the next one.
            while let Poll::Ready(Some(())) = running.poll_next_unpin(cx) {}
            Poll::Pending
        }))
    }
}

/// One call's work, made on the owner from what it keeps there.
pub(crate) type Command = Box<dyn FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, ()> + Send>;

thread_local! {
    /// The hosted owners' cores, on the thread that hosts them, by key.
    /// `PenguinMail` must be `Send`, so it keeps a key rather than the `Rc`.
    static HOSTED: RefCell<HashMap<u64, Rc<Owned>>> = RefCell::default();
}

static NEXT_KEY: AtomicU64 = AtomicU64::new(0);

pub(crate) enum Owner {
    Hosted {
        spawner: Arc<dyn Spawner>,
        key: u64,
    },
    Thread {
        /// An async channel rather than `std::sync::mpsc`: the owner
        /// thread waits for the next command on the same executor that
        /// runs the jobs before it, which a blocking receive would stop.
        commands: Mutex<Option<async_channel::Sender<Command>>>,
        thread: Mutex<Option<JoinHandle<()>>>,
    },
}

impl Owner {
    /// Keeps `owned` on this thread, the host's, for jobs that arrive
    /// through `spawner`.
    pub(crate) fn hosted(owned: Rc<Owned>, spawner: Arc<dyn Spawner>) -> Owner {
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        HOSTED.with(|hosted| hosted.borrow_mut().insert(key, owned));
        Owner::Hosted { spawner, key }
    }

    /// Starts a thread, opens the core there and serves commands until
    /// they stop. `serve` runs beside the commands, on the same executor,
    /// for as long as the owner does.
    ///
    /// The executor is `futures`' `LocalPool`, not tokio's `LocalSet`:
    /// `Core` runs its own tokio runtime and blocks on it while opening
    /// and in some calls, which panics inside another tokio context. A
    /// `LocalPool` gives the thread what GTK's main loop gives the app's
    /// main thread, local futures with no runtime around them.
    pub(crate) fn own_thread(
        demo: bool,
        listener: Arc<dyn EngineListener>,
    ) -> Result<Owner, FfiError> {
        let (commands, inbox) = async_channel::unbounded::<Command>();
        let (opened, open) = std::sync::mpsc::sync_channel::<Result<(), FfiError>>(1);
        let thread = std::thread::Builder::new()
            .name("penguin-mail-core".into())
            // The size of a main thread's stack, which the GTK app runs
            // `Core` on.
            .stack_size(mailrs_sync::WORKER_STACK)
            .spawn(move || {
                // Before any executor: opening blocks on the core's own
                // runtime.
                let core = match Core::open(demo) {
                    Ok(core) => core,
                    Err(err) => {
                        let _ = opened.send(Err(FfiError::failed(err)));
                        return;
                    }
                };
                let _ = opened.send(Ok(()));
                let settings = SettingsFile::open(Settings::path_for(core.demo_folder()));
                let owned = Rc::new(Owned::new(
                    core,
                    Rc::new(settings),
                    None,
                    Arc::clone(&listener),
                ));
                let mut pool = LocalPool::new();
                let spawner = pool.spawner();
                let _ = spawner.spawn_local(events::everything(Rc::clone(&owned), listener));
                let _ = spawner.spawn_local(owned.tasks.run());
                owned.sending.start_scheduler();
                pool.run_until(async {
                    while let Ok(command) = inbox.recv().await {
                        let _ = spawner.spawn_local(command(Rc::clone(&owned)));
                    }
                });
                // A message still inside its Undo delay goes now, or waits
                // in the outbox for the next start, as the GTK app's Quit
                // sends it rather than drop it.
                pool.run_until(owned.sending.flush_for_quit());
                // The jobs still running go first, so their callers hear
                // Closed, and the core, its folder and its sync lock go
                // after them, before `close` returns.
                drop(pool);
                drop(owned);
            })
            .map_err(FfiError::failed)?;
        match open.recv() {
            Ok(Ok(())) => Ok(Owner::Thread {
                commands: Mutex::new(Some(commands)),
                thread: Mutex::new(Some(thread)),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(FfiError::Failed {
                    reason: "the mail core's thread stopped while opening".into(),
                })
            }
        }
    }

    /// Hands `command` to the owner. Closed once the owner stopped taking
    /// commands.
    pub(crate) fn send(&self, command: Command) -> Result<(), FfiError> {
        match self {
            Owner::Hosted { spawner, key } => {
                let key = *key;
                spawner.spawn(Box::new(move || {
                    Box::pin(async move {
                        // Gone when the owner closed before this ran; the
                        // command drops, and its caller hears Closed.
                        if let Some(owned) =
                            HOSTED.with(|hosted| hosted.borrow().get(&key).cloned())
                        {
                            command(owned).await;
                        }
                    })
                }));
                Ok(())
            }
            Owner::Thread { commands, .. } => lock(commands)
                .as_ref()
                .ok_or(FfiError::Closed)?
                .try_send(command)
                .map_err(|_| FfiError::Closed),
        }
    }

    /// Lets the core go. The hosted owner drops its hold on the app's
    /// core on the main loop, where the `Rc` lives. The own thread stops
    /// taking commands, drops what still runs and the core, and ends; this
    /// waits for it unless it runs on that thread, as from a listener.
    pub(crate) fn stop(&self) {
        match self {
            Owner::Hosted { spawner, key } => {
                let key = *key;
                spawner.spawn(Box::new(move || {
                    HOSTED.with(|hosted| hosted.borrow_mut().remove(&key));
                    Box::pin(async {})
                }));
            }
            Owner::Thread { commands, thread } => {
                drop(lock(commands).take());
                let Some(thread) = lock(thread).take() else {
                    return;
                };
                if thread.thread().id() != std::thread::current().id() {
                    let _ = thread.join();
                }
            }
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
