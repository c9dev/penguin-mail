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
use mailrs_domain::{AccountId, ChangeEvent};

mod error;
mod events;
mod owner;

pub use error::FfiError;
pub use events::{AccountStateKind, EngineEvent, EngineListener};
pub use owner::Spawner;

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

/// An account, as the sidebar names it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Account {
    pub id: i64,
    pub address: String,
    /// Who serves its mail, such as "Gmail" or "Fastmail".
    pub provider: String,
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

    /// Every account, in the store's order.
    pub async fn accounts(&self) -> Result<Vec<Account>, FfiError> {
        let listed = self
            .run(|core| {
                Box::pin(async move { core.read(mailrs_store::accounts::list_accounts).await })
            })
            .await?;
        let accounts = listed.map_err(FfiError::failed)?;
        Ok(accounts
            .into_iter()
            .map(|account| Account {
                id: account.id,
                provider: account.provider_name().to_string(),
                address: account.email,
            })
            .collect())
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
    /// receiver.
    pub fn hosted(
        core: Rc<Core>,
        spawner: Arc<dyn Spawner>,
        listener: Arc<dyn EngineListener>,
    ) -> Arc<PenguinMail> {
        let mail = PenguinMail::new(Owner::hosted(Owned { core }, spawner), listener);
        // The unread counts' signal is a subscription of its own, so this
        // one does not take answers from the app's.
        let (listener, gone) = (Arc::clone(&mail.listener), mail.gone.clone());
        let counts: Command = Box::new(move |owned| {
            Box::pin(async move {
                let counts = std::pin::pin!(events::counts(&owned.core, &listener));
                select(counts, std::pin::pin!(gone.recv())).await;
            })
        });
        // Only a closed owner refuses, and this one is new.
        let _ = mail.owner.send(counts);
        Arc::new(mail)
    }

    /// Hands one of the engine's events to Swift's listener, from the
    /// hosting app's own reader of `core.events`.
    pub fn forward(&self, event: &ChangeEvent) {
        if let Some(event) = EngineEvent::of(event)
            && self.open()
        {
            self.listener.changed(event);
        }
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
        self.run(job).await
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

    /// Runs `job` on the owner and brings its answer back to whichever
    /// thread awaits. Every exported call goes through here. The answer
    /// is Closed when the handle closes before `job` answers, whether the
    /// job runs, waits in the owner's queue or never runs, and when the
    /// owner drops the job unanswered.
    async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        if !self.open() {
            return Err(FfiError::Closed);
        }
        let (answer, answered) = futures::channel::oneshot::channel();
        let gone = self.gone.clone();
        let command: Command = Box::new(move |owned| {
            Box::pin(async move {
                let work = job(Rc::clone(&owned.core));
                if let Either::Left((value, _)) = select(work, std::pin::pin!(gone.recv())).await {
                    let _ = answer.send(value);
                }
            })
        });
        self.owner.send(command)?;
        // The caller races `gone` too, not only the job: a host may keep a
        // command it never runs nor drops, as GLib keeps what `invoke`
        // queued after its loop quit, and `close` must end this call then.
        let gone = self.gone.clone();
        match select(answered, std::pin::pin!(gone.recv())).await {
            Either::Left((Ok(value), _)) => Ok(value),
            Either::Left((Err(_), _)) | Either::Right(_) => Err(FfiError::Closed),
        }
    }
}

impl Drop for PenguinMail {
    fn drop(&mut self) {
        self.close();
    }
}
