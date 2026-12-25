//! What every test of `PenguinMail` runs on: the demo core on a thread of
//! `ffi`'s own.
//!
//! Every demo core sweeps the temporary folder for demo folders whose
//! process is gone, and on macOS, which has no `/proc`, it takes every
//! folder for gone, its neighbours' included. So the tests hold `DEMO`
//! for as long as a core lives, as `client`'s own tests do.

// Each test file uses its own share of this module.
#![allow(dead_code)]

pub mod list;

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::future::{Either, LocalBoxFuture, select};
use mailrs_client::settings::Settings;
use mailrs_ffi::{EngineEvent, EngineListener, PenguinMail};

static DEMO: Mutex<()> = Mutex::new(());

pub fn demo_lock() -> MutexGuard<'static, ()> {
    DEMO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A variable the demo reads, set for as long as this lives. Taking it
/// away on drop, a failed assertion included, keeps a test that fails
/// from leaving its variable to the tests after it in this binary.
pub struct DemoVar(&'static str);

impl DemoVar {
    /// Hold the demo lock while the variable lives: the environment
    /// belongs to the whole process.
    pub fn set(name: &'static str, value: impl AsRef<std::ffi::OsStr>) -> DemoVar {
        // SAFETY: every test in this binary takes the demo lock before it
        // starts a core, the one reader, and the caller holds it.
        unsafe { std::env::set_var(name, value) };
        DemoVar(name)
    }
}

impl Drop for DemoVar {
    fn drop(&mut self) {
        // SAFETY: as in `set`.
        unsafe { std::env::remove_var(self.0) };
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Thread,
}

/// Every owner there is. The tests loop over it, so a second kind of
/// owner would run them all again.
pub const BOTH: [Mode; 1] = [Mode::Thread];

/// Hands each event to the test.
pub struct Listener(pub async_channel::Sender<EngineEvent>);

impl EngineListener for Listener {
    fn changed(&self, event: EngineEvent) {
        let _ = self.0.try_send(event);
    }
}

/// One owner of the demo core, with the events its listener heard.
pub struct Running {
    pub mail: Arc<PenguinMail>,
    pub events: async_channel::Receiver<EngineEvent>,
}

impl Running {
    pub fn open(mode: Mode) -> Running {
        let (heard, events) = async_channel::unbounded();
        let listener = Arc::new(Listener(heard));
        match mode {
            Mode::Thread => Running {
                mail: PenguinMail::open_on_own_thread(true, listener).expect("own thread opens"),
                events,
            },
        }
    }

    /// Waits for `future`. Fails the test after `secs` rather than hang it.
    pub fn wait<F: Future>(&mut self, secs: u64, future: F) -> F::Output {
        self.wait_for(secs, "an answer", future)
    }

    /// [`Running::wait`], saying `what` it waited for when it fails.
    pub fn wait_for<F: Future>(&mut self, secs: u64, what: &str, future: F) -> F::Output {
        let answer = futures::executor::block_on(within(secs, future));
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

/// Where the owner keeps its settings file.
pub fn settings_path(running: &mut Running) -> std::path::PathBuf {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(|core| -> LocalBoxFuture<'static, std::path::PathBuf> {
                let path = Settings::path_for(core.demo_folder());
                Box::pin(async move { path })
            }),
        )
        .unwrap()
}

/// Changes the settings as Preferences does: in the file the owner reads,
/// which it reads again when `accounts_changed` says the accounts or the
/// sidebar changed.
pub fn change_settings(running: &mut Running, change: impl FnOnce(&mut Settings)) {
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
