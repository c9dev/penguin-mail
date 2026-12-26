//! Add Shared Mailbox for Swift: signs in with Microsoft for an owner
//! account and attaches the mailbox the person names. The run is
//! `mailrs_client::add_account::shared`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::add_account::shared;
use mailrs_domain::{Account, Provider};

use crate::events::EngineEvent;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// What an open sheet asks Swift.
#[uniffi::export(with_foreign)]
pub trait SharedSink: Send + Sync {
    /// Swift opens this page in the browser: Microsoft's sign-in.
    fn open_url(&self, url: String);

    /// What the sheet says now, in place: the wait for the browser, then
    /// the check of the access.
    fn status(&self, line: String);
}

/// Lets this crate's tests hold the answer back until the sheet closed.
#[cfg(feature = "fake")]
pub trait SharedHold: Send + Sync {
    /// Awaited once the run ended and before its answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn SharedHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_SHARED: AtomicU64 = AtomicU64::new(0);

/// How adding the mailbox ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SharedResult {
    /// The mailbox is added and syncing.
    Added { account: i64 },
    /// It did not go through, in words for the sheet.
    Failed { line: String },
    /// The sheet is gone, or the person canceled the wait.
    Nothing,
}

pub(crate) struct OpenShared {
    owner: Account,
    sink: Arc<dyn SharedSink>,
    closed: Cell<bool>,
    /// Ends the wait for the browser.
    cancel: RefCell<Option<async_channel::Sender<()>>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

impl OpenShared {
    pub(crate) fn close(&self) {
        self.closed.set(true);
        if let Some(stop) = self.cancel.borrow_mut().take() {
            let _ = stop.try_send(());
        }
    }
}

/// An Add Shared Mailbox sheet Swift has open. Dropping it closes the sheet.
#[derive(uniffi::Object)]
pub struct SharedHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens Add Shared Mailbox for the Microsoft account `owner`, or
    /// nothing when it is not one.
    pub async fn open_shared_mailbox(
        self: Arc<Self>,
        owner: i64,
        sink: Arc<dyn SharedSink>,
    ) -> Result<Option<Arc<SharedHandle>>, FfiError> {
        self.open_shared_with(owner, sink, None).await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_shared_mailbox`], with `hold` deciding when the
    /// answer reaches the sheet, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_shared_mailbox_holding(
        self: Arc<Self>,
        owner: i64,
        sink: Arc<dyn SharedSink>,
        hold: Arc<dyn SharedHold>,
    ) -> Result<Option<Arc<SharedHandle>>, FfiError> {
        self.open_shared_with(owner, sink, Some(hold)).await
    }

    async fn open_shared_with(
        self: Arc<Self>,
        owner: i64,
        sink: Arc<dyn SharedSink>,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<SharedHandle>>, FfiError> {
        let key = NEXT_SHARED.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, owner))
                        .await
                        .ok()
                        .flatten();
                    let Some(found) = found.filter(|a| a.provider == Provider::Microsoft) else {
                        return false;
                    };
                    let open = Rc::new(OpenShared {
                        owner: found,
                        sink,
                        closed: Cell::new(false),
                        cancel: RefCell::default(),
                        #[cfg(feature = "fake")]
                        hold,
                    });
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.shared.borrow_mut().insert(key, open);
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(SharedHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl SharedHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[uniffi::export]
impl SharedHandle {
    /// What the sheet says before anything is typed, naming the owner.
    pub async fn description(&self) -> Result<String, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move {
                    let open = owned.shared.borrow().get(&key).cloned()?;
                    Some(shared::description(&open.owner.email))
                })
            })
            .await?
            .ok_or(FfiError::Closed)
    }

    /// Signs in with Microsoft, then attaches the mailbox `typed` names.
    /// The sink hears the page to open and the lines to show; this
    /// answers when the run ends.
    pub async fn add(&self, typed: String) -> Result<SharedResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, SharedResult> {
                Box::pin(async move {
                    let Some(open) = owned.shared.borrow().get(&key).cloned() else {
                        return SharedResult::Nothing;
                    };
                    if open.cancel.borrow().is_some() {
                        return SharedResult::Nothing;
                    }
                    let (urls, hearing) = async_channel::unbounded();
                    let (stop, cancel) = async_channel::bounded(1);
                    open.cancel.replace(Some(stop));
                    let running = shared::add(
                        &owned.core,
                        &open.owner,
                        &typed,
                        urls,
                        cancel,
                        |line| {
                            if !open.closed.get() {
                                open.sink.status(line);
                            }
                        },
                        || !open.closed.get(),
                    );
                    let forwarding = async {
                        while let Ok(url) = hearing.recv().await {
                            open.sink.open_url(url);
                        }
                    };
                    let (ended, ()) = futures::join!(running, forwarding);
                    open.cancel.replace(None);
                    answer(&owned, &open, ended).await
                })
            })
            .await
    }

    /// Stops waiting for the browser. The sheet goes back to its field.
    pub fn cancel(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(open) = owned.shared.borrow().get(&key)
                    && let Some(stop) = open.cancel.borrow_mut().take()
                {
                    let _ = stop.try_send(());
                }
            });
        }
    }

    /// Closes the sheet: no answer is wanted, and the wait for the browser
    /// ends. Dropping the handle does the same.
    pub fn close(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(open) = owned.shared.borrow_mut().remove(&key) {
                    open.close();
                }
            });
        }
    }
}

impl Drop for SharedHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// The run's end as the sheet hears it. A mailbox that was added stays
/// added whatever the sheet does; only the words are dropped.
async fn answer(
    owned: &Rc<Owned>,
    open: &Rc<OpenShared>,
    ended: anyhow::Result<Account>,
) -> SharedResult {
    if ended.is_ok() {
        owned.accounts_changed();
        owned.listener.changed(EngineEvent::AccountsChanged);
    }
    #[cfg(feature = "fake")]
    if let Some(held) = open.hold.as_ref().and_then(|hold| hold.answering()) {
        held.await;
    }
    if open.closed.get() {
        return SharedResult::Nothing;
    }
    match ended {
        Ok(account) => SharedResult::Added {
            account: account.id,
        },
        // A wait the person canceled says nothing.
        Err(err) if is_canceled(&err) => SharedResult::Nothing,
        Err(err) => SharedResult::Failed {
            line: err.to_string(),
        },
    }
}

fn is_canceled(err: &anyhow::Error) -> bool {
    err.to_string() == mailrs_domain::translate::gettext("Canceled.")
}
