//! What every test of `PenguinMail` runs on: the demo core under each of
//! its two owners, the GTK app's main thread (here the test thread,
//! running a `LocalPool` the way GLib's main loop runs the app's futures)
//! and a thread of its own.
//!
//! Every demo core sweeps the temporary folder for demo folders whose
//! process is gone, and on macOS, which has no `/proc`, it takes every
//! folder for gone, its neighbours' included. So the tests hold `DEMO`
//! for as long as a core lives, as `client`'s own tests do.

// Each test file uses its own share of this module.
#![allow(dead_code)]

pub mod list;

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::executor::{LocalPool, LocalSpawner};
use futures::future::{Either, FutureExt, LocalBoxFuture, select};
use futures::task::LocalSpawnExt;
use mailrs_client::compose::Draft;
use mailrs_client::core::Core;
use mailrs_client::sending::{Clock, HeldId, SendNotices, SendSettings, Sending, Sent};
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, MessageMeta};
use mailrs_ffi::{EngineEvent, EngineListener, PenguinMail, Preferences, Spawner};

static DEMO: Mutex<()> = Mutex::new(());

pub fn demo_lock() -> MutexGuard<'static, ()> {
    DEMO.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Hosted,
    Thread,
}

pub const BOTH: [Mode; 2] = [Mode::Hosted, Mode::Thread];

/// Hands each event to the test.
pub struct Listener(pub async_channel::Sender<EngineEvent>);

impl EngineListener for Listener {
    fn changed(&self, event: EngineEvent) {
        let _ = self.0.try_send(event);
    }
}

pub type Work = Box<dyn FnOnce() -> LocalBoxFuture<'static, ()> + Send>;

/// The app's spawner as GLib gives it: work handed over from any thread
/// runs as a local future on the main loop, here the test's `LocalPool`.
struct PoolSpawner(async_channel::Sender<Work>);

impl Spawner for PoolSpawner {
    fn spawn(&self, work: Work) {
        let _ = self.0.try_send(work);
    }
}

/// The settings the app keeps, which its Preferences change in place,
/// and the names it learned of Gmail.
pub struct AppSettings(pub Rc<RefCell<Settings>>, pub Names);

/// The names the app learned of Gmail, by account.
pub type Names = Rc<RefCell<HashMap<AccountId, String>>>;

impl Preferences for AppSettings {
    fn settings(&self) -> Settings {
        self.0.borrow().clone()
    }

    fn sender_name(&self, account: AccountId) -> Option<String> {
        self.1.borrow().get(&account).cloned()
    }
}

/// The settings from where the app reads them for this core: the demo's
/// own file, which the demo starts without.
pub fn app_settings(core: &Core) -> Rc<dyn Preferences> {
    let path = Settings::path_for(core.demo_folder());
    let settings = Rc::new(RefCell::new(Settings::open(&path).settings));
    Rc::new(AppSettings(settings, Names::default()))
}

/// The app's main loop as sending's clock: waits on the core's runtime,
/// work on the test's pool, as GLib runs the app's.
struct PoolClock {
    core: Rc<Core>,
    spawner: LocalSpawner,
}

impl Clock for PoolClock {
    fn sleep(&self, d: Duration) -> LocalBoxFuture<'static, ()> {
        let timer = self
            .core
            .runtime()
            .spawn(async move { tokio::time::sleep(d).await });
        async move {
            let _ = timer.await;
        }
        .boxed_local()
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        let _ = self.spawner.spawn_local(work);
    }
}

/// The app's Undo Send delay, from the settings it keeps.
struct AppSendSettings(Rc<RefCell<Settings>>);

impl SendSettings for AppSendSettings {
    fn undo_delay(&self) -> Duration {
        Duration::from_secs(self.0.borrow().undo_send.seconds().into())
    }

    fn signed(&self, draft: Draft) -> Draft {
        draft
    }
}

/// What the GTK window heard of sending, one line for each notice.
#[derive(Default)]
pub struct AppWindow(pub RefCell<Vec<String>>);

impl SendNotices for AppWindow {
    fn undo_offered(&self, _: HeldId, _: Duration) -> bool {
        self.0.borrow_mut().push("undo offered".into());
        true
    }

    fn reopen(&self, draft: Draft, _: Option<&str>) {
        self.0
            .borrow_mut()
            .push(format!("reopened {}", draft.subject));
    }

    fn sent(&self, sent: Sent) {
        self.0.borrow_mut().push(format!("sent: {}", sent.said));
    }

    fn toast(&self, text: &str) {
        self.0.borrow_mut().push(format!("toast: {text}"));
    }

    fn outbox_changed(&self) {
        self.0.borrow_mut().push("outbox changed".into());
    }

    fn reminders_returned(&self, _: Vec<MessageMeta>) {}
}

/// The app's sending, on its main loop, with its window as the notices.
pub fn app_sending(
    core: &Rc<Core>,
    spawner: &LocalSpawner,
    settings: &Rc<RefCell<Settings>>,
    window: &Rc<AppWindow>,
) -> Rc<Sending> {
    Sending::new(
        Rc::clone(core),
        Rc::new(PoolClock {
            core: Rc::clone(core),
            spawner: spawner.clone(),
        }),
        Rc::new(AppSendSettings(Rc::clone(settings))),
        Rc::clone(window) as Rc<dyn SendNotices>,
    )
}

/// One owner of the demo core, with the events its listener heard.
pub struct Running {
    pub mail: Arc<PenguinMail>,
    /// The hosted owner's main loop. None on the own-thread owner.
    pub pool: Option<LocalPool>,
    pub events: async_channel::Receiver<EngineEvent>,
    /// The settings the hosted owner was handed, which a test changes as
    /// the app's Preferences would. None on the own-thread owner, which
    /// reads the file.
    pub settings: Option<Rc<RefCell<Settings>>>,
    /// What the GTK window heard of the app's sending, which the hosted
    /// owner shares. None on the own-thread owner.
    pub app_window: Option<Rc<AppWindow>>,
    /// The names the app learned of Gmail, which only the hosted owner
    /// hears of.
    pub names: Names,
}

impl Running {
    pub fn open(mode: Mode) -> Running {
        Running::open_with(mode, None)
    }

    /// Opens with `settings` in place of the demo's own, which only the
    /// hosted owner takes: the app hands it the settings it keeps.
    pub fn open_with(mode: Mode, settings: Option<Settings>) -> Running {
        let (heard, events) = async_channel::unbounded();
        let listener = Arc::new(Listener(heard));
        match mode {
            Mode::Thread => Running {
                mail: PenguinMail::open_on_own_thread(true, listener).expect("own thread opens"),
                pool: None,
                events,
                settings: None,
                app_window: None,
                names: Names::default(),
            },
            Mode::Hosted => {
                let core = Core::open(true).expect("the demo opens");
                let pool = LocalPool::new();
                let spawner = pool.spawner();
                let (handed, work) = async_channel::unbounded::<Work>();
                let local = spawner.clone();
                spawner
                    .spawn_local(async move {
                        while let Ok(work) = work.recv().await {
                            let _ = local.spawn_local(work());
                        }
                    })
                    .unwrap();
                let settings = Rc::new(RefCell::new(settings.unwrap_or_else(|| {
                    Settings::open(&Settings::path_for(core.demo_folder())).settings
                })));
                let app_window = Rc::new(AppWindow::default());
                let sending = app_sending(&core, &spawner, &settings, &app_window);
                let names = Names::default();
                let mail = PenguinMail::hosted(
                    Rc::clone(&core),
                    Rc::new(AppSettings(Rc::clone(&settings), Rc::clone(&names))),
                    sending,
                    Arc::new(PoolSpawner(handed)),
                );
                mail.register_listener(listener);
                forward_like_the_app(&spawner, &core, &mail);
                Running {
                    mail,
                    pool: Some(pool),
                    events,
                    settings: Some(settings),
                    app_window: Some(app_window),
                    names,
                }
            }
        }
    }

    /// Waits for `future`, running the main loop meanwhile when there is
    /// one. Fails the test after `secs` rather than hang it.
    pub fn wait<F: Future>(&mut self, secs: u64, future: F) -> F::Output {
        self.wait_for(secs, "an answer", future)
    }

    /// [`Running::wait`], saying `what` it waited for when it fails.
    pub fn wait_for<F: Future>(&mut self, secs: u64, what: &str, future: F) -> F::Output {
        let bounded = within(secs, future);
        let answer = match &mut self.pool {
            Some(pool) => pool.run_until(bounded),
            None => futures::executor::block_on(bounded),
        };
        answer.unwrap_or_else(|| panic!("{what}: nothing answered within {secs} s"))
    }

    /// Starts `call` on a thread of its own, as Swift's executor would
    /// run it, and gives back where its answer arrives.
    pub fn call<T, F>(&self, call: F) -> async_channel::Receiver<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (answer, answered) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = answer.send_blocking(futures::executor::block_on(call));
        });
        answered
    }
}

/// The GTK app's own `core.events` and `core.started` readers, which hand
/// each event on to `ffi` too, so the two never share a receiver.
fn forward_like_the_app(
    spawner: &futures::executor::LocalSpawner,
    core: &Rc<Core>,
    mail: &Arc<PenguinMail>,
) {
    let (events, forward) = (core.events.clone(), Arc::clone(mail));
    spawner
        .spawn_local(async move {
            while let Ok(event) = events.recv().await {
                forward.forward(&event);
            }
        })
        .unwrap();
    let (started, forward) = (core.started.clone(), Arc::clone(mail));
    spawner
        .spawn_local(async move {
            while let Ok(account) = started.recv().await {
                forward.forward_started(account);
            }
        })
        .unwrap();
}

/// Changes the settings as Preferences does: the ones the app hands the
/// hosted owner, or the file the own thread reads, which it reads again
/// when the host says the accounts or the sidebar changed.
pub fn change_settings(running: &mut Running, change: impl FnOnce(&mut Settings)) {
    if let Some(settings) = &running.settings {
        change(&mut settings.borrow_mut());
        return;
    }
    let mail = Arc::clone(&running.mail);
    let path = running
        .wait(
            30,
            mail.on_owner(|core| -> LocalBoxFuture<'static, std::path::PathBuf> {
                let path = Settings::path_for(core.demo_folder());
                Box::pin(async move { path })
            }),
        )
        .unwrap();
    let mut settings = Settings::load(&path);
    change(&mut settings);
    settings.save(&path).unwrap();
}

/// `future`'s answer, or None when `secs` pass first.
pub async fn within<F: Future>(secs: u64, future: F) -> Option<F::Output> {
    let (ring, rung) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        let _ = ring.send_blocking(());
    });
    let late = std::pin::pin!(rung.recv());
    match select(std::pin::pin!(future), late).await {
        Either::Left((answer, _)) => Some(answer),
        Either::Right(_) => None,
    }
}

/// The demo folders this process holds in the temporary folder.
pub fn demo_folders() -> Vec<std::path::PathBuf> {
    let mine = format!("penguin-mail-demo-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&mine))
        .map(|entry| entry.path())
        .collect()
}
