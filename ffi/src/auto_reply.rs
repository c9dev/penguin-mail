//! Automatic Reply for Swift: the form an account's server keeps, and the
//! save. The work and the words are `mailrs_client::auto_reply`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::auto_reply::{self, Loaded, ReplyForm, Saved, Typed};
use mailrs_domain::MailRoute;

use crate::{FfiError, PenguinMail};

/// Lets this crate's tests hold the answer back until the sheet closed.
#[cfg(feature = "fake")]
pub trait AutoReplyHold: Send + Sync {
    /// Awaited once the work is done and before the answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn AutoReplyHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_REPLY: AtomicU64 = AtomicU64::new(0);

pub(crate) struct OpenReply {
    account: i64,
    closed: Cell<bool>,
    form: RefCell<Option<ReplyForm>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// The form's fields as the sheet shows them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AutoReplyFields {
    pub enabled: bool,
    pub away_line: String,
    pub dated: bool,
    /// "YYYY-MM-DD".
    pub first: String,
    pub last: String,
    pub subject: String,
    pub body: String,
    pub contacts_only: bool,
    pub shows_subject: bool,
    pub shows_contacts_only: bool,
    pub message_note: Option<String>,
    pub placeholder: String,
}

/// What the sheet shows when it opens.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AutoReplyLoad {
    Elsewhere {
        line: String,
        url: String,
        label: String,
    },
    NotSyncing {
        line: String,
    },
    NeedsPermission {
        heading: String,
        body: String,
    },
    Problem {
        heading: String,
        line: String,
    },
    Form {
        fields: AutoReplyFields,
    },
    Nothing,
}

/// What the person typed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AutoReplyInput {
    pub enabled: bool,
    pub dated: bool,
    pub first: String,
    pub last: String,
    pub subject: String,
    pub body: String,
    pub contacts_only: bool,
}

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AutoReplySaved {
    Done {
        line: String,
    },
    NeedsPermission {
        line: String,
    },
    Failed {
        line: String,
    },
    /// The sheet is gone, or nothing was loaded to save over.
    Nothing,
}

/// An Automatic Reply sheet Swift has open. Dropping it closes the sheet.
#[derive(uniffi::Object)]
pub struct AutoReplyHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

fn fields(form: &ReplyForm) -> AutoReplyFields {
    AutoReplyFields {
        enabled: form.enabled,
        away_line: form.away_line.clone(),
        dated: form.dated,
        first: form.first.clone(),
        last: form.last.clone(),
        subject: form.subject.clone(),
        body: form.body.clone(),
        contacts_only: form.contacts_only,
        shows_subject: form.shows_subject,
        shows_contacts_only: form.shows_contacts_only,
        message_note: form.message_note.clone(),
        placeholder: form.placeholder.clone(),
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Opens Automatic Reply for `account`, or nothing when the account
    /// is gone or has no mail.
    pub async fn open_auto_reply(
        self: Arc<Self>,
        account: i64,
    ) -> Result<Option<Arc<AutoReplyHandle>>, FfiError> {
        self.open_auto_reply_with(account, None).await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_auto_reply`], with `hold` deciding when the
    /// answer leaves the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_auto_reply_holding(
        self: Arc<Self>,
        account: i64,
        hold: Arc<dyn AutoReplyHold>,
    ) -> Result<Option<Arc<AutoReplyHandle>>, FfiError> {
        self.open_auto_reply_with(account, Some(hold)).await
    }

    async fn open_auto_reply_with(
        self: Arc<Self>,
        account: i64,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<AutoReplyHandle>>, FfiError> {
        let key = NEXT_REPLY.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten();
                    if !found.is_some_and(|a| a.provider.serves_mail()) {
                        return false;
                    }
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.auto_replies.borrow_mut().insert(
                        key,
                        Rc::new(OpenReply {
                            account,
                            closed: Cell::new(false),
                            form: RefCell::default(),
                            #[cfg(feature = "fake")]
                            hold,
                        }),
                    );
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(AutoReplyHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl AutoReplyHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[uniffi::export]
impl AutoReplyHandle {
    /// Asks the account's server for its reply.
    pub async fn load(&self) -> Result<AutoReplyLoad, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, AutoReplyLoad> {
                Box::pin(async move {
                    let Some(open) = owned.auto_replies.borrow().get(&key).cloned() else {
                        return AutoReplyLoad::Nothing;
                    };
                    let Some(account) = owned
                        .core
                        .read({
                            let id = open.account;
                            move |c| mailrs_store::accounts::account(c, id)
                        })
                        .await
                        .ok()
                        .flatten()
                    else {
                        return AutoReplyLoad::Nothing;
                    };
                    let route: Option<MailRoute> = owned
                        .core
                        .read(mailrs_client::account_status::read_facts)
                        .await
                        .ok()
                        .and_then(|facts| facts.google.get(&account.id).map(|s| s.route()));
                    let loaded = auto_reply::load(&owned.core, &account, route).await;
                    let answer = match loaded {
                        Loaded::Elsewhere { line, link, label } => AutoReplyLoad::Elsewhere {
                            line,
                            url: link.to_string(),
                            label,
                        },
                        Loaded::NotSyncing(line) => AutoReplyLoad::NotSyncing { line },
                        Loaded::NeedsPermission { heading, body } => {
                            AutoReplyLoad::NeedsPermission { heading, body }
                        }
                        Loaded::Problem { heading, line } => {
                            AutoReplyLoad::Problem { heading, line }
                        }
                        Loaded::Form(form) => {
                            let shown = fields(&form);
                            open.form.replace(Some(*form));
                            AutoReplyLoad::Form { fields: shown }
                        }
                    };
                    held(&open).await;
                    if open.closed.get() {
                        AutoReplyLoad::Nothing
                    } else {
                        answer
                    }
                })
            })
            .await
    }

    /// Stores what was typed. A save made before `close` still reaches the
    /// server; only its answer is dropped.
    pub async fn save(&self, typed: AutoReplyInput) -> Result<AutoReplySaved, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, AutoReplySaved> {
                Box::pin(async move {
                    let Some(open) = owned.auto_replies.borrow().get(&key).cloned() else {
                        return AutoReplySaved::Nothing;
                    };
                    let Some(form) = open.form.borrow().clone() else {
                        return AutoReplySaved::Nothing;
                    };
                    let Some(account) = owned
                        .core
                        .read({
                            let id = open.account;
                            move |c| mailrs_store::accounts::account(c, id)
                        })
                        .await
                        .ok()
                        .flatten()
                    else {
                        return AutoReplySaved::Nothing;
                    };
                    let wanted = auto_reply::reply(
                        &form,
                        &Typed {
                            enabled: typed.enabled,
                            dated: typed.dated,
                            first: typed.first,
                            last: typed.last,
                            subject: typed.subject,
                            body: typed.body,
                            contacts_only: typed.contacts_only,
                        },
                    );
                    let answer = match auto_reply::save(&owned.core, &account, wanted).await {
                        Saved::Done(line) => AutoReplySaved::Done { line },
                        Saved::NeedsPermission(line) => AutoReplySaved::NeedsPermission { line },
                        Saved::Failed(line) => AutoReplySaved::Failed { line },
                    };
                    held(&open).await;
                    if open.closed.get() {
                        AutoReplySaved::Nothing
                    } else {
                        answer
                    }
                })
            })
            .await
    }

    /// Closes the sheet: the answers still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.auto_replies.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for AutoReplyHandle {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(feature = "fake")]
async fn held(open: &OpenReply) {
    if let Some(hold) = &open.hold
        && let Some(wait) = hold.answering()
    {
        wait.await;
    }
}

#[cfg(not(feature = "fake"))]
async fn held(_open: &OpenReply) {}
