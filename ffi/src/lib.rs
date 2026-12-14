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
mod listing;
mod owner;
mod thread;

pub use accounts::{AccountRow, FolderKind, MailboxKey, MailboxKind, MailboxRow, StandardBox};
pub use actions::{ActOutcome, MailCommand};
pub use compose::{AttachmentFile, DraftData, Identity, ReplyKindData, SendListener, SendOutcome};
pub use error::FfiError;
pub use events::{AccountStateKind, EngineEvent, EngineListener};
#[cfg(feature = "fake")]
pub use listing::Hold;
pub use listing::{ListHandle, ListSink, ThreadKey, ThreadRow};
pub use owner::{Preferences, Spawner};
#[cfg(feature = "fake")]
pub use thread::ThreadHold;
pub use thread::{
    ArticlePatch, AttachmentRow, ImageOffer, InlinePicture, ThemeKind, ThreadHandle, ThreadSink,
};

use owner::{Command, Owned, Owner};

uniffi::setup_scaffolding!();

/// The mail core, as Swift reaches it.
#[derive(uniffi::Object)]
pub struct PenguinMail {
    owner: Owner,
    /// Dropped by `close`. Every job races `gone` beside its own work, so
    /// a call still waiting then ends with Closed rather than hang.
    closing: Mutex<Option<async_channel::Sender<()>>>,
    gone: async_channel::Receiver<()>,
    listener: Arc<dyn EngineListener>,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the store, the demo's when `demo` says so, on a thread of its
    /// own, and starts syncing every account.
    #[uniffi::constructor]
    pub fn open_on_own_thread(
        demo: bool,
        listener: Arc<dyn EngineListener>,
    ) -> Result<Arc<PenguinMail>, FfiError> {
        let owner = Owner::own_thread(demo, Arc::clone(&listener))?;
        Ok(Arc::new(PenguinMail::new(owner, listener)))
    }

    /// Lets the core go. Every call still waiting, and every call after,
    /// ends with Closed. Dropping the last handle does the same.
    pub fn close(&self) {
        let Some(closing) = owner::lock(&self.closing).take() else {
            return;
        };
        drop(closing);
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
        listener: Arc<dyn EngineListener>,
    ) -> Arc<PenguinMail> {
        let owned = Rc::new(Owned::new(core, settings, Some(sending)));
        let mail = PenguinMail::new(Owner::hosted(owned, spawner), listener);
        // The unread counts' signal is a subscription of its own, so this
        // one does not take answers from the app's. The futures the open
        // lists start run beside it.
        let (listener, gone) = (Arc::clone(&mail.listener), mail.gone.clone());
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

    /// Runs `job` on the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn on_owner<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        self.run(move |owned| job(Rc::clone(&owned.core))).await
    }

    fn new(owner: Owner, listener: Arc<dyn EngineListener>) -> PenguinMail {
        let (closing, gone) = async_channel::bounded(1);
        PenguinMail {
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
