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
use std::thread::JoinHandle;

use futures::executor::LocalPool;
use futures::future::LocalBoxFuture;
use futures::task::LocalSpawnExt;
use mailrs_client::core::Core;

use crate::error::FfiError;
use crate::events::{self, EngineListener};

/// Runs work on the hosting app's main thread. The work arrives from any
/// thread; the future it makes runs as a local future on the main loop.
/// The GTK app implements it with `glib::MainContext::default().invoke`
/// and `spawn_local`, so `ffi` names no GLib.
pub trait Spawner: Send + Sync {
    fn spawn(&self, work: Box<dyn FnOnce() -> LocalBoxFuture<'static, ()> + Send>);
}

/// What the owner keeps on its own thread for the jobs it runs.
pub(crate) struct Owned {
    pub(crate) core: Rc<Core>,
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
    pub(crate) fn hosted(owned: Owned, spawner: Arc<dyn Spawner>) -> Owner {
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        HOSTED.with(|hosted| hosted.borrow_mut().insert(key, Rc::new(owned)));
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
                let owned = Rc::new(Owned { core });
                let mut pool = LocalPool::new();
                let spawner = pool.spawner();
                let _ = spawner.spawn_local(events::everything(Rc::clone(&owned.core), listener));
                pool.run_until(async {
                    while let Ok(command) = inbox.recv().await {
                        let _ = spawner.spawn_local(command(Rc::clone(&owned)));
                    }
                });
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
