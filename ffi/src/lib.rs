//! The Swift-facing interface to `client::core::Core`, through UniFFI.
//!
//! Nothing here names GTK or GLib: Swift sees async calls, plain records
//! and one listener for engine events, whichever thread owns the core.
//! The GTK app hosts the core on its main thread and hands `ffi` a
//! `Spawner` ([`PenguinMail::hosted`]); a native host opens it on a thread
//! of `ffi`'s own ([`PenguinMail::open_on_own_thread`]).

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::future::{Either, LocalBoxFuture, select};
use mailrs_client::core::Core;
use mailrs_client::sending::Sending;
use mailrs_domain::{AccountId, ChangeEvent};

mod accounts;
mod actions;
mod compose;
mod error;
mod events;
mod host;
mod listing;
mod owner;
mod thread;
mod words;

pub use accounts::{AccountRow, FolderKind, MailboxKey, MailboxKind, MailboxRow, StandardBox};
pub use actions::{ActOutcome, MailCommand};
pub use compose::{
    AttachmentFile, DraftData, Identity, QuitOutcome, ReplyKindData, SendListener, SendOutcome,
    quit_patience_seconds,
};
pub use error::FfiError;
pub use events::{AccountStateKind, EngineEvent, EngineListener};
pub use host::{Handover, HandoverCallback, HandoverRequest, NativeWindows};
#[cfg(feature = "fake")]
pub use listing::Hold;
pub use listing::{ListHandle, ListSink, ThreadKey, ThreadRow};
pub use owner::{Preferences, Spawner};
#[cfg(feature = "fake")]
pub use thread::ThreadHold;
pub use thread::{
    ArticlePatch, AttachmentRow, ImageOffer, InlinePicture, ThemeKind, ThreadHandle, ThreadSink,
};
pub use words::{Pair, fill, tr, tr_plural};

use owner::{Command, Owned, Owner};

uniffi::setup_scaffolding!();

/// The mail core, as Swift reaches it.
#[derive(uniffi::Object)]
pub struct PenguinMail {
    owner: Arc<Owner>,
    /// Dropped by `close`. Every job races `gone` beside its own work, so
    /// a call still waiting then ends with Closed rather than hang.
    closing: Mutex<Option<async_channel::Sender<()>>>,
    gone: async_channel::Receiver<()>,
    listener: Arc<events::Relay>,
    handover: Arc<Handover>,
    native_windows: Mutex<Option<Arc<dyn NativeWindows>>>,
    /// What the hosting app does when Swift's main window opens or
    /// closes. None on the own thread, where the core hears it directly.
    window_shown: Mutex<Option<WindowShown>>,
}

/// What the hosting app does with [`PenguinMail::main_window_shown`]. It
/// runs on the owner, the app's main thread.
pub type WindowShownCallback = Box<dyn Fn(bool) + Send + Sync>;

type WindowShown = Arc<dyn Fn(bool) + Send + Sync>;

#[uniffi::export]
impl PenguinMail {
    /// Opens the store, the demo's when `demo` says so, on a thread of its
    /// own, and starts syncing every account.
    #[uniffi::constructor]
    pub fn open_on_own_thread(
        demo: bool,
        listener: Arc<dyn EngineListener>,
    ) -> Result<Arc<PenguinMail>, FfiError> {
        bind_language();
        let relay = events::Relay::new(Some(listener));
        let owner = Owner::own_thread(demo, Arc::clone(&relay) as Arc<dyn EngineListener>)?;
        Ok(Arc::new(PenguinMail::new(owner, relay)))
    }

    /// Sets who hears the engine's events, in place of any before. A
    /// hosted core hears no one until Swift registers, and an event before
    /// that is dropped.
    pub fn register_listener(&self, listener: Arc<dyn EngineListener>) {
        self.listener.register(listener);
    }

    /// Swift's way to a window the host still draws. On the own thread
    /// no host window exists, and what it asks for goes nowhere.
    pub fn handover(&self) -> Arc<Handover> {
        Arc::clone(&self.handover)
    }

    /// Keeps the windows Swift draws, for the app to open. Swift registers
    /// them once, at start; a second registration takes the first's place.
    pub fn register_native_windows(&self, windows: Arc<dyn NativeWindows>) {
        *owner::lock(&self.native_windows) = Some(windows);
    }

    /// Says Swift's main window opened (`true`) or closed. Sync looks at
    /// mailboxes other than the inbox less often while no window is open.
    /// A hosting app counts it with its own windows; on the own thread the
    /// core hears it directly.
    pub fn main_window_shown(&self, shown: bool) {
        let app = owner::lock(&self.window_shown).clone();
        self.post(move |owned| match app {
            Some(app) => app(shown),
            None => owned.core.set_window_open(shown),
        });
    }

    /// Lets the core go. Every call still waiting, and every call after,
    /// ends with Closed. Dropping the last handle does the same. The app's
    /// callbacks go with it, on the calling thread: a hosting app closes
    /// the core on its main thread, where its callbacks live.
    pub fn close(&self) {
        let Some(closing) = owner::lock(&self.closing).take() else {
            return;
        };
        drop(closing);
        self.handover.forget();
        let shown = owner::lock(&self.window_shown).take();
        drop(shown);
        self.owner.stop();
    }
}

impl PenguinMail {
    /// Serves `core`, which lives on the calling thread, the GTK app's
    /// main thread. Work reaches that thread through `spawner`. The app
    /// keeps reading `core.events` and `core.started` itself and hands
    /// each to [`PenguinMail::forward`] and
    /// [`PenguinMail::forward_started`], so the two never race for one
    /// receiver. `sending` is the app's, so its composers and Swift's
    /// share one outbox loop and one Undo Send; the app runs its scheduler
    /// and flushes it on Quit.
    pub fn hosted(
        core: Rc<Core>,
        settings: Rc<dyn Preferences>,
        sending: Rc<Sending>,
        spawner: Arc<dyn Spawner>,
    ) -> Arc<PenguinMail> {
        let relay = events::Relay::new(None);
        let owned = Rc::new(Owned::new(
            core,
            settings,
            Some(sending),
            Arc::clone(&relay) as Arc<dyn EngineListener>,
        ));
        let mail = PenguinMail::new(Owner::hosted(owned, spawner), relay);
        // The unread counts' signal is a subscription of its own, so this
        // one does not take answers from the app's. The futures the open
        // lists start run beside it.
        let (listener, gone) = (
            Arc::clone(&mail.listener) as Arc<dyn EngineListener>,
            mail.gone.clone(),
        );
        let background: Command = Box::new(move |owned| {
            Box::pin(async move {
                let tasks = owned.tasks.run();
                let counts = events::counts(&owned.core, &listener);
                let both = std::pin::pin!(futures::future::join(counts, tasks));
                select(both, std::pin::pin!(gone.recv())).await;
            })
        });
        // Only a closed owner refuses, and this one is new.
        let _ = mail.owner.send(background);
        Arc::new(mail)
    }

    /// Hands one of the engine's events to Swift's listener and to the
    /// open lists, from the hosting app's own reader of `core.events`.
    pub fn forward(&self, event: &ChangeEvent) {
        if !self.open() {
            return;
        }
        let heard = event.clone();
        self.post(move |owned| owned.heard(&heard));
        if let Some(event) = EngineEvent::of(event) {
            self.listener.changed(event);
        }
    }

    /// Says the accounts, or how the sidebar shows them, changed: an
    /// account added or removed, renamed, recoloured or moved, or the
    /// sidebar's rows hidden or reordered. The engine has no event for
    /// these; the GTK app calls this after each such change in
    /// Preferences. The settings and every open list are read again on the
    /// owner, and Swift's listener hears `AccountsChanged` after that, so
    /// what Swift reads then is current.
    pub fn forward_accounts_changed(&self) {
        let listener = Arc::clone(&self.listener);
        self.post(move |owned| {
            owned.accounts_changed();
            listener.changed(EngineEvent::AccountsChanged);
        });
    }

    /// Tells Swift's listener an account started, from the hosting app's
    /// own reader of `core.started`.
    pub fn forward_started(&self, account: AccountId) {
        if self.open() {
            self.listener.changed(EngineEvent::started(account));
        }
    }

    /// Takes what the hosting app does with a [`HandoverRequest`], called
    /// on the owner, its main thread. Until this is called, and on the own
    /// thread, a request goes nowhere.
    pub fn set_handover(&self, callback: HandoverCallback) {
        self.handover.set(callback);
    }

    /// Takes what the hosting app does when Swift's main window opens or
    /// closes, called on the owner, its main thread.
    pub fn set_main_window_shown(&self, callback: WindowShownCallback) {
        *owner::lock(&self.window_shown) = Some(Arc::from(callback));
    }

    /// The windows Swift registered, once it has.
    pub fn native_windows(&self) -> Option<Arc<dyn NativeWindows>> {
        owner::lock(&self.native_windows).clone()
    }

    /// Runs `job` on the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn on_owner<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        self.run(move |owned| job(Rc::clone(&owned.core))).await
    }

    fn new(owner: Owner, listener: Arc<events::Relay>) -> PenguinMail {
        let (closing, gone) = async_channel::bounded(1);
        let owner = Arc::new(owner);
        PenguinMail {
            handover: Arc::new(Handover::new(Arc::clone(&owner), gone.clone())),
            native_windows: Mutex::new(None),
            window_shown: Mutex::new(None),
            owner,
            closing: Mutex::new(Some(closing)),
            gone,
            listener,
        }
    }

    fn open(&self) -> bool {
        !self.gone.is_closed()
    }

    /// Runs `job` on the owner with what the owner keeps there, the core
    /// among it, and brings its answer back to whichever thread awaits.
    /// Every exported call goes through here. The answer is Closed when
    /// the handle closes before `job` answers, whether the job runs, waits
    /// in the owner's queue or never runs, and when the owner drops the
    /// job unanswered.
    async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let answered = self.dispatch(job)?;
        // The caller races `gone` too, not only the job: a host may keep a
        // command it never runs nor drops, as GLib keeps what `invoke`
        // queued after its loop quit, and `close` must end this call then.
        let gone = self.gone.clone();
        match select(answered, std::pin::pin!(gone.recv())).await {
            Either::Left((Ok(value), _)) => Ok(value),
            Either::Left((Err(_), _)) | Either::Right(_) => Err(FfiError::Closed),
        }
    }

    /// Runs `job` on the owner without waiting for it, for a call Swift
    /// makes and forgets, such as showing a mailbox. Nothing runs once the
    /// handle closed.
    fn post(&self, job: impl FnOnce(&Rc<Owned>) + Send + 'static) {
        let _ = self.dispatch(move |owned| {
            job(&owned);
            Box::pin(async {})
        });
    }

    /// Sends `job` to the owner, racing `gone` there, and gives back where
    /// its answer arrives.
    fn dispatch<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<futures::channel::oneshot::Receiver<T>, FfiError> {
        if !self.open() {
            return Err(FfiError::Closed);
        }
        let (answer, answered) = futures::channel::oneshot::channel();
        let gone = self.gone.clone();
        let command: Command = Box::new(move |owned| {
            Box::pin(async move {
                let work = job(owned);
                if let Either::Left((value, _)) = select(work, std::pin::pin!(gone.recv())).await {
                    let _ = answer.send(value);
                }
            })
        });
        self.owner.send(command)?;
        Ok(answered)
    }
}

impl Drop for PenguinMail {
    fn drop(&mut self) {
        self.close();
    }
}

/// Binds gettext to the person's chosen language, as the GTK app does at
/// the top of `main`, before Swift looks up its first word. A hosted core
/// skips this: the app bound it already. Only the first opening binds, so
/// a host that opens the core again does not change the environment
/// under threads already running.
fn bind_language() {
    static BOUND: std::sync::Once = std::sync::Once::new();
    BOUND.call_once(|| {
        // The person's own preference even for the demo, as the app does:
        // it is their copy of the app they are looking at.
        let early = mailrs_client::settings::Settings::load(
            &mailrs_client::settings::Settings::default_path(),
        );
        mailrs_client::language::bind(&early.language);
    });
}
