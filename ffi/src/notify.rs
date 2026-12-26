//! New-mail notifications for Swift: the client's flow over the owner's
//! core, with the Mac's notification center behind the `Notifier` port.
//! Rust decides which mail deserves one, with which buttons, and what a
//! click does; Swift posts, withdraws and reports the click.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_client::notify::run::{Announcer, Carry, Desk, Reads};
use mailrs_client::notify::{Button, Notice};
use mailrs_client::press::aftermath::Cause;
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, ChangeEvent, MessageMeta, Target};
use mailrs_sync::MovedFrom;

use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// A button of a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum NoticeButtonKind {
    Archive,
    MarkRead,
    Delete,
    Reply,
    CopyCode,
}

impl From<Button> for NoticeButtonKind {
    fn from(button: Button) -> Self {
        match button {
            Button::Archive => NoticeButtonKind::Archive,
            Button::MarkRead => NoticeButtonKind::MarkRead,
            Button::Delete => NoticeButtonKind::Delete,
            Button::Reply => NoticeButtonKind::Reply,
            Button::CopyCode => NoticeButtonKind::CopyCode,
        }
    }
}

impl From<NoticeButtonKind> for Button {
    fn from(kind: NoticeButtonKind) -> Self {
        match kind {
            NoticeButtonKind::Archive => Button::Archive,
            NoticeButtonKind::MarkRead => Button::MarkRead,
            NoticeButtonKind::Delete => Button::Delete,
            NoticeButtonKind::Reply => Button::Reply,
            NoticeButtonKind::CopyCode => Button::CopyCode,
        }
    }
}

/// A button with Rust's words for it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoticeButtonData {
    pub kind: NoticeButtonKind,
    pub title: String,
}

/// One notification to show.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoticeData {
    /// The token the click comes back with, and the notice is withdrawn by.
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    pub buttons: Vec<NoticeButtonData>,
}

/// What a click asks Swift to do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NoticeOutcome {
    /// Show the conversation in the main window, and read it.
    Open { key: ThreadKey },
    /// Show the conversation and reply to it.
    Reply { key: ThreadKey },
    /// Put this on the pasteboard.
    Copied { code: String },
    /// The action ran, or the mail had moved on and nothing was left to do.
    Done,
}

/// The Mac's notification center.
#[uniffi::export(with_foreign)]
pub trait Notifier: Send + Sync {
    fn post(&self, notice: NoticeData);
    fn withdraw(&self, ids: Vec<String>);
}

/// What the flow asks of the owner.
pub(crate) struct OwnDesk {
    reads: Reads,
    settings: Rc<dyn crate::owner::Preferences>,
    notifier: RefCell<Option<Arc<dyn Notifier>>>,
    owned: RefCell<Weak<Owned>>,
}

impl OwnDesk {
    pub(crate) fn new(
        core: Rc<mailrs_client::core::Core>,
        settings: Rc<dyn crate::owner::Preferences>,
    ) -> Self {
        OwnDesk {
            reads: Reads(core),
            settings,
            notifier: RefCell::default(),
            owned: RefCell::default(),
        }
    }

    pub(crate) fn bind(&self, owned: &Rc<Owned>) {
        *self.owned.borrow_mut() = Rc::downgrade(owned);
    }

    pub(crate) fn reads(&self) -> &Reads {
        &self.reads
    }
}

impl Desk for OwnDesk {
    fn on(&self) -> bool {
        self.notifier.borrow().is_some() && self.settings.settings().notifications
    }

    fn settings(&self) -> Settings {
        self.settings.settings()
    }

    fn viewed(&self) -> Vec<Target> {
        let Some(owned) = self.owned.borrow().upgrade() else {
            return Vec::new();
        };
        owned
            .open_threads()
            .iter()
            .filter(|open| open.is_viewed())
            .filter_map(|open| open.target())
            .collect()
    }

    async fn announced(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<Vec<MessageMeta>, String> {
        self.reads.announced(account_id, ids).await
    }

    async fn previews(&self, targets: Vec<Target>, length: usize) -> HashMap<String, String> {
        self.reads.previews(targets, length).await
    }

    async fn code(&self, account_id: AccountId, message_id: String) -> Option<String> {
        self.reads.code(account_id, message_id).await
    }

    async fn unread_among(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<HashSet<String>, String> {
        self.reads.unread_among(account_id, ids).await
    }

    async fn message(&self, account_id: AccountId, message_id: String) -> Option<MessageMeta> {
        self.reads.message(account_id, message_id).await
    }

    fn post(&self, token: &str, notice: &Notice) {
        let Some(notifier) = self.notifier.borrow().clone() else {
            return;
        };
        notifier.post(NoticeData {
            id: token.to_string(),
            title: notice.title.clone(),
            subtitle: Some(notice.subtitle.clone()).filter(|s| !s.is_empty()),
            body: notice.body.clone(),
            buttons: notice
                .buttons
                .iter()
                .map(|button| NoticeButtonData {
                    kind: (*button).into(),
                    title: button.label(),
                })
                .collect(),
        });
    }

    fn withdraw(&self, token: &str) {
        if let Some(notifier) = self.notifier.borrow().clone() {
            notifier.withdraw(vec![token.to_string()]);
        }
    }
}

pub(crate) type Flow = Announcer<OwnDesk>;

impl Owned {
    /// Hears what the engine says about mail: new mail is announced after
    /// the local rules ran over it, and a thread that changed settles the
    /// notifications that wait on it.
    pub(crate) fn notices_hear(self: &Rc<Self>, event: &ChangeEvent) {
        let this = Rc::clone(self);
        match event {
            ChangeEvent::NewMail {
                account_id,
                message_ids,
            } => {
                let (account_id, ids) = (*account_id, message_ids.clone());
                self.tasks.spawner().spawn(Box::pin(async move {
                    this.announce_after_rules(account_id, ids).await;
                }));
            }
            ChangeEvent::ThreadsChanged {
                account_id,
                thread_ids,
            } => {
                let (account_id, thread_ids) = (*account_id, thread_ids.clone());
                self.tasks.spawner().spawn(Box::pin(async move {
                    this.flow.settle(account_id, &thread_ids).await;
                }));
            }
            _ => {}
        }
    }

    /// Runs local rules over new mail before it is announced and handed to
    /// the message actions, so mail a rule files away reaches neither and
    /// mail it marks read raises no notification. An account whose rules
    /// run on the server announces at once.
    pub(crate) async fn announce_after_rules(&self, account_id: AccountId, ids: Vec<String>) {
        if !self.core.rules_here(account_id) {
            self.new_mail.arrived(account_id, ids.clone());
            return self.flow.announce(account_id, ids).await;
        }
        if let Err(err) = self.core.run_rules(account_id).await {
            tracing::warn!(account = account_id, %err, "local rules did not run");
        }
        match self.flow.desk().reads().announced(account_id, ids).await {
            Ok(found) => {
                self.new_mail.found(account_id, &found);
                self.flow.announce_found(account_id, found).await
            }
            Err(err) => {
                tracing::warn!(account = account_id, %err, "could not read the mail behind a notification")
            }
        }
    }

    /// Posts one notification for each of `newest`, the mail whose Remind
    /// Me came due.
    pub(crate) fn announce_reminders(&self, newest: Vec<MessageMeta>) {
        let desk = self.flow.desk();
        if !desk.on() {
            return;
        }
        let settings = desk.settings();
        for message in newest {
            self.flow.post(vec![message], &settings, &HashSet::new());
        }
    }

    pub(crate) fn set_notifier(&self, notifier: Arc<dyn Notifier>) {
        *self.flow.desk().notifier.borrow_mut() = Some(notifier);
    }

    async fn chosen(&self, token: String, button: Option<NoticeButtonKind>) -> NoticeOutcome {
        let key = button.map_or("default", |kind| Button::from(kind).key());
        let Some(request) = self.flow.request(&format!("{token}/{key}")) else {
            return NoticeOutcome::Done;
        };
        let thread = |target: Target| ThreadKey {
            account: target.account_id,
            thread_id: target.thread_id,
            message_id: None,
        };
        match self.flow.carry(request).await {
            Carry::Open(target) => NoticeOutcome::Open {
                key: thread(target),
            },
            Carry::Reply(target) => NoticeOutcome::Reply {
                key: thread(target),
            },
            Carry::Copy(code) => NoticeOutcome::Copied { code },
            Carry::Act(target, action) => {
                let history = mailrs_sync::History::Record;
                let outcome = self
                    .core
                    .act(
                        vec![target],
                        action.clone(),
                        history,
                        MovedFrom::nowhere(),
                    )
                    .await;
                // The keyboard's Undo reaches this change first.
                self.undos.passed_by(&outcome);
                crate::actions::after_mail(
                    self,
                    &self.listener,
                    Cause::Did(&action, history),
                    &outcome,
                );
                if let Some(error) = outcome.first_error() {
                    tracing::warn!(error, "a notification's button failed");
                }
                NoticeOutcome::Done
            }
            Carry::Nothing => NoticeOutcome::Done,
        }
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Gives the notification center. New mail is announced through it
    /// from now on, if the settings say so.
    pub async fn set_notifier(&self, notifier: Arc<dyn Notifier>) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move { owned.set_notifier(notifier) })
        })
        .await
    }

    /// What a pick on the notification `id` asks Swift to do: `None` for
    /// the notification itself, or the button chosen.
    pub async fn notification_chosen(
        &self,
        id: String,
        button: Option<NoticeButtonKind>,
    ) -> Result<NoticeOutcome, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, NoticeOutcome> {
            Box::pin(async move { owned.chosen(id, button).await })
        })
        .await
    }
}

#[cfg(feature = "fake")]
impl PenguinMail {
    /// Hands the owner an engine event as the engine would, for the tests
    /// that have no server to deliver mail.
    pub async fn hear_for_tests(&self, event: ChangeEvent) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move { owned.notices_hear(&event) })
        })
        .await
    }
}
