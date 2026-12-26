//! Switch to JMAP for Swift: what the switch changes and keeps, the sign-in
//! it asks for, and the switch itself. The words come from
//! `mailrs_client::offered` and `add_account`; the work is
//! `Core::switch_to_jmap` and `Core::switch_grant`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::add_account::{self, Address, JmapProposal};
use mailrs_client::offered::{self, SwitchAsked, SwitchRow};
use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::switch::{SwitchSignIn, SwitchTo};

use crate::events::EngineEvent;
use crate::owner::Owned;
use crate::setup::LinkData;
use crate::{FfiError, PenguinMail};

/// What an open switch asks Swift.
#[uniffi::export(with_foreign)]
pub trait SwitchSink: Send + Sync {
    /// Swift opens this page in the browser: the server's own sign-in.
    fn open_url(&self, url: String);
}

/// Lets this crate's tests hold a switch's answer back until the sheet
/// has closed.
#[cfg(feature = "fake")]
pub trait SwitchHold: Send + Sync {
    /// Awaited once the switch ended and before its answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn SwitchHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_SWITCH: AtomicU64 = AtomicU64::new(0);

/// One row of what the switch changes or keeps. `icon` names a symbol of
/// the app's icon set, which the host draws as it sees fit.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SwitchRowData {
    pub icon: String,
    pub title: String,
    pub subtitle: String,
}

impl From<SwitchRow> for SwitchRowData {
    fn from(row: SwitchRow) -> SwitchRowData {
        SwitchRowData {
            icon: row.icon.to_string(),
            title: row.title,
            subtitle: row.subtitle,
        }
    }
}

/// The provider's advice on making a token, with the page that explains it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SwitchHelp {
    pub heading: String,
    pub body: String,
    pub link: Option<LinkData>,
}

/// What the Switch to JMAP sheet shows before anything is typed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SwitchOffer {
    pub changes: Vec<SwitchRowData>,
    pub stays: Vec<SwitchRowData>,
    /// "API Token" or "Password", the secret field's title.
    pub secret_title: String,
    /// "Sent to {host} and nowhere else."
    pub sent_to: String,
    /// The field takes a token rather than a password.
    pub token: bool,
    pub help: Option<SwitchHelp>,
    /// The line under Sign In With Browser, once the server offers it.
    pub browser_line: String,
    /// What the wait for the browser says.
    pub waiting_line: String,
}

/// How a switch ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SwitchResult {
    /// The account uses JMAP now. `line` is the window's toast and
    /// `rules_off` the rules the switch turned off.
    Switched {
        account: i64,
        line: String,
        rules_off: u32,
    },
    /// It did not go through. `again` says another try may work.
    Failed { line: String, again: bool },
    /// The person canceled the wait, or the sheet is gone.
    Nothing,
}

/// A Switch to JMAP sheet, as the owner keeps it.
pub(crate) struct OpenSwitch {
    account: Account,
    proposal: JmapProposal,
    token: bool,
    calendars: bool,
    sink: Arc<dyn SwitchSink>,
    /// The sheet closed: no answer is wanted.
    closed: Cell<bool>,
    /// The server takes a sign-in on its own page, which the failure's
    /// words then suggest.
    browser_offered: Cell<bool>,
    /// Ends the wait for the browser when it sends or drops.
    cancel: RefCell<Option<async_channel::Sender<()>>>,
    url: RefCell<Option<String>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

impl OpenSwitch {
    fn cancel_browser(&self) {
        if let Some(stop) = self.cancel.borrow_mut().take() {
            let _ = stop.try_send(());
        }
    }

    pub(crate) fn close(&self) {
        self.closed.set(true);
        self.cancel_browser();
    }

    fn asked(&self) -> SwitchAsked<'_> {
        SwitchAsked {
            provider: &self.proposal.provider_name,
            address: &self.account.email,
            token: self.token,
            browser: self.browser_offered.get(),
        }
    }

    fn short_provider(&self) -> String {
        add_account::post::short_name(&self.proposal.provider_name)
    }
}

/// A Switch to JMAP sheet Swift has open. Dropping it closes the sheet.
#[derive(uniffi::Object)]
pub struct SwitchHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens Switch to JMAP for `account`, or nothing when no look found a
    /// JMAP session for it.
    pub async fn open_switch(
        self: Arc<Self>,
        account: i64,
        sink: Arc<dyn SwitchSink>,
    ) -> Result<Option<Arc<SwitchHandle>>, FfiError> {
        self.open_switch_with(account, sink, None).await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_switch`], with `hold` deciding when an answer
    /// reaches the sheet, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_switch_holding(
        self: Arc<Self>,
        account: i64,
        sink: Arc<dyn SwitchSink>,
        hold: Arc<dyn SwitchHold>,
    ) -> Result<Option<Arc<SwitchHandle>>, FfiError> {
        self.open_switch_with(account, sink, Some(hold)).await
    }

    async fn open_switch_with(
        self: Arc<Self>,
        account: i64,
        sink: Arc<dyn SwitchSink>,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<SwitchHandle>>, FfiError> {
        let key = NEXT_SWITCH.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let Some(found) = find(&owned, account).await else {
                        return false;
                    };
                    let Some(offer) = owned.core.offer_of(&found) else {
                        return false;
                    };
                    let Some(address) = Address::parse(&found.email) else {
                        return false;
                    };
                    let proposal = add_account::jmap_proposal(offer, None, &address);
                    let token = add_account::token_only(&proposal);
                    // The calendar line shows when the account's calendars
                    // sign in with the password a token replaces for mail.
                    let calendars = owned
                        .core
                        .read(move |c| mailrs_store::services::load(c, account))
                        .await
                        .is_ok_and(|found| {
                            found.iter().any(|f| {
                                f.confirmed && f.kind == mailrs_store::services::ServiceKind::CalDav
                            })
                        });
                    let open = Rc::new(OpenSwitch {
                        account: found,
                        proposal,
                        token,
                        calendars,
                        sink,
                        closed: Cell::new(false),
                        browser_offered: Cell::new(false),
                        cancel: RefCell::default(),
                        url: RefCell::default(),
                        #[cfg(feature = "fake")]
                        hold,
                    });
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.switches.borrow_mut().insert(key, open);
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(SwitchHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl SwitchHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[uniffi::export]
impl SwitchHandle {
    /// What the sheet shows before anything is typed.
    pub async fn offer(&self) -> Result<SwitchOffer, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<SwitchOffer>> {
                    Box::pin(async move {
                        let open = owned.switches.borrow().get(&key).cloned()?;
                        let rows = offered::switch_rows(&open.account, open.calendars, open.token);
                        let help = add_account::jmap_hint(&open.proposal, open.token).map(
                            |(heading, body, link)| SwitchHelp {
                                heading,
                                body,
                                link: link.map(Into::into),
                            },
                        );
                        Some(SwitchOffer {
                            changes: rows.changes.into_iter().map(Into::into).collect(),
                            stays: rows.stays.into_iter().map(Into::into).collect(),
                            secret_title: add_account::jmap_secret_title(open.token),
                            sent_to: fill(
                                &gettext("Sent to {host} and nowhere else."),
                                &[("host", &add_account::host_of(&open.proposal.session_url))],
                            ),
                            token: open.token,
                            help,
                            browser_line: add_account::browser_line(&open.proposal),
                            waiting_line: fill(
                                &gettext("Finish signing in on {provider}'s page in your browser."),
                                &[("provider", &open.short_provider())],
                            ),
                        })
                    })
                },
            )
            .await?
            .ok_or(FfiError::Closed)
    }

    /// Whether the server takes a sign-in on its own page. The failure's
    /// words suggest it from then on.
    pub async fn browser_available(&self) -> Result<bool, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let Some(open) = owned.switches.borrow().get(&key).cloned() else {
                        return false;
                    };
                    let ready = owned
                        .core
                        .jmap_browser_ready(add_account::jmap_browser(&open.proposal))
                        .await;
                    open.browser_offered.set(ready);
                    ready
                })
            })
            .await
    }

    /// Switches with the password or the token the person typed.
    pub async fn switch_with(&self, secret: String) -> Result<SwitchResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, SwitchResult> {
                Box::pin(async move {
                    let Some(open) = owned.switches.borrow().get(&key).cloned() else {
                        return SwitchResult::Nothing;
                    };
                    let to = SwitchTo {
                        session_url: open.proposal.session_url.clone(),
                        token: open.token,
                        user: open.account.email.clone(),
                        secret,
                    };
                    run_switch(&owned, &open, SwitchSignIn::Typed(to)).await
                })
            })
            .await
    }

    /// Signs in on the server's own page, then switches with the grant it
    /// gave. The page to open goes to the sink; this answers when the
    /// switch ends or the wait does.
    pub async fn sign_in_with_browser(&self) -> Result<SwitchResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, SwitchResult> {
                Box::pin(async move {
                    let Some(open) = owned.switches.borrow().get(&key).cloned() else {
                        return SwitchResult::Nothing;
                    };
                    if open.cancel.borrow().is_some() {
                        return SwitchResult::Nothing;
                    }
                    let (urls, hearing) = async_channel::unbounded();
                    let (stop, canceled) = async_channel::bounded(1);
                    open.cancel.replace(Some(stop));
                    open.url.replace(None);
                    let offer = add_account::jmap_browser(&open.proposal);
                    let waiting =
                        owned
                            .core
                            .switch_grant(offer, open.account.email.clone(), urls, canceled);
                    let forwarding = async {
                        while let Ok(url) = hearing.recv().await {
                            open.url.replace(Some(url.clone()));
                            open.sink.open_url(url);
                        }
                    };
                    let (granted, ()) = futures::join!(waiting, forwarding);
                    open.cancel.replace(None);
                    open.url.replace(None);
                    match granted {
                        Ok(grant) => {
                            let session_url = open.proposal.session_url.clone();
                            run_switch(&owned, &open, SwitchSignIn::Browser { session_url, grant })
                                .await
                        }
                        Err(err) => {
                            let failed =
                                offered::switch_browser_failure(&err, &open.short_provider());
                            answer(
                                &open,
                                failed
                                    .map(|failed| SwitchResult::Failed {
                                        line: failed.line,
                                        again: failed.again,
                                    })
                                    .unwrap_or(SwitchResult::Nothing),
                            )
                            .await
                        }
                    }
                })
            })
            .await
    }

    /// Stops waiting for the browser. The sheet goes back to its field.
    pub fn cancel_browser(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(open) = owned.switches.borrow().get(&key) {
                    open.cancel_browser();
                }
            });
        }
    }

    /// The page the browser was sent to, for Open Page Again.
    pub async fn page_url(&self) -> Result<Option<String>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move {
                    let open = owned.switches.borrow().get(&key).cloned()?;
                    open.url.borrow().clone()
                })
            })
            .await
    }

    /// Closes the sheet: no answer is wanted, and a wait for the browser
    /// ends. Dropping the handle does the same.
    pub fn close(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(open) = owned.switches.borrow_mut().remove(&key) {
                    open.close();
                }
            });
        }
    }
}

impl Drop for SwitchHandle {
    fn drop(&mut self) {
        self.close();
    }
}

async fn find(owned: &Rc<Owned>, id: i64) -> Option<Account> {
    owned
        .core
        .read(move |c| mailrs_store::accounts::account(c, id))
        .await
        .ok()
        .flatten()
}

/// Runs the switch and words its end. An account that switched stays
/// switched whatever the sheet does; only the words are dropped.
async fn run_switch(owned: &Rc<Owned>, open: &Rc<OpenSwitch>, how: SwitchSignIn) -> SwitchResult {
    let ended = owned.core.switch_to_jmap(open.account.clone(), how).await;
    if ended.is_ok() {
        owned.accounts_changed();
        owned.listener.changed(EngineEvent::AccountsChanged);
    }
    let result = match ended {
        Ok(switched) => SwitchResult::Switched {
            account: switched.account.id,
            line: offered::switched_line(&switched.account.email, switched.rules_off),
            rules_off: u32::try_from(switched.rules_off).unwrap_or(u32::MAX),
        },
        Err(err) => {
            let failed = offered::switch_failure(&err, &open.asked());
            SwitchResult::Failed {
                line: failed.line,
                again: failed.again,
            }
        }
    };
    answer(open, result).await
}

/// `result`, unless the sheet went away while the switch ran.
async fn answer(open: &Rc<OpenSwitch>, result: SwitchResult) -> SwitchResult {
    #[cfg(feature = "fake")]
    if let Some(held) = open.hold.as_ref().and_then(|hold| hold.answering()) {
        held.await;
    }
    match open.closed.get() {
        true => SwitchResult::Nothing,
        false => result,
    }
}
