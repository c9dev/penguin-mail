//! The open conversation, as Swift shows it: `client`'s thread run, with
//! this crate's adapters of its two ports in [`ports`].
//!
//! Each conversation Swift opens is a [`ThreadHandle`]. Its run, its
//! ports and the thread it shows live on the owner's thread, and the
//! handle reaches them through the same path as every other call, as a
//! thread list's does. The [`ThreadSink`] is called on the owner's thread.
//!
//! The page is `OpenThread::page`'s: the whole document, or the articles
//! that changed. An answer for a thread that left the screen never
//! reaches the sink: the run asks for everything after the first read
//! through its `Wanted`, which drops an answer once the thread it was
//! asked for is no longer the one shown, and the first read through the
//! loading ticket, which a later `show` makes stale.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::channel::oneshot;
use mailrs_client::inline::{Address, Served};
use mailrs_client::open_thread::run::{Fetched, InlinePictures, ThreadRun};
use mailrs_client::open_thread::{BodyState, Cleaned, ImagesAsked, OpenThread, Page, Unsent};
use mailrs_client::press::aftermath::Flag;
use mailrs_client::render::Theme;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{ChangeEvent, FlagColor, MessageMeta, Target, ThreadSummary};

use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

mod booking;
mod cards;
mod engines;
mod files;
mod invitation;
mod lists;
mod loose;
mod ports;
mod reading;

pub use booking::{CardAnswer, PassLegData};
pub use cards::{FindWordsData, NeverTranslateData, NeverTranslated, TranslationCardData};
pub use engines::{SealData, SealTone};
pub use files::{PreviewData, SavedAll, Scaler};
pub(crate) use invitation::answer_of;
pub use invitation::{
    AddTargetData, ApiOffData, CalendarButtonKind, DayStripData, GuestRowData, GuestsData,
    InvitationAnswerData, InvitationAnswerKind, InvitationAnswerOutcome, InvitationCardData,
    JoinData, NewsData, NewsTone, ProposalData, StripBlockData, StripHourData,
};
pub(crate) use lists::permission_ask_for;
pub use lists::{
    BlockOutcome, PermissionAskData, RequestData, UnsubscribeLineData, UnsubscribeStep,
};
use ports::Ports;
pub use reading::{RememberData, SourceData};

/// Where a page with no address of its own loads from: nowhere, so it
/// reaches no file on this computer. The GTK app's views load theirs
/// the same way.
const BASE_URL: &str = "about:blank";

/// Whether the page is drawn light or dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ThemeKind {
    Light,
    Dark,
}

impl ThemeKind {
    /// The page's palette, with libadwaita's default accent, which the
    /// page's own colours are drawn around.
    fn theme(self) -> Theme {
        let dark = self == ThemeKind::Dark;
        Theme {
            dark,
            colors: None,
            accent: "#3584e4".into(),
            accent_text: if dark { "#81d0ff" } else { "#0461be" }.into(),
            // The assistant is not beside a native conversation yet.
            summarize: false,
            font: String::new(),
        }
    }
}

/// One message's article, whole, to put in place of the one with the
/// same message id.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ArticlePatch {
    pub message_id: String,
    pub html: String,
}

/// The offer to load the remote pictures the page blocks, and what it
/// asks about. Swift hands it back to [`ThreadHandle::load_images`], which
/// loads nothing unless the thread shown is still the one, with the same
/// senders, messages and decrypted messages, that the person was asked
/// about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImageOffer {
    pub thread: ThreadKey,
    /// Every sender of the thread, in lower case. With more than one,
    /// Swift asks before loading, as the GTK window does: "Load Images
    /// from Multiple Senders?", naming them, since each may learn when the
    /// mail was opened.
    pub senders: Vec<String>,
    pub messages: Vec<String>,
    /// The messages that arrived encrypted and are open now.
    pub decrypted: Vec<String>,
}

impl From<ImagesAsked> for ImageOffer {
    fn from(asked: ImagesAsked) -> ImageOffer {
        ImageOffer {
            thread: ThreadKey {
                account: asked.target.account_id,
                thread_id: asked.target.thread_id,
                message_id: asked.target.message_id,
            },
            senders: asked.senders,
            messages: asked.messages,
            decrypted: asked.decrypted,
        }
    }
}

impl From<ImageOffer> for ImagesAsked {
    fn from(offer: ImageOffer) -> ImagesAsked {
        ImagesAsked {
            target: Target {
                account_id: offer.thread.account,
                thread_id: offer.thread.thread_id,
                message_id: offer.thread.message_id,
            },
            senders: offer.senders,
            messages: offer.messages,
            decrypted: offer.decrypted,
        }
    }
}

/// A picture a body names by `cid:`, for the page's request.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct InlinePicture {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// A file a message carries and the page lists under it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentRow {
    /// `{message_id}/{index}`, as the page's own links name it, for
    /// [`ThreadHandle::save_attachment`].
    pub id: String,
    pub message_id: String,
    pub filename: String,
    pub mime_type: String,
    /// In bytes.
    pub size: i64,
}

/// Where a conversation goes. Swift implements it; every call comes on
/// the owner's thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait ThreadSink: Send + Sync {
    /// Load this document in place of whatever is there, from `base_url`.
    ///
    /// The web view that shows it keeps the rules of the GTK app's macOS
    /// view (`app/src/web/macos`): the page's own JavaScript is off, every
    /// navigation is intercepted and none is followed, `mailrs:` links
    /// go to the app, which acts on `mailrs:toggle/{id}` and
    /// `mailrs:attachment/{id}/{index}` and ignores the others for now,
    /// and the `mailrs-cid:` scheme is answered
    /// through [`ThreadHandle::inline_picture`]. The page's policy blocks
    /// everything else it does not allow itself. `images_allowed` says
    /// the person or the settings let remote pictures in for this page;
    /// the web view blocks remote loads unless it is set.
    fn whole(&self, html: String, base_url: String, images_allowed: bool);
    /// Put each article in place of the one with its message id, on the
    /// latest whole page once it is parsed. A page that cannot take them
    /// asks for the whole page again with [`ThreadHandle::redraw`].
    fn patch(&self, articles: Vec<ArticlePatch>);
    /// The files the messages on screen list, oldest message first.
    fn attachments(&self, items: Vec<AttachmentRow>);
    /// The offer to load the remote pictures the page blocks, or None
    /// when there is nothing to offer. With more than one sender in
    /// [`ImageOffer::senders`], Swift asks before it loads.
    fn offer_images(&self, offer: Option<ImageOffer>);
    /// Something to say at the bottom of the window.
    fn toast(&self, text: String);
    /// The offer to remember the newest sender's pictures, made after the
    /// thread's were loaded for this once. None takes it back.
    fn offer_remember(&self, offer: Option<RememberData>);
    /// The invitation card above the message, or None to take it away.
    fn invitation(&self, card: Option<InvitationCardData>);
    /// What the engine said about the newest checked message, or None for
    /// a thread no engine read.
    fn seal(&self, seal: Option<SealData>);
    /// The translation card above the message, or None to take it away.
    fn translation(&self, card: Option<TranslationCardData>);
    /// Whether the band above the message offers to leave its mailing
    /// list.
    fn list_band(&self, offered: bool);
    /// The conversation left: show nothing.
    fn cleared(&self);
}

/// Lets this crate's tests make the thread run's answers arrive when
/// they say.
#[cfg(feature = "fake")]
pub trait ThreadHold: Send + Sync {
    /// Awaited after the core answered the bodies of `message_ids` and
    /// before the run hears them.
    fn bodies(&self, message_ids: Vec<String>) -> Option<futures::future::BoxFuture<'static, ()>>;
    /// Awaited in place of waiting `seconds`, when it answers.
    fn sleep(&self, seconds: u32) -> Option<futures::future::BoxFuture<'static, ()>>;
    /// Awaited by an async call of the conversation (`preview`,
    /// `save_all`) once its work is done and before its answer leaves.
    fn acted(&self, call: &str) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn ThreadHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_THREAD: AtomicU64 = AtomicU64::new(0);

/// A conversation Swift has open. Dropping it closes the conversation.
#[derive(uniffi::Object)]
pub struct ThreadHandle {
    /// Weak, so an open conversation does not keep the core alive.
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens a conversation that draws into `sink` in `theme`. It shows
    /// nothing until a thread is shown.
    pub fn open_thread(
        self: Arc<Self>,
        sink: Arc<dyn ThreadSink>,
        theme: ThemeKind,
    ) -> Arc<ThreadHandle> {
        self.open_thread_with(sink, theme, None)
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_thread`], with `hold` deciding when some of the
    /// run's answers arrive, for this crate's tests.
    #[cfg(feature = "fake")]
    pub fn open_thread_holding(
        mail: &Arc<PenguinMail>,
        sink: Arc<dyn ThreadSink>,
        theme: ThemeKind,
        hold: Arc<dyn ThreadHold>,
    ) -> Arc<ThreadHandle> {
        Arc::clone(mail).open_thread_with(sink, theme, Some(hold))
    }

    fn open_thread_with(
        self: Arc<Self>,
        sink: Arc<dyn ThreadSink>,
        theme: ThemeKind,
        hold: Option<Holding>,
    ) -> Arc<ThreadHandle> {
        let key = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let open = OpenConversation::new(owned, sink, theme, hold);
            owned.threads.borrow_mut().insert(key, Rc::new(open));
        });
        Arc::new(ThreadHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// Shows the thread `key` names, in place of whatever was there.
    pub fn show(&self, key: ThreadKey) {
        self.on_thread(move |open| open.show(key));
    }

    /// Says whether the person is looking at this conversation: it is on
    /// screen in a window that has the keyboard, not behind the calendar or
    /// another app. New mail in a conversation being looked at posts no
    /// notification, and only mail being looked at is marked read. Until
    /// this is said, nobody is looking.
    pub fn set_viewed(&self, viewed: bool) {
        self.on_thread(move |open| {
            if !open.ports.viewed.replace(viewed) && viewed {
                let run = open.run();
                open.ports.spawn(Box::pin(async move { run.seen().await }));
            }
        });
    }

    /// Lets the conversation on screen load its remote pictures, which
    /// the page blocks until asked unless the settings say always. `offer`
    /// is the one the person answered; nothing loads unless it still
    /// describes the thread shown.
    pub fn load_images(&self, offer: ImageOffer) {
        self.on_thread(move |open| open.load_images(&offer.into()));
    }

    /// The picture the page asks for at `address`, a `mailrs-cid:`
    /// address, once the thread's pictures arrived. Fails for a picture
    /// the thread shown does not have, and when the thread leaves the
    /// screen before its pictures arrive.
    pub async fn inline_picture(&self, address: String) -> Result<InlinePicture, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.view.serve(&address).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// The slices Categorize Sender offers for the conversation on screen's
    /// account: Focused and Other where the inbox splits that way, else
    /// Gmail's four. Empty with nothing on screen.
    pub async fn categorize_choices(&self) -> Result<Vec<crate::CategoryChipData>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let account = open.and_then(|open| open.view.read(|o| o.account_id));
                account.map_or_else(Vec::new, |id| crate::categories::choices(&owned, id))
            })
        })
        .await
    }

    /// Moves every stored conversation from the open message's sender into
    /// `category`, and adds a Gmail filter that sorts their future mail
    /// there. Says what happened in the words for a toast. Fails with
    /// nothing from another sender on screen.
    pub async fn categorize_sender(
        &self,
        category: crate::CategoryKind,
    ) -> Result<crate::CategorizeAnswer, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let found = open.and_then(|open| {
                    open.view.read(|o| {
                        let sender = o.other_sender()?.clone();
                        let who = sender.display().to_string();
                        Some((o.account_id, sender.email, who, o.thread_id.clone()))
                    })
                });
                let Some(Some((account, email, who, thread))) = found else {
                    return crate::CategorizeAnswer::Failed {
                        line: gettext("Open a message from the sender first"),
                    };
                };
                crate::categories::categorize(
                    &owned,
                    account,
                    email,
                    who,
                    Some(thread),
                    category.into(),
                )
                .await
            })
        })
        .await
    }

    /// The menu of the message `message_id` names in the conversation on
    /// screen, as `mailbox` lists it. None when the thread has no such
    /// message, or it is a queued one no action can reach, or the
    /// conversation left the screen before the menu was read.
    pub async fn message_menu(
        &self,
        message_id: String,
        mailbox: crate::MailboxKey,
    ) -> Result<Option<crate::MessageMenuData>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let found = open.and_then(|open| {
                    open.view.read(|o| {
                        mailrs_client::open_thread::menus::message_of(o, &message_id)
                            .map(|message| (message, o.account_id))
                    })
                });
                let Some(Some((message, account))) = found else {
                    return None;
                };
                crate::message_menus::menu(&owned, message, account, mailbox).await
            })
        })
        .await
    }

    /// Shows nothing, and drops a thread on its way to the screen.
    pub fn clear(&self) {
        self.on_thread(|open| {
            open.leave_previews();
            open.view.leave();
        });
    }

    /// Opens the message `message_id` names when it is closed and closes
    /// it when open, as a click on its header does, and sends the page's
    /// article for it as a patch.
    pub fn toggle(&self, message_id: String) {
        self.on_thread(move |open| {
            open.view.toggle(&message_id);
            open.count_pictures();
        });
    }

    /// Draws what is on screen again in `theme`, as the window's
    /// appearance changed. The thread stays as it is.
    pub fn set_theme(&self, theme: ThemeKind) {
        self.on_thread(move |open| {
            open.view.theme.replace(theme.theme());
            open.view.redraw();
        });
    }

    /// Sends the whole page again, for a page that could not take a
    /// patch.
    pub fn redraw(&self) {
        self.on_thread(|open| open.view.redraw());
    }

    /// Writes the attachment `id` names, as [`AttachmentRow::id`] gives
    /// it, to the file at `to`, which the person chose.
    pub async fn save_attachment(&self, id: String, to: String) -> Result<(), FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.save(&id, to).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }
}

impl ThreadHandle {
    /// The key the owner keeps this conversation under.
    pub(crate) fn key(&self) -> u64 {
        self.key
    }
}

#[cfg(feature = "fake")]
impl ThreadHandle {
    /// The flag colour of the thread on screen, or None with nothing on
    /// screen, for this crate's tests. The page draws no flag.
    pub async fn shown_flag(&self) -> Result<Option<Option<FlagColor>>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move { open.and_then(|open| open.view.read(|o| o.flag_color)) })
        })
        .await
    }
}

impl ThreadHandle {
    /// Reads the open thread with `read`, on the owner's thread. None with
    /// nothing on screen.
    pub(crate) async fn read_open<R: Send + 'static>(
        &self,
        read: impl FnOnce(&OpenThread) -> R + Send + 'static,
    ) -> Result<Option<R>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move { open.and_then(|open| open.view.read(read)) })
        })
        .await
    }

    fn on_thread(&self, job: impl FnOnce(&Rc<OpenConversation>) + Send + 'static) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            if let Some(open) = open {
                job(&open);
            }
        });
    }
}

impl Drop for ThreadHandle {
    fn drop(&mut self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let gone = owned.threads.borrow_mut().remove(&key);
            if let Some(gone) = gone {
                gone.closed.set(true);
                gone.let_page_go();
                gone.ports.scratch.forget_all();
            }
        });
    }
}

/// One open conversation on the owner: what it shows, and the ports its
/// runs go through.
pub(crate) struct OpenConversation {
    view: Rc<View>,
    ports: Rc<Ports>,
    /// Set when Swift let go of the handle, so a call still running for
    /// it writes nothing that outlives it.
    closed: Cell<bool>,
    /// Reports that can still be taken back, by the token their toast holds.
    reported: RefCell<booking::Reports>,
    report_tokens: Cell<u64>,
    /// The question Unsubscribe put, until it is answered.
    leaving: RefCell<Option<lists::Leaving>>,
    /// The sender the question about blocking named.
    blocking: RefCell<Option<lists::Blocking>>,
}

impl OpenConversation {
    /// Reads the thread this conversation shows, when it shows one.
    pub(crate) fn read<R>(
        &self,
        f: impl FnOnce(&mailrs_client::open_thread::OpenThread) -> R,
    ) -> Option<R> {
        self.view.read(f)
    }

    /// The list `thread_id` is in let go: the Unsubscribe band leaves it
    /// when this conversation shows that thread.
    pub(crate) fn left_list_of(&self, account_id: mailrs_domain::AccountId, thread_id: &str) {
        let showing = self
            .read(|open| open.account_id == account_id && open.thread_id == thread_id)
            .unwrap_or(false);
        if showing {
            self.view.left_list();
        }
    }

    /// What a reply or forward of `id` in `key`'s thread starts from, when
    /// this conversation shows that thread. It holds what the engines
    /// opened, so an encrypted message is quoted as read and answered
    /// encrypted, which the stored copy cannot say.
    ///
    /// None while the body is still on its way: what it holds then is one
    /// line of preview. The files the window holds come along, by their
    /// place in the message's list.
    pub(crate) fn answering(
        &self,
        key: &ThreadKey,
        id: Option<&str>,
        forward: bool,
    ) -> Option<(mailrs_client::open_thread::Answering, Vec<Vec<u8>>)> {
        self.view
            .read(|open| {
                let shows = open.account_id == key.account && open.thread_id == key.thread_id;
                if !shows || open.body_state(id) == Some(BodyState::Loading) {
                    return None;
                }
                let answering = open.answering(id, forward)?;
                let held = match forward {
                    true => open.opened_files.get(&answering.target.id).cloned(),
                    false => None,
                };
                Some((answering, held.unwrap_or_default()))
            })
            .flatten()
    }

    /// The thread this conversation shows, once it has opened.
    pub(crate) fn target(&self) -> Option<Target> {
        self.view.read(|open| open.target())
    }

    /// Whether the person is looking at this conversation.
    pub(crate) fn is_viewed(&self) -> bool {
        self.ports.viewed.get()
    }

    fn new(
        owned: &Rc<Owned>,
        sink: Arc<dyn ThreadSink>,
        theme: ThemeKind,
        hold: Option<Holding>,
    ) -> OpenConversation {
        let view = Rc::new(View::new(sink, theme.theme()));
        let ports = Rc::new(Ports::new(owned, Rc::clone(&view), hold));
        ports.know_self();
        OpenConversation {
            view,
            ports,
            closed: Cell::new(false),
            reported: RefCell::default(),
            report_tokens: Cell::new(0),
            leaving: RefCell::default(),
            blocking: RefCell::default(),
        }
    }

    /// A run over this conversation's ports. Each call gets its own, as
    /// each does in the GTK window; they share the view.
    fn run(&self) -> ThreadRun {
        let desk = Rc::clone(&self.ports);
        ThreadRun::new(desk, Rc::clone(&self.ports) as _)
    }

    /// Counts again after a folded message opened or the pictures were
    /// let load.
    fn count_pictures(&self) {
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.pictures_changed().await }));
    }

    fn show(&self, key: ThreadKey) {
        self.leave_previews();
        // The row's other fields only stand in for what the store lacks:
        // the subject of a thread with no messages stored, and the flag
        // colour, which the page does not draw. A row for one message
        // opens, and marks read, that message alone.
        let summary = ThreadSummary {
            account_id: key.account,
            id: key.thread_id,
            message_id: key.message_id,
            ..ThreadSummary::default()
        };
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.open(summary).await }));
    }

    /// Picks up what the engine changed under the conversation, as the
    /// GTK window does for the threads an event names.
    pub(crate) fn heard(&self, event: &ChangeEvent) {
        let ChangeEvent::ThreadsChanged {
            account_id,
            thread_ids,
        } = event
        else {
            return;
        };
        let named = self
            .view
            .read(|open| open.account_id == *account_id && thread_ids.contains(&open.thread_id));
        if named == Some(true) {
            self.refresh();
        }
    }

    /// Shows the flag a mail action left on the thread, as the GTK
    /// window does for each conversation after one. The store's change
    /// events do not carry the colour.
    pub(crate) fn flag_after(&self, flag: Flag, done: &[Target]) {
        match flag {
            Flag::Keep => {}
            Flag::Paint(color) => {
                if self.view.read(|open| open.among(done)) == Some(true) {
                    self.view.set_flag_color(color);
                }
            }
            Flag::Reread => {
                let run = self.run();
                self.ports
                    .spawn(Box::pin(async move { run.refresh_flag_color().await }));
            }
        }
    }

    /// The accounts changed. One that went took its threads from the
    /// store, and reading the thread again clears it.
    pub(crate) fn accounts_changed(&self) {
        if self.view.read(|_| ()).is_some() {
            self.refresh();
        }
    }

    fn refresh(&self) {
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.refresh().await }));
    }

    /// Fetches attachment `id` and writes it to `to`, saying how it went
    /// as the GTK window does.
    async fn save(&self, id: &str, to: String) -> Result<(), FfiError> {
        let found = id.rsplit_once('/').and_then(|(message_id, index)| {
            let index: usize = index.parse().ok()?;
            self.view.find(|open| {
                let (account_id, attachment, source) =
                    mailrs_client::attachments::source_of(open, message_id, index)?;
                Some((account_id, message_id.to_string(), attachment, source))
            })
        });
        let Some((account_id, message_id, attachment, source)) = found else {
            return Err(FfiError::failed("the attachment is not on screen"));
        };
        let name = attachment.filename.clone();
        self.view
            .sink
            .toast(fill(&gettext("Downloading {file}…"), &[("file", &name)]));
        let saved = self
            .ports
            .save_attachment(account_id, message_id, &attachment, source, to.clone())
            .await;
        match saved {
            Ok(()) => {
                let shown = std::path::Path::new(&to)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(name);
                self.view
                    .sink
                    .toast(fill(&gettext("Saved {file}"), &[("file", &shown)]));
                Ok(())
            }
            Err(err) => {
                let said = with_reason(
                    &gettext("Could not save {file}: {reason}"),
                    &err,
                    &[("file", &name)],
                );
                self.view.sink.toast(said.clone());
                Err(FfiError::Failed { reason: said })
            }
        }
    }
}

/// The conversation as Swift shows it: the thread on screen, and what
/// the sink was last told about it. The thread changes through named
/// changes, as `ConversationView`'s does in the GTK window, and each
/// sends Swift whatever its change touched.
pub(crate) struct View {
    sink: Arc<dyn ThreadSink>,
    theme: RefCell<Theme>,
    open: RefCell<Option<OpenThread>>,
    /// The latest thread asked for; see `Desk::start_loading`.
    loading: Cell<u64>,
    /// What Swift was last told, so it hears each change once.
    offered: RefCell<Option<Option<ImageOffer>>>,
    /// The page's requests for pictures that have not arrived, which a
    /// new thread on screen turns away.
    held: RefCell<Vec<(Address, oneshot::Sender<Served>)>>,
    listed: RefCell<Option<Vec<AttachmentRow>>>,
    /// The invitation on the card, with what the calendar told it.
    invitation: RefCell<Option<mailrs_client::invitation::card::Held>>,
    /// The card Swift was last told.
    invited: RefCell<Option<Option<InvitationCardData>>>,
    /// The seal Swift was last told, so it hears of a change only.
    sealed: RefCell<Option<Option<SealData>>>,
    /// The senders whose list band the person hid.
    hidden_lists: RefCell<std::collections::BTreeSet<String>>,
    /// Whether Swift was last told to show the list band.
    banded: Cell<Option<bool>>,
    /// The translation card's heading, which a state with none of its own
    /// keeps.
    translation_title: RefCell<String>,
}

impl View {
    fn new(sink: Arc<dyn ThreadSink>, theme: Theme) -> View {
        View {
            sink,
            theme: RefCell::new(theme),
            open: RefCell::default(),
            loading: Cell::new(0),
            offered: RefCell::default(),
            held: RefCell::default(),
            listed: RefCell::default(),
            sealed: RefCell::default(),
            hidden_lists: RefCell::default(),
            banded: Cell::new(None),
            invitation: RefCell::default(),
            invited: RefCell::default(),
            translation_title: RefCell::default(),
        }
    }

    pub(crate) fn start_loading(&self) -> u64 {
        let ticket = self.loading.get() + 1;
        self.loading.set(ticket);
        ticket
    }

    pub(crate) fn still_loading(&self, ticket: u64) -> bool {
        self.loading.get() == ticket
    }

    pub(crate) fn is_showing(&self, target: &Target) -> bool {
        self.read(|open| open.target() == *target) == Some(true)
    }

    pub(crate) fn read<R>(&self, f: impl FnOnce(&OpenThread) -> R) -> Option<R> {
        self.open.borrow().as_ref().map(f)
    }

    fn find<R>(&self, f: impl FnOnce(&OpenThread) -> Option<R>) -> Option<R> {
        self.open.borrow().as_ref().and_then(f)
    }

    /// The one way the thread changes; each named change below draws what
    /// it touched after.
    pub(crate) fn change<R>(&self, f: impl FnOnce(&mut OpenThread) -> R) -> Option<R> {
        self.open.borrow_mut().as_mut().map(f)
    }

    /// Puts a thread on screen. Swift hears the offer and the files
    /// afresh with it, whatever the thread before said.
    pub(crate) fn show(&self, mut thread: OpenThread) {
        // Swift reads no `mailrs:sender/` link, so the warning has no buttons.
        thread.bare_warnings = true;
        *self.open.borrow_mut() = Some(thread);
        self.offered.replace(None);
        self.held.take();
        self.listed.replace(None);
        self.retract_cards();
        self.render();
    }

    pub(crate) fn clear(&self) {
        *self.open.borrow_mut() = None;
        self.offered.replace(None);
        self.held.take();
        self.listed.replace(None);
        self.retract_cards();
        self.sink.cleared();
    }

    /// Takes down every card above the page, telling Swift of each one that
    /// was up, so a conversation that left leaves none behind.
    fn retract_cards(&self) {
        self.translation_card(&mailrs_client::open_thread::run::Card::Hidden);
        if matches!(self.sealed.take(), Some(Some(_))) {
            self.sink.seal(None);
        }
        if self.banded.take() == Some(true) {
            self.sink.list_band(false);
        }
        self.invitation.replace(None);
        self.draw_invitation();
    }

    /// Clears the view and drops the thread on its way into it.
    fn leave(&self) {
        self.loading.set(self.loading.get() + 1);
        self.clear();
    }

    pub(crate) fn messages_arrived(&self, fresh: &[MessageMeta]) -> Vec<String> {
        let Some(missing) = self.change(|open| open.take_messages(fresh)) else {
            return Vec::new();
        };
        // The bodies still missing bring their own redraw.
        if missing.is_empty() {
            self.render();
        }
        missing
    }

    pub(crate) fn replace_messages(&self, fresh: Vec<MessageMeta>) -> bool {
        let changed = self.change(|open| open.replace_messages(fresh));
        if changed == Some(false) {
            self.render();
        }
        changed.unwrap_or(false)
    }

    pub(crate) fn bodies_arrived(&self, fetched: Fetched) {
        self.change(|open| open.take_bodies(fetched.bodies, fetched.cleaned));
        self.render();
    }

    pub(crate) fn cleaned(&self, cleaned: HashMap<String, Cleaned>) {
        self.change(|open| open.take_cleaned(cleaned));
        self.render();
    }

    /// The page asks for the pictures by address. One that would not come
    /// gets a row, which is the only change to an article.
    pub(crate) fn images_arrived(&self, found: InlinePictures) {
        self.change(|open| open.take_images(found));
        self.release_held();
        self.render();
    }

    /// What the page gets for the picture at `address`, from the thread
    /// shown. A request for another account reaches nothing.
    fn served(&self, address: &Address) -> Served {
        self.find(|open| {
            (open.account_id == address.account_id)
                .then(|| open.picture(&address.message_id, address.version, &address.cid))
        })
        .unwrap_or(Served::Gone)
    }

    /// Answers the page's request for an inline picture, waiting for the
    /// thread's pictures when they have not arrived.
    async fn serve(&self, address: &str) -> Result<InlinePicture, FfiError> {
        let parsed =
            Address::parse(address).ok_or_else(|| FfiError::failed("not a picture's address"))?;
        let served = match self.served(&parsed) {
            Served::Waiting => {
                let (answer, answered) = oneshot::channel();
                self.held.borrow_mut().push((parsed, answer));
                answered.await.unwrap_or(Served::Gone)
            }
            served => served,
        };
        match served {
            Served::Ready(image) => Ok(InlinePicture {
                mime: image.mime,
                bytes: image.bytes.to_vec(),
            }),
            Served::Waiting | Served::Gone => Err(FfiError::failed("no such picture on screen")),
        }
    }

    /// Answers the requests that were waiting, now that the thread holds
    /// more, and keeps the ones still waiting.
    fn release_held(&self) {
        let held = self.held.take();
        let mut waiting = Vec::new();
        for (address, answer) in held {
            match self.served(&address) {
                Served::Waiting => waiting.push((address, answer)),
                served => {
                    let _ = answer.send(served);
                }
            }
        }
        self.held.borrow_mut().extend(waiting);
    }

    pub(crate) fn thumbnails_arrived(&self, found: HashMap<String, String>) {
        self.change(|open| open.thumbnails.extend(found));
        self.render();
    }

    /// Neither the flag nor the outbox's card is on the page.
    pub(crate) fn set_flag_color(&self, color: Option<FlagColor>) {
        self.change(|open| open.flag_color = color);
    }

    pub(crate) fn unsent_changed(&self, unsent: Unsent) {
        self.change(|open| open.take_unsent(unsent));
    }

    pub(crate) fn take_invitation_place(&self, message_id: Option<String>) {
        if self
            .change(|open| open.take_invitation_place(message_id))
            .is_some()
        {
            self.render();
        }
    }

    /// Loads the remote pictures of the thread shown, when `asked` still
    /// describes it: a new participant, or another thread, must not
    /// inherit the answer to an older question.
    fn allow_images(&self, asked: &ImagesAsked) {
        if self.read(|open| open.answers(asked)) != Some(true) {
            return;
        }
        self.change(|open| open.images_allowed = true);
        self.render();
    }

    /// Opens or closes a message. The GTK page flips the message in
    /// place with a script; Swift gets its article again instead.
    fn toggle(&self, message_id: &str) {
        if self.change(|open| open.toggle(message_id)).is_none() {
            return;
        }
        match self.find(|open| open.current_article(message_id)) {
            Some(article) => self.sink.patch(vec![ArticlePatch {
                message_id: article.message_id,
                html: article.html.to_string(),
            }]),
            None => self.render(),
        }
        self.offer_images();
    }

    /// Offers the pictures of the open messages to Swift, when the offer
    /// changed.
    fn offer_images(&self) {
        let offer = self.find(|open| {
            (!open.images_allowed && open.has_remote_images())
                .then(|| ImageOffer::from(open.images_asked()))
        });
        if self.offered.borrow().as_ref() != Some(&offer) {
            self.offered.replace(Some(offer.clone()));
            self.sink.offer_images(offer);
        }
    }

    fn redraw(&self) {
        self.change(OpenThread::page_lost);
        self.render();
    }

    /// Brings Swift up to date with the thread: the whole page or the
    /// articles that changed, then the offer to load pictures and the
    /// files, each only when it changed. The thread is read in one short
    /// borrow, since Swift may call back in.
    fn render(&self) {
        let drawn = {
            let mut open = self.open.borrow_mut();
            let Some(open) = open.as_mut() else { return };
            let page = open.page(&self.theme.borrow());
            let seal = open.card().map(SealData::of);
            (page, attachments(open), open.images_allowed, seal)
        };
        let (page, listed, allowed, seal) = drawn;
        match page {
            Page::Whole(document) => self.sink.whole(document.html(""), BASE_URL.into(), allowed),
            Page::Patch(patch) if patch.is_empty() => {}
            Page::Patch(patch) => self.sink.patch(
                patch
                    .into_iter()
                    .map(|article| ArticlePatch {
                        message_id: article.message_id,
                        html: article.html.to_string(),
                    })
                    .collect(),
            ),
        }
        self.offer_images();
        if self.sealed.borrow().as_ref() != Some(&seal) {
            self.sealed.replace(Some(seal.clone()));
            self.sink.seal(seal);
        }
        let band = self.list_band();
        if self.banded.get() != Some(band) {
            self.banded.set(Some(band));
            self.sink.list_band(band);
        }
        if self.listed.borrow().as_ref() != Some(&listed) {
            self.listed.replace(Some(listed.clone()));
            self.sink.attachments(listed);
        }
    }
}

/// The files the page lists under each message, oldest message first:
/// every attachment but a picture the body shows where it stands.
fn attachments(open: &OpenThread) -> Vec<AttachmentRow> {
    open.messages
        .iter()
        .filter_map(|meta| Some((meta, open.bodies.get(&meta.id)?.as_ref().ok()?)))
        .flat_map(|(meta, body)| {
            let shown = open.shown(&meta.id, body);
            body.attachments
                .iter()
                .enumerate()
                .filter(|(index, _)| !shown[*index])
                .map(|(index, a)| AttachmentRow {
                    id: format!("{}/{index}", meta.id),
                    message_id: meta.id.clone(),
                    filename: a.filename.clone(),
                    mime_type: a.mime_type.clone(),
                    size: a.size,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}
