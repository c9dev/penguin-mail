//! Composing and sending, as Swift asks for them: a blank message or a
//! reply to start from, the addresses it may go out as, the send gate,
//! saving and discarding the draft, and sending with Undo Send.
//!
//! Every rule is `client`'s. [`Outgoing`] says where a message comes from
//! and signs it with the account's plain signature, `respond` quotes and
//! addresses a reply, `gate` says what stops a send, `Saving` keeps one
//! composer's drafts in order, and `Sending` waits out the Undo delay and
//! empties the outbox. Under the GTK app that is the app's own `Sending`,
//! so the two share one outbox loop and one Undo Send; a send that starts
//! here names this crate's [`Composing`] as the window that hears what
//! became of it, so Swift hears of its own sends and GTK of its own.
//!
//! Each draft Swift edits has a composer here, named by
//! [`DraftData::composer`]. It keeps what Swift does not edit, such as the
//! headers that thread a reply and the message a forward carries whole,
//! as the GTK composer keeps its base draft.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::compose::forwarding;
use mailrs_client::compose::outgoing::Outgoing;
use mailrs_client::compose::saving::{self, Saving};
use mailrs_client::compose::{
    self, Asking, Draft, Gate, OutgoingAttachment, ReplyKind, SendWhen, format_recipients,
    parse_recipients, unfolded_markdown, unfolded_rich,
};
use mailrs_client::core::Core;
use mailrs_client::drafts::editing::{self, Claim, Editing};
use mailrs_client::open_thread::Answering;
use mailrs_client::open_thread::core_thread::CoreThread;
use mailrs_client::richtext::RichBody;
use mailrs_client::sending::{HeldId, SendNotices, SendSettings, Sent, Signature, Unkept};
use mailrs_client::settings::{AccountUse, ComposeFormat, Settings};
use mailrs_domain::translate::{fill, gettext, with_reason};

use crate::PreviewData;
use mailrs_domain::{Account, AccountId, Address, MessageMeta};

use crate::listing::ThreadKey;
use crate::owner::{Owned, Preferences};
use crate::{FfiError, PenguinMail};

mod writing;
pub use writing::{
    WritingItem, WritingMenu, WritingReview, WritingStop, writing_apply_problem,
    writing_held_problem,
};

/// Composers and Undo tokens kept at most, the oldest let go first. A
/// composer Swift closed without sending or discarding stays until then.
const KEPT: usize = 100;

/// A file the message carries.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentFile {
    pub filename: String,
    pub mime_type: String,
    pub data: Vec<u8>,
    /// The id a picture in the body names with `cid:`; None for a file
    /// that travels as an attachment.
    pub content_id: Option<String>,
}

/// The line over the files a message carries, "2 attachments  ·  1.4
/// MB", for their sizes in bytes. None for no files.
#[uniffi::export]
pub fn files_line(sizes: Vec<u64>) -> Option<String> {
    let sizes: Vec<i64> = sizes
        .into_iter()
        .map(|size| i64::try_from(size).unwrap_or(i64::MAX))
        .collect();
    compose::files_line(&sizes)
}

/// Whether a picture is small enough to decode, by the size it states and,
/// for an SVG, the pictures in it. Ask before handing a picture from a message, a contact or
/// the web to AppKit or ImageIO, which have no limit of their own.
#[uniffi::export]
pub fn picture_small_enough(bytes: Vec<u8>) -> bool {
    mailrs_client::picture_size::small_enough(&bytes)
}

/// A file's size as people read it: "1.4 MB".
#[uniffi::export]
pub fn file_size(bytes: u64) -> String {
    mailrs_client::format::human_size(i64::try_from(bytes).unwrap_or(i64::MAX))
}

/// How a body is written: with its styles on the words, or as Markdown
/// source. The settings name the one a message starts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WritingFormat {
    Rich,
    Markdown,
}

impl From<ComposeFormat> for WritingFormat {
    fn from(format: ComposeFormat) -> WritingFormat {
        match format {
            ComposeFormat::Rich => WritingFormat::Rich,
            ComposeFormat::Markdown => WritingFormat::Markdown,
        }
    }
}

/// Why a message shows read-only: a Send Later message the server still
/// holds, which nothing here may send, save or change.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LockedData {
    pub notice: String,
    /// The conversation whose Cancel Send the banner offers, when the
    /// server lets it be canceled.
    pub cancel: Option<ThreadKey>,
}

/// Where a reply goes in place of the address it was sent from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RedirectData {
    pub address: String,
    /// The sender's name, as the original shows it.
    pub sender: String,
}

/// The line under the recipients of a redirected reply, while the address
/// is still among `recipients`: "Replies to this message go to …".
#[uniffi::export]
pub fn redirect_line(redirected: RedirectData, recipients: Vec<String>) -> Option<String> {
    compose::redirect_line(
        Some(&(redirected.address, redirected.sender)),
        recipients.iter().map(String::as_str),
    )
}

/// What Edit Draft came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
#[allow(clippy::large_enum_variant)] // A press makes one, and uniffi has no Box.
pub enum EditedDraft {
    /// The draft, for a new composer.
    Opened { draft: DraftData },
    /// The composer of this id has the draft already: bring it forward.
    /// Two composers on one draft would save over each other.
    Open { composer: u64 },
    /// An earlier press is still opening it.
    Loading,
}

/// What a save made.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavedDraftData {
    pub draft_id: String,
    /// The save took the message out of Send Later: the line that says so.
    /// The composer stops promising the hour.
    pub unscheduled: Option<String>,
}

/// A message as a composer shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftData {
    pub account: i64,
    /// The address it goes out from, one of [`PenguinMail::identities`].
    pub from: String,
    /// One recipient each, as `Name <address>` or the address alone.
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    /// The body, with the signature and any quote in it.
    pub html: String,
    /// How the body is written. In `Markdown` the source is `markdown` and
    /// `html` is empty; in `Rich` it is `html` and `markdown` is empty.
    pub format: WritingFormat,
    pub markdown: String,
    /// Sign and encrypt the message, and ask for a read receipt.
    pub sign: bool,
    pub encrypt: bool,
    pub receipt: bool,
    /// Send as Plain Text: one text part, no HTML.
    pub plain_only: bool,
    /// When a scheduled message goes out, as milliseconds since 1970.
    pub send_at: Option<i64>,
    /// Set while the message shows read-only.
    pub locked: Option<LockedData>,
    pub attachments: Vec<AttachmentFile>,
    /// The conversation it answers or forwards, and the message.
    pub reply_to: Option<ThreadKey>,
    /// The saved draft it writes over, once there is one.
    pub draft_id: Option<String>,
    /// The message forwards an original, which goes out under the
    /// writer's words; `forwarded_page` shows it. Set by Rust.
    pub forwards: bool,
    /// The reply goes to an address the sender asked for on another
    /// domain than their own; [`redirect_line`] says so. Set by Rust.
    #[uniffi(default = None)]
    pub redirected: Option<RedirectData>,
    /// What the writer should hear as the composer opens, such as a file a
    /// forward could not fetch. Set by Rust.
    #[uniffi(default = None)]
    pub notice: Option<String>,
    /// The composer it belongs to. Pass it back unchanged with every
    /// call about this message. Once the message is sent, discarded or
    /// closed, or 100 newer composers pushed it out, `check`, `save`,
    /// `send` and `change_from` refuse it: rebuilt from nothing, a reply
    /// would go out without the headers that thread it. A message that
    /// comes back from Undo or a failed send has a composer of its own.
    pub composer: u64,
}

/// An address a message may go out from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Identity {
    pub account: i64,
    pub email: String,
    pub name: Option<String>,
    pub default: bool,
    /// The address of the account this one belongs to, which groups the
    /// From menu.
    pub account_email: String,
    /// The address takes a `+word` or `.word` suffix the writer may add.
    pub suffixes: bool,
    /// The account makes masked addresses for a message.
    pub masks: bool,
}

/// Where a message goes out from, in the parts the From row shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FromRowData {
    /// The address the From menu is on.
    pub base: String,
    /// The suffix on it, empty for none.
    pub suffix: String,
    /// The base takes a suffix.
    pub suffixes: bool,
    /// The account makes masked addresses.
    pub masks: bool,
    /// The message goes out from a masked address made for it.
    pub masked: bool,
    /// The address it goes out from.
    pub shown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReplyKindData {
    Reply,
    ReplyAll,
    Forward,
}

impl From<ReplyKindData> for ReplyKind {
    fn from(kind: ReplyKindData) -> ReplyKind {
        match kind {
            ReplyKindData::Reply => ReplyKind::Reply,
            ReplyKindData::ReplyAll => ReplyKind::ReplyAll,
            ReplyKindData::Forward => ReplyKind::Forward,
        }
    }
}

/// What became of a press of Send.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SendOutcome {
    /// It cannot go, and these say why, as [`PenguinMail::check`] does.
    Refused { problems: Vec<String> },
    /// The writer is asked something first. The composer is still open:
    /// call `send` again with the answer, or edit the message.
    Ask { question: SendQuestion },
    /// Handed to sending. The [`SendListener`] hears what becomes of it.
    Handed,
}

/// When a message goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SendWhenData {
    /// After the Undo Send delay.
    Now,
    /// At a time, in milliseconds since 1970.
    At { millis: i64 },
}

impl From<SendWhenData> for SendWhen {
    fn from(when: SendWhenData) -> SendWhen {
        match when {
            SendWhenData::Now => SendWhen::Now,
            SendWhenData::At { millis } => SendWhen::At(millis),
        }
    }
}

/// Which question the send gate asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SendQuestionKind {
    /// The message promises a file and carries none.
    MissingFile,
    /// The message was to go out encrypted and cannot.
    Readable,
}

/// What the send gate asks, in Rust's words. `safe` keeps the message
/// here and `go` sends it all the same.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SendQuestion {
    pub kind: SendQuestionKind,
    pub title: String,
    pub detail: String,
    pub safe: String,
    pub go: String,
}

/// The answer to a [`SendQuestion`] that lets the message go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SendAnswer {
    SendAnyway,
    SendReadable,
}

/// A time Send Later offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LaterChoice {
    pub label: String,
    pub at: i64,
}

/// What stands between a message and its sending, as far as the gate
/// knows after the writer's answers so far.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Refuse(String),
    Ask(SendQuestion),
    Go,
}

impl From<(SendQuestionKind, compose::Question)> for SendQuestion {
    fn from((kind, question): (SendQuestionKind, compose::Question)) -> SendQuestion {
        SendQuestion {
            kind,
            title: question.title,
            detail: question.detail,
            safe: question.safe,
            go: question.go,
        }
    }
}

/// The gate's next word about `draft`, over what `composer` remembers.
fn step(
    composer: &Composer,
    draft: &Draft,
    when: SendWhen,
    now: mailrs_domain::EpochMillis,
    check_attachments: bool,
) -> Step {
    let asking = Asking {
        secret: composer.secret.get(),
        attachments: check_attachments && !composer.file_answered.get(),
    };
    match compose::gate(draft, when, now, asking) {
        Gate::Refuse(problem) => Step::Refuse(problem),
        Gate::ConfirmReadable => Step::Ask(
            (
                SendQuestionKind::Readable,
                compose::readable_question(&composer.unreadable.borrow()),
            )
                .into(),
        ),
        Gate::ConfirmNoFile(promise) => Step::Ask(
            (
                SendQuestionKind::MissingFile,
                compose::missing_file_question(&promise),
            )
                .into(),
        ),
        Gate::Send => Step::Go,
    }
}

/// How long a quit waits for the messages held for Undo Send and for the
/// open composers to keep their words, in seconds. One number for both Mac
/// apps and the GTK one: [`mailrs_client::sending::QUIT_PATIENCE`].
/// The line under the title of a message that waits for its time:
/// A link Add Link puts in the body: what it opens and the words it shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BodyLinkData {
    pub address: String,
    pub words: String,
}

/// Add Link: the link the writer asked for with `words` and the `address`
/// they typed, or none with no address. A bare host becomes a web address
/// and a bare email address a mail one; no words show the address.
#[uniffi::export]
pub fn new_body_link(words: String, address: String) -> Option<BodyLinkData> {
    mailrs_client::compose::links::new_link(&words, &address).map(|link| BodyLinkData {
        address: link.address,
        words: link.words,
    })
}

/// "Scheduled to send tomorrow at 8:00".
#[uniffi::export]
pub fn scheduled_line(at: i64) -> String {
    fill(
        &gettext("Scheduled to send {when}"),
        &[(
            "when",
            &mailrs_client::format::future_date(at, chrono::Local::now()),
        )],
    )
}

#[uniffi::export]
pub fn quit_patience_seconds() -> u32 {
    u32::try_from(mailrs_client::sending::QUIT_PATIENCE.as_secs()).unwrap_or(u32::MAX)
}

/// Whether the app may quit, after [`PenguinMail::prepare_to_quit`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QuitOutcome {
    /// Every message held for Undo Send went, or waits in the outbox or in
    /// Drafts.
    Ready,
    /// A message could be kept nowhere, so the app stays open. The
    /// [`SendListener`] hears it `failed`, with its draft, for a composer
    /// to open on, and `reason` says why.
    KeptOpen { reason: String },
}

/// What Swift hears of the messages it sent. Called on the owner's
/// thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait SendListener: Send + Sync {
    /// A message waits out the Undo Send delay of `undo_seconds`;
    /// [`PenguinMail::undo_send`] with `token` calls it back.
    fn queued(&self, undo_seconds: u32, token: u64);
    /// A message went out; `said` is the toast.
    fn sent(&self, said: String);
    /// A message could not go, for `reason`. `draft` is it, for a composer
    /// to open again with its changes unsaved.
    fn failed(&self, reason: String, draft: DraftData);
    /// Undo Send called a message back. `draft` is it, for a composer to
    /// open again with its changes unsaved.
    fn undone(&self, draft: DraftData);
    /// A line about the outbox, such as a message waiting there.
    fn toast(&self, text: String);
    /// The core wrote a message and wants a composer on it, as the
    /// assistant does for a draft it made. The window opens it as any
    /// composer, its changes saved.
    fn compose(&self, draft: DraftData);
    /// A message went out to people the sending account's address book
    /// lacks: the offer to save them replaces the plain `sent` line.
    fn offered(&self, said: String, offer: crate::recipients::SaveOfferData);
}

/// One message Swift edits: what it does not edit, and its saves.
pub(crate) struct Composer {
    /// Its number, [`DraftData::composer`].
    pub(crate) id: u64,
    base: Draft,
    /// When the message is to go out, until its hour passes with the
    /// composer open or a save takes it out of Send Later.
    send_at: Cell<Option<mailrs_domain::EpochMillis>>,
    saving: Saving,
    /// Set once the writer answered Send Anyway about a promised file, so
    /// the same message is not asked about twice.
    file_answered: Cell<bool>,
    /// The writer means this message to go out encrypted, whether or not
    /// Encrypt is still on. Send Readable clears it.
    pub(crate) secret: Cell<bool>,
    /// What is in the way of encrypting, in words, while it is.
    unreadable: RefCell<String>,
    /// What the engines last said about the recipients and the sender.
    pub(crate) keys: crate::protection::Keys,
    /// Why the message may not be saved or sent: the server still holds it.
    locked: RefCell<Option<String>>,
    /// The Send Later row a held message was called back from, for this
    /// composer. Closed unchanged, the message goes back to the server.
    reopened: Cell<Option<i64>>,
    /// Keeps the queue off the Send Later row this composer opened from,
    /// until the composer goes.
    open_row: RefCell<Option<mailrs_client::drafts::OpenRow>>,
    /// Scratch copies of the draft's files that Quick Look shows. A draft
    /// may hold private files not yet sent, so they go when the composer
    /// closes.
    scratch: mailrs_client::attachments::scratch::Scratch,
    /// The forwarded original the message carries, kept apart from `base`
    /// so Do Not Forward the Original can take it out and Undo put it back.
    forwarding: RefCell<Option<Box<mailrs_client::compose::Forwarded>>>,
    /// The original the writer took out, for Undo.
    dropped: RefCell<Option<Box<mailrs_client::compose::Forwarded>>>,
}

impl Composer {
    /// The message was called back from the server's hold for this
    /// composer, which gives it back when it closes as it opened.
    pub(crate) fn holds_for_server(&self) -> bool {
        self.reopened.get().is_some()
    }
}

/// The composers Swift has open, the messages inside their Undo delay, and
/// the listener that hears of them. It is the window that hears of every
/// send that starts here.
#[derive(Default)]
pub(crate) struct Composing {
    /// The drafts being opened or open in a composer.
    pub(crate) editing: Editing<Composer>,
    listener: RefCell<Option<Arc<dyn SendListener>>>,
    composers: RefCell<BTreeMap<u64, Rc<Composer>>>,
    next_composer: Cell<u64>,
    held: RefCell<BTreeMap<u64, HeldId>>,
    next_token: Cell<u64>,
    /// The accounts as the last call read them, for signing a message
    /// sending is handed unsigned.
    accounts: RefCell<Vec<Account>>,
    /// Where the format a message starts as is read, so a message that
    /// comes back from Undo Send or a failure opens as a new one does.
    preferences: RefCell<Option<Rc<dyn Preferences>>>,
    /// Sees each question the composers put to the engines, in tests.
    #[cfg(feature = "fake")]
    keys_hold: RefCell<Option<Arc<dyn crate::protection::KeysHold>>>,
    /// The people suggestions come from.
    pub(crate) people: crate::recipients::People,
    /// What an offer to save recipients is worked out with.
    desk: RefCell<Option<Desk>>,
    /// The owner these composers belong to, which says what a reply did to
    /// the tasks waiting for it.
    owned: RefCell<std::rc::Weak<Owned>>,
}

/// The owner's core and task queue, for work that follows a send.
struct Desk {
    core: Rc<Core>,
    spawner: crate::owner::TaskSpawner,
}

impl Composing {
    pub(crate) fn listener(&self) -> Option<Arc<dyn SendListener>> {
        self.listener.borrow().clone()
    }

    /// Gives the composers what the offer to save recipients needs.
    pub(crate) fn work_with(&self, core: Rc<Core>, spawner: crate::owner::TaskSpawner) {
        self.desk.replace(Some(Desk { core, spawner }));
    }

    /// Tells the composers whose they are.
    pub(crate) fn belong_to(&self, owned: &Rc<Owned>) {
        self.owned.replace(Rc::downgrade(owned));
    }

    #[cfg(feature = "fake")]
    pub(crate) fn hold_keys(&self, hold: Arc<dyn crate::protection::KeysHold>) {
        self.keys_hold.replace(Some(hold));
    }

    /// The test hold's word on a question to the engines, if there is one.
    #[cfg(feature = "fake")]
    pub(crate) fn keys_asked(
        &self,
        addresses: &[String],
    ) -> Option<futures::future::BoxFuture<'static, ()>> {
        self.keys_hold.borrow().as_ref()?.asking(addresses.to_vec())
    }

    /// Tells the composers where the person's settings are read.
    pub(crate) fn read_preferences_from(&self, preferences: Rc<dyn Preferences>) {
        self.preferences.replace(Some(preferences));
    }

    fn format(&self) -> ComposeFormat {
        self.preferences
            .borrow()
            .as_ref()
            .map_or(ComposeFormat::Rich, |p| p.settings().compose_format)
    }

    /// Gives `draft` a composer and the form Swift edits. A folded quote
    /// goes into the body under the writer's words, where Swift shows it.
    /// The signature stays the plain one the body carries.
    pub(crate) fn open(&self, draft: Draft, reply_to: Option<ThreadKey>) -> DraftData {
        self.open_in(draft, reply_to, self.format())
    }

    fn open_in(
        &self,
        mut draft: Draft,
        reply_to: Option<ThreadKey>,
        format: ComposeFormat,
    ) -> DraftData {
        self.people.window_opened();
        if let Some(history) = draft.take_history() {
            draft.markdown = unfolded_markdown(&draft.markdown, &history.markdown);
            draft.rich = draft
                .rich
                .as_ref()
                .map(|rich| unfolded_rich(rich, &history.rich));
        }
        // A body is written one way at a time: the other half stays empty
        // so the two never disagree on the way back.
        let (html, markdown) = match format {
            ComposeFormat::Rich => (
                match &draft.rich {
                    Some(rich) => rich.to_html(),
                    None => RichBody::from_markdown(&draft.markdown).to_html(),
                },
                String::new(),
            ),
            ComposeFormat::Markdown => (String::new(), draft.markdown.clone()),
        };
        // With an engine to sign with, a message starts signed when the
        // person asked for that.
        if !draft.sign
            && self
                .desk
                .borrow()
                .as_ref()
                .is_some_and(|desk| desk.core.has_gpg() || desk.core.has_gpgsm())
            && self
                .preferences
                .borrow()
                .as_ref()
                .is_some_and(|p| p.settings().sign_by_default)
        {
            draft.sign = true;
        }
        let files = std::mem::take(&mut draft.attachments);
        let one = |address: &Address| format_recipients(std::slice::from_ref(address));
        let data = DraftData {
            account: draft.account_id,
            from: draft.from.email.clone(),
            to: draft.to.iter().map(one).collect(),
            cc: draft.cc.iter().map(one).collect(),
            bcc: draft.bcc.iter().map(one).collect(),
            subject: draft.subject.clone(),
            html,
            format: format.into(),
            markdown,
            sign: draft.sign,
            encrypt: draft.encrypt,
            receipt: draft.receipt,
            plain_only: draft.plain_only,
            send_at: draft.send_at,
            locked: None,
            attachments: files
                .into_iter()
                .map(|file| AttachmentFile {
                    filename: file.filename,
                    mime_type: file.mime_type,
                    data: file.data.to_vec(),
                    content_id: file.content_id,
                })
                .collect(),
            reply_to,
            draft_id: draft.draft_id.clone(),
            forwards: draft.forwarded.is_some(),
            redirected: draft
                .redirected
                .clone()
                .map(|(address, sender)| RedirectData { address, sender }),
            notice: None,
            composer: self.next_composer.get(),
        };
        self.next_composer.set(data.composer + 1);
        draft.html_signature = None;
        let composer = Rc::new(Composer {
            id: data.composer,
            send_at: Cell::new(draft.send_at),
            secret: Cell::new(draft.encrypt),
            forwarding: RefCell::new(draft.forwarded.clone()),
            dropped: RefCell::default(),
            base: draft,
            saving: Saving::default(),
            file_answered: Cell::new(false),
            unreadable: RefCell::default(),
            keys: crate::protection::Keys::default(),
            locked: RefCell::default(),
            reopened: Cell::new(None),
            open_row: RefCell::default(),
            scratch: Default::default(),
        });
        let mut composers = self.composers.borrow_mut();
        composers.insert(data.composer, composer);
        while composers.len() > KEPT {
            composers.pop_first();
        }
        data
    }

    /// A draft from Drafts, opened as it was written: its composer knows the
    /// Send Later row it was called back from, and a message the server still
    /// holds is read-only. `claim` holds the draft for it.
    pub(crate) fn open_reopened(
        &self,
        reopening: mailrs_client::drafts::Reopening,
        claim: Claim<Composer>,
    ) -> DraftData {
        let reply_to = reopening
            .draft
            .thread_id
            .clone()
            .map(|thread_id| ThreadKey {
                account: reopening.draft.account_id,
                thread_id,
                message_id: None,
            });
        let mut data = self.open(reopening.draft, reply_to);
        let Some(composer) = self.composers.borrow().get(&data.composer).cloned() else {
            return data;
        };
        claim.keep(&composer);
        composer.reopened.set(reopening.reopened);
        composer.open_row.replace(reopening.open_row);
        if let Some((notice, cancel)) = reopening.locked {
            composer.locked.replace(Some(notice.clone()));
            data.locked = Some(LockedData {
                notice,
                cancel: cancel.map(|target| ThreadKey {
                    account: target.account_id,
                    thread_id: target.thread_id,
                    message_id: target.message_id,
                }),
            });
        }
        data
    }

    #[cfg(feature = "fake")]
    pub(crate) fn pretend_reopened(
        &self,
        data: &DraftData,
        notice: Option<String>,
        row: Option<i64>,
    ) -> Result<(), FfiError> {
        let composer = self.composer(data)?;
        composer.locked.replace(notice);
        composer.reopened.set(row);
        Ok(())
    }

    /// The Send Later row `data`'s composer was opened from, once: a second
    /// call has nothing to give back.
    pub(crate) fn take_reopened(&self, data: &DraftData) -> Option<i64> {
        self.composer(data).ok()?.reopened.take()
    }

    /// The composer `data` names, unless it shows a message the server
    /// still holds, which nothing here may save or send.
    pub(crate) fn writable(&self, data: &DraftData) -> Result<Rc<Composer>, FfiError> {
        let composer = self.composer(data)?;
        if let Some(notice) = composer.locked.borrow().clone() {
            return Err(FfiError::Failed { reason: notice });
        }
        Ok(composer)
    }

    /// The composer `data` names, while it is open.
    pub(crate) fn composer(&self, data: &DraftData) -> Result<Rc<Composer>, FfiError> {
        self.composers
            .borrow()
            .get(&data.composer)
            .cloned()
            .ok_or_else(|| FfiError::failed("that composer is closed"))
    }

    /// The hour of the message in the composer `id` passed while it was
    /// open. The Send Later row waits for the composer, so nothing went
    /// out: the message stops being scheduled, and this is what to say.
    /// None when nothing waits on it, or its hour is not here yet.
    fn hour_passed(&self, id: u64, now: mailrs_domain::EpochMillis) -> Option<String> {
        let composer = self.composers.borrow().get(&id).cloned()?;
        if composer.open_row.borrow().is_none() || composer.locked.borrow().is_some() {
            return None;
        }
        composer.send_at.get().filter(|at| *at <= now)?;
        composer.send_at.set(None);
        Some(mailrs_client::drafts::hour_passed_line())
    }

    fn close(&self, composer: u64) -> Option<Rc<Composer>> {
        let closed = self.composers.borrow_mut().remove(&composer);
        if let Some(closed) = &closed {
            closed.scratch.forget_all();
            self.editing.let_go(closed);
        }
        closed
    }
}

impl SendNotices for Composing {
    fn undo_offered(&self, held: HeldId, delay: Duration) -> bool {
        // With nobody listening, nothing can offer Undo, and the message
        // goes at once, as it does when the GTK app has no window.
        let Some(listener) = self.listener() else {
            return false;
        };
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        let mut tokens = self.held.borrow_mut();
        tokens.insert(token, held);
        while tokens.len() > KEPT {
            tokens.pop_first();
        }
        drop(tokens);
        listener.queued(u32::try_from(delay.as_secs()).unwrap_or(u32::MAX), token);
        true
    }

    fn reopen(&self, draft: Draft, problem: Option<&str>) {
        let Some(listener) = self.listener() else {
            tracing::warn!("a message came back to a composer nobody listens for");
            return;
        };
        let reply_to = draft.thread_id.clone().map(|thread_id| ThreadKey {
            account: draft.account_id,
            thread_id,
            message_id: None,
        });
        let data = self.open(draft, reply_to);
        match problem {
            Some(problem) => listener.failed(problem.to_string(), data),
            None => listener.undone(data),
        }
    }

    fn sent(&self, sent: Sent) {
        // The person just wrote to these addresses, so the suggestions
        // should offer them next time.
        if sent.went == mailrs_client::sending::Went::Now {
            self.people.stale();
        }
        let Some(listener) = self.listener() else {
            return;
        };
        let Sent {
            said,
            account_id,
            recipients,
            ..
        } = sent;
        let preferences = self.preferences.borrow().clone();
        let accounts = self.accounts.borrow().clone();
        let account = accounts.iter().find(|a| a.id == account_id);
        let reads = account
            .zip(preferences.as_ref())
            .is_some_and(|(account, p)| p.settings().reads_contacts(&account.email));
        let desk = self.desk.borrow();
        let (Some(desk), Some(preferences), true) = (desk.as_ref(), preferences, reads) else {
            return listener.sent(said);
        };
        if recipients.is_empty() {
            return listener.sent(said);
        }
        let (core, labels) = (
            Rc::clone(&desk.core),
            crate::recipients::labels(&accounts, &preferences.settings()),
        );
        desk.spawner.spawn(Box::pin(async move {
            let book = core.contacts();
            let found = core
                .call(async move { book.new_recipients(account_id, &recipients).await })
                .await;
            let people = found.unwrap_or_else(|err| {
                tracing::warn!(error = %err, "could not tell which recipients are new");
                Vec::new()
            });
            if people.is_empty() {
                return listener.sent(said);
            }
            let title = mailrs_client::contacts::offer_title(
                &people,
                &labels.get(&account_id).cloned().unwrap_or_default().short,
            );
            listener.offered(
                said,
                crate::recipients::SaveOfferData {
                    account: account_id,
                    title,
                    people: people
                        .iter()
                        .map(|p| format_recipients(std::slice::from_ref(p)))
                        .collect(),
                },
            );
        }));
    }

    fn toast(&self, text: &str) {
        if let Some(listener) = self.listener() {
            listener.toast(text.to_string());
        }
    }

    fn outbox_changed(&self) {
        let owned = self.owned.borrow().upgrade();
        if let Some(owned) = owned {
            crate::queued::changed(&owned);
        }
    }

    /// One notification for each conversation that came back, as the GTK
    /// app posts them: whatever is on screen, since the person asked to be
    /// told now.
    fn reminders_returned(&self, newest: Vec<MessageMeta>) {
        let owned = self.owned.borrow().upgrade();
        if let Some(owned) = owned {
            owned.announce_reminders(newest);
        }
    }

    fn tasks_answered(&self, done: Vec<mailrs_client::tasks::Done>) {
        let owned = self.owned.borrow().upgrade();
        if let (Some(owned), Some(said)) = (owned, mailrs_client::tasks::change::answered(done)) {
            owned.offer_task_undo(said);
        }
    }
}

/// What the own thread's sending reads of the person's settings.
pub(crate) struct OwnSendSettings {
    pub(crate) core: Rc<Core>,
    pub(crate) settings: Rc<dyn Preferences>,
    pub(crate) composing: Rc<Composing>,
}

impl SendSettings for OwnSendSettings {
    fn tasks_enabled(&self) -> bool {
        self.settings.settings().tasks_enabled
    }

    fn undo_delay(&self) -> Duration {
        Duration::from_secs(self.settings.settings().undo_send.seconds().into())
    }

    fn signed(&self, draft: Draft) -> Draft {
        let settings = self.settings.settings();
        let accounts = self.composing.accounts.borrow().clone();
        with_outgoing(
            &self.core,
            &*self.settings,
            &settings,
            &accounts,
            |outgoing| outgoing.signed(draft),
        )
    }
}

/// The accounts, a calendar account too, in the sidebar's order.
pub(crate) async fn accounts(owned: &Owned, settings: &Settings) -> Result<Vec<Account>, FfiError> {
    let mut accounts = owned
        .core
        .read(mailrs_store::accounts::list_accounts)
        .await
        .map_err(FfiError::failed)?;
    // Stable, so accounts the person never placed keep the store's order.
    accounts.sort_by_key(|account| settings.account_rank(&account.email));
    owned.composing.accounts.replace(accounts.clone());
    Ok(accounts)
}

/// [`Outgoing`] over what the owner reads. An account's name is the one
/// the host knows, which in the GTK app may come from Gmail, else the one
/// its send-as addresses give, as the GTK app finds it before it asks.
pub(crate) fn with_outgoing<T>(
    core: &Core,
    host: &dyn Preferences,
    settings: &Settings,
    accounts: &[Account],
    read: impl FnOnce(&Outgoing) -> T,
) -> T {
    let names = |id: AccountId| {
        host.sender_name(id).or_else(|| {
            let account = accounts.iter().find(|a| a.id == id)?;
            settings.display_name(&account.email)
        })
    };
    read(&Outgoing {
        core,
        settings,
        accounts,
        names: &names,
    })
}

/// A blank draft for a request the person never wrote, from `from` when
/// that is one of the account's own addresses.
pub(crate) async fn request_draft(
    owned: &Owned,
    account_id: AccountId,
    from: &str,
) -> Result<Draft, FfiError> {
    let settings = owned.settings.settings();
    let accounts = accounts(owned, &settings).await?;
    Ok(with_outgoing(
        &owned.core,
        &*owned.settings,
        &settings,
        &accounts,
        |outgoing| outgoing.request_draft(account_id, from),
    ))
}

/// The draft a save in `account` replaces: the one this composer saved
/// there, if it did, else the one it opened on when that is in the same
/// account. Window state is not asked, so a message moved to another
/// account and back never asks a provider to replace a draft it does not
/// hold.
fn draft_to_replace(composer: &Composer, account: AccountId) -> Option<String> {
    composer.saving.latest(account).or_else(|| {
        (composer.base.account_id == account)
            .then(|| composer.base.draft_id.clone())
            .flatten()
    })
}

/// The message `data` describes, over what its composer keeps, as the GTK
/// composer collects its fields over its base draft.
///
/// The writer's default font, size and color, `defaults`, go into the words
/// that have none of their own, as the GTK composer writes them; the quote
/// keeps the look it arrived with.
fn collect(
    composer: &Composer,
    data: DraftData,
    outgoing: &Outgoing,
    defaults: &mailrs_client::richtext::TypeDefaults,
) -> Draft {
    let mut draft = composer.base.clone();
    draft.forwarded = composer.forwarding.borrow().clone();
    draft.send_at = composer.send_at.get();
    let from = outgoing
        .identities()
        .into_iter()
        .find(|i| i.account_id == data.account && i.address.email.eq_ignore_ascii_case(&data.from))
        .map(|i| i.address)
        .unwrap_or_else(|| Address {
            name: None,
            email: data.from.clone(),
        });
    draft.use_account(data.account, from);
    draft.draft_id = draft_to_replace(composer, draft.account_id);
    let people = |list: &[String]| {
        list.iter()
            .flat_map(|one| parse_recipients(one))
            .collect::<Vec<_>>()
    };
    draft.to = people(&data.to);
    draft.cc = people(&data.cc);
    draft.bcc = people(&data.bcc);
    draft.subject = data.subject.trim().to_string();
    match data.format {
        WritingFormat::Rich => {
            let mut rich = RichBody::from_html(&data.html);
            // A picture named by a `cid:` that no part of the message
            // carries goes out as nothing, not as a broken picture.
            let carried: Vec<&str> = data
                .attachments
                .iter()
                .filter_map(|file| file.content_id.as_deref())
                .collect();
            for block in &mut rich.blocks {
                block.spans.retain(|span| {
                    span.image.as_deref().is_none_or(|src| {
                        src.strip_prefix("cid:")
                            .is_none_or(|cid| carried.contains(&cid))
                    })
                });
            }
            draft.markdown = rich.to_markdown();
            draft.rich = (!rich.is_empty()).then(|| rich.with_defaults(defaults));
        }
        WritingFormat::Markdown => {
            draft.markdown = data.markdown;
            draft.rich = None;
        }
    }
    draft.sign = data.sign;
    draft.encrypt = data.encrypt;
    draft.receipt = data.receipt;
    draft.plain_only = data.plain_only;
    // The recipients choose the standard of an encrypted message, and the
    // sender's own holdings that of one only signed.
    draft.standard = composer.keys.standard(draft.encrypt);

    draft.attachments = data
        .attachments
        .into_iter()
        .map(|file| OutgoingAttachment {
            mime_type: if file.mime_type.trim().is_empty() {
                guessed_mime(&file.filename).to_string()
            } else {
                file.mime_type
            },
            filename: file.filename,
            data: file.data.into(),
            content_id: file.content_id,
        })
        .collect();
    draft
}

/// The media type a file name's extension names, for a file Swift sent
/// without one. The GTK composer asks GIO; this has no GIO, so it knows
/// the common types and falls back to the same `application/octet-stream`.
pub(crate) fn guessed_mime(filename: &str) -> &'static str {
    let extension = filename
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "md" => "text/markdown",
        "ics" => "text/calendar",
        "json" => "application/json",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

/// What stops `draft` going out now, in the words the GTK composer shows.
/// A promised file is not asked about: Swift has no question to put yet.
fn problems(draft: &Draft) -> Vec<String> {
    let asking = Asking {
        secret: draft.encrypt,
        attachments: false,
    };
    match compose::gate(draft, SendWhen::Now, mailrs_sync::now_millis(), asking) {
        Gate::Refuse(problem) => vec![problem],
        Gate::ConfirmReadable | Gate::ConfirmNoFile(_) | Gate::Send => Vec::new(),
    }
}

/// Waits for a save the composer is running, so what follows builds on
/// the draft it made.
async fn settled(composer: &Composer) {
    while let Some(running) = composer.saving.wait() {
        let _ = running.await;
    }
}

/// The identity `from` is, or the base it adds a suffix to, with the
/// suffix. None for an address no identity names: a masked one.
fn base_of<'a>(
    identities: &'a [compose::Identity],
    account: i64,
    from: &str,
) -> Option<(&'a compose::Identity, String)> {
    let mine = || identities.iter().filter(|i| i.account_id == account);
    mine()
        .find(|i| i.address.email.eq_ignore_ascii_case(from))
        .map(|i| (i, String::new()))
        .or_else(|| {
            mine()
                .filter_map(|i| {
                    i.suffixes
                        .suffix(&i.address.email, from)
                        .map(|suffix| (i, suffix.to_string()))
                })
                .max_by_key(|(i, _)| i.address.email.len())
        })
}

/// The From row's parts for `draft`, over the identities there are.
fn sender_of(identities: &[compose::Identity], draft: &DraftData) -> Result<FromRowData, FfiError> {
    if let Some((base, suffix)) = base_of(identities, draft.account, &draft.from) {
        return Ok(FromRowData {
            base: base.address.email.clone(),
            suffix,
            suffixes: base.suffixes.enabled(),
            masks: base.masks,
            masked: false,
            shown: draft.from.clone(),
        });
    }
    // An address none of the identities names came from a masked one made
    // for this message, which the account that makes them owns.
    let owner = identities
        .iter()
        .find(|i| i.account_id == draft.account && i.masks)
        .ok_or_else(|| FfiError::failed("the sender is not one of the account's addresses"))?;
    Ok(FromRowData {
        base: owner.address.email.clone(),
        suffix: String::new(),
        suffixes: false,
        masks: true,
        masked: true,
        shown: draft.from.clone(),
    })
}

/// Opens `draft` from the address that suits it: the one it names, else
/// the one its account last sent from, else the account's default. A
/// suffixed or masked address it names is kept.
fn open_from(
    outgoing: &Outgoing,
    last_sender: &BTreeMap<String, String>,
    draft: &mut Draft,
    fresh: bool,
) {
    let identities = outgoing.identities();
    let account_email = outgoing.account_email(draft.account_id);
    let last = last_sender
        .get(&account_email.to_lowercase())
        .map(String::as_str);
    // A message the writer starts has no address of its own to keep, so
    // the one the account last sent from comes before the default. A
    // reply keeps the address it was written to.
    let fresh_choice = fresh
        .then(|| {
            last.and_then(|last| {
                identities.iter().position(|i| {
                    i.account_id == draft.account_id && i.address.email.eq_ignore_ascii_case(last)
                })
            })
        })
        .flatten();
    let Some(at) = fresh_choice
        .or_else(|| compose::opening_identity(&identities, draft.account_id, &draft.from, last))
    else {
        return;
    };
    let chosen = &identities[at];
    let kept = chosen.address.email.eq_ignore_ascii_case(&draft.from.email)
        || chosen
            .suffixes
            .suffix(&chosen.address.email, &draft.from.email)
            .is_some()
        || compose::kept_mask(&identities, chosen, &draft.from, None).is_some();
    if !kept {
        draft.from = chosen.address.clone();
    }
}

/// `data` moved to the address `to`, with the signature of the one it
/// leaves swapped for the one it takes.
fn moved_to(data: DraftData, to: &str, template: &str, separator: bool) -> DraftData {
    let old = compose::expand_signature(template, &data.from);
    let new = compose::expand_signature(template, to);
    let (html, markdown) = match data.format {
        WritingFormat::Rich => {
            let body = RichBody::from_html(&data.html);
            let html = compose::swap_rich_signature(&body, &old, &new, separator)
                .map_or(data.html.clone(), |swapped| swapped.to_html());
            (html, data.markdown.clone())
        }
        WritingFormat::Markdown => (
            data.html.clone(),
            compose::restyle_signature(&data.markdown, &old, &new, separator),
        ),
    };
    DraftData {
        from: to.to_string(),
        html,
        markdown,
        ..data
    }
}

/// `draft` written as `to`, which is `draft` itself when it already is.
fn switched(draft: DraftData, to: WritingFormat) -> DraftData {
    if draft.format == to {
        // Format in a rich body styles the Markdown its plain lines hold.
        return match to {
            WritingFormat::Rich => crate::body::formatted(draft),
            WritingFormat::Markdown => draft,
        };
    }
    match to {
        WritingFormat::Markdown => DraftData {
            markdown: RichBody::from_html(&draft.html).to_markdown(),
            html: String::new(),
            format: to,
            ..draft
        },
        WritingFormat::Rich => DraftData {
            html: RichBody::from_markdown(&draft.markdown).to_html(),
            markdown: String::new(),
            format: to,
            ..draft
        },
    }
}

/// The message `id` of the conversation `to`, and what a reply or a
/// forward of it starts from.
async fn answering(
    core: &Rc<Core>,
    to: &ThreadKey,
    id: Option<&str>,
    forward: bool,
) -> Result<Answering, FfiError> {
    let thread = CoreThread::new(Rc::clone(core));
    let stored = thread
        .stored(to.account, to.thread_id.clone())
        .await
        .map_err(FfiError::failed)?;
    // With no message named, the newest one that is not a draft, which is
    // what the GTK window answers.
    let target = match id {
        Some(id) => stored.messages.iter().find(|m| m.id == id),
        None => mailrs_client::open_thread::reply_target(&stored.messages),
    }
    .cloned()
    .ok_or_else(|| FfiError::failed("the message is not in the conversation"))?;
    let id = target.id.as_str();
    let body = match stored.bodies.get(id) {
        Some(body) => Some(body.clone()),
        None => thread
            .bodies(to.account, vec![id.to_string()])
            .await
            .into_iter()
            .find_map(|(_, body)| body.ok()),
    };
    Answering::stored(to.account, stored.messages, target, body.as_ref(), forward)
        .ok_or_else(|| FfiError::Failed {
            reason: forwarding::not_loaded(),
        })
}

/// [`PenguinMail::respond`], with `words` in front of the quote when a
/// message action's program wrote them.
pub(crate) async fn respond_with(
    owned: &Rc<Owned>,
    kind: ReplyKindData,
    to: ThreadKey,
    message_id: Option<String>,
    words: Option<&str>,
) -> Result<DraftData, FfiError> {
    let kind = ReplyKind::from(kind);
    let settings = owned.settings.settings();
    let accounts = accounts(owned, &settings).await?;
    let forward = kind == ReplyKind::Forward;
    // A window showing this thread has what the engines opened.
    let shown = owned
        .open_threads()
        .iter()
        .find_map(|open| open.answering(&to, message_id.as_deref(), forward));
    let (answering, held) = match shown {
        Some(shown) => shown,
        None => (
            answering(&owned.core, &to, message_id.as_deref(), forward).await?,
            Vec::new(),
        ),
    };
    let mut draft = with_outgoing(
        &owned.core,
        &*owned.settings,
        &settings,
        &accounts,
        |outgoing| outgoing.answer(kind, &answering),
    );
    if let Some(words) = words {
        draft.begin_with(words);
    }
    let files = forwarding::files(&owned.core, &answering, held).await;
    draft.attachments.extend(files.attachments);
    let draft = with_outgoing(
        &owned.core,
        &*owned.settings,
        &settings,
        &accounts,
        |outgoing| {
            open_from(outgoing, &settings.last_sender, &mut draft, false);
            outgoing.signed(draft)
        },
    );
    let reply_to = ThreadKey {
        account: to.account,
        thread_id: to.thread_id,
        message_id: Some(answering.target.id.clone()),
    };
    let mut opened = owned.composing.open(draft, Some(reply_to));
    opened.notice = (!files.missing.is_empty()).then(|| files.missing.join("\n"));
    Ok(opened)
}

impl Owned {
    /// Opens a composer on `draft`, which the assistant wrote. One that was
    /// never saved gets the signature of the address it goes from; one the
    /// assistant saved already is left as it was written, signature and all.
    /// With nobody to open the composer the draft is dropped, and the reason
    /// goes to the log and to the caller.
    #[cfg(feature = "fake")]
    pub(crate) async fn compose_for_assistant(self: &Rc<Self>, draft: Draft) -> Result<(), String> {
        let settings = self.settings.settings();
        let known = accounts(self, &settings)
            .await
            .map_err(|err| err.to_string())?;
        self.open_for_assistant(&known, draft)
    }

    /// [`Owned::compose_for_assistant`] with the accounts already read.
    pub(crate) fn open_for_assistant(
        self: &Rc<Self>,
        known: &[Account],
        draft: Draft,
    ) -> Result<(), String> {
        let Some(listener) = self.composing.listener() else {
            tracing::warn!("no window to open the assistant's draft in; it is dropped");
            return Err(gettext("The app is closing."));
        };
        let draft = match draft.draft_id {
            Some(_) => draft,
            None => {
                let settings = self.settings.settings();
                with_outgoing(&self.core, &*self.settings, &settings, known, |outgoing| {
                    outgoing.signed(draft)
                })
            }
        };
        listener.compose(self.composing.open(draft, None));
        Ok(())
    }

    /// Asks Gmail for the send-as addresses of every account that is due,
    /// without making anyone wait: a composer opened later finds them.
    /// Due means a day since the last answer, so most calls ask nothing.
    pub(crate) fn refresh_send_as(self: &Rc<Self>, accounts: Vec<Account>) {
        for account in accounts {
            let owned = Rc::clone(self);
            self.tasks.spawner().spawn(Box::pin(async move {
                let settings = crate::owner::OwnerSettings(Rc::clone(&owned));
                if mailrs_client::add_account::added::refresh_send_as(
                    &owned.core,
                    &settings,
                    &account,
                )
                .await
                {
                    owned.accounts_changed();
                    owned.listener.changed(crate::EngineEvent::AccountsChanged);
                }
            }));
        }
    }
}

pub(crate) type Answer<T> = LocalBoxFuture<'static, Result<T, FfiError>>;

#[uniffi::export]
impl PenguinMail {
    /// A new message, signed, from the account Preferences sets for new
    /// messages, else `account`, the one on screen, else the first.
    pub async fn blank(&self, account: Option<i64>) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| {
                        let account = outgoing.account_for(AccountUse::NewMessages, account)?;
                        let mut draft = outgoing.blank(account);
                        open_from(outgoing, &settings.last_sender, &mut draft, true);
                        Some(outgoing.signed(draft))
                    },
                )
                .ok_or_else(|| FfiError::failed("no account sends mail"))?;
                Ok(owned.composing.open(draft, None))
            })
        })
        .await?
    }

    /// A new message, signed, to the one address `address`: New Message
    /// on a contact's page. The address is data from a server, so it is
    /// never read as a link: nothing in it can add a Cc, a Bcc, a subject
    /// or a body, and more than one address is refused. The account is
    /// chosen as for [`PenguinMail::blank`].
    pub async fn write_to(
        &self,
        account: Option<i64>,
        address: String,
    ) -> Result<DraftData, FfiError> {
        let to = compose::parse_recipients(&address);
        if to.len() != 1 {
            return Err(FfiError::failed("that is not one address"));
        }
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| {
                        let account = outgoing.account_for(AccountUse::NewMessages, account)?;
                        let mut draft = outgoing.blank(account);
                        draft.to = to;
                        open_from(outgoing, &settings.last_sender, &mut draft, true);
                        Some(outgoing.signed(draft))
                    },
                )
                .ok_or_else(|| FfiError::failed("no account sends mail"))?;
                Ok(owned.composing.open(draft, None))
            })
        })
        .await?
    }

    /// A new message, signed, filled in from a `mailto:` link: its
    /// recipients, subject and body, as the GTK window reads one. `uri`
    /// is the link, with or without its `mailto:`. The account is chosen
    /// as for [`PenguinMail::blank`].
    pub async fn mailto(&self, account: Option<i64>, uri: String) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let rest = uri.strip_prefix("mailto:").unwrap_or(&uri);
                let mailto = compose::parse_mailto(rest);
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| {
                        let account = outgoing.account_for(AccountUse::NewMessages, account)?;
                        let mut draft = outgoing.blank(account);
                        draft.take_mailto(mailto);
                        open_from(outgoing, &settings.last_sender, &mut draft, true);
                        Some(outgoing.signed(draft))
                    },
                )
                .ok_or_else(|| FfiError::failed("no account sends mail"))?;
                Ok(owned.composing.open(draft, None))
            })
        })
        .await?
    }

    /// A reply to, or a forward of, the message `message_id` of the
    /// conversation `to`, or its newest message that is not a draft when
    /// none is named, signed: quoted and addressed as the GTK window
    /// does, from the address it was written to.
    pub async fn respond(
        &self,
        kind: ReplyKindData,
        to: ThreadKey,
        message_id: Option<String>,
    ) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move { respond_with(&owned, kind, to, message_id, None).await })
        })
        .await?
    }

    /// Every address every account may send from, accounts in the
    /// sidebar's order and each account's own address first.
    pub async fn identities(&self) -> Result<Vec<Identity>, FfiError> {
        self.run(|owned| -> Answer<Vec<Identity>> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                owned.refresh_send_as(accounts.clone());
                let identities = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| outgoing.identities(),
                );
                Ok(identities
                    .into_iter()
                    .map(|i| Identity {
                        account: i.account_id,
                        email: i.address.email,
                        name: i.address.name,
                        default: i.default,
                        account_email: i.account_email,
                        suffixes: i.suffixes.enabled(),
                        masks: i.masks,
                    })
                    .collect())
            })
        })
        .await?
    }

    /// Why `draft` cannot be sent as it is, in sentences to show; empty
    /// when nothing stops it.
    pub async fn check(&self, draft: DraftData) -> Result<Vec<String>, FfiError> {
        self.run(move |owned| -> Answer<Vec<String>> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let composer = owned.composing.writable(&draft)?;
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| collect(&composer, draft, outgoing, &settings.compose_defaults),
                );
                Ok(problems(&draft))
            })
        })
        .await?
    }

    /// Saves `draft` into the account's Drafts, over the draft its
    /// composer saved last, and gives back what that made. A save
    /// while another of the same composer runs waits for it, so the two
    /// make one draft. The error's reason is the sentence to show.
    pub async fn save(&self, draft: DraftData) -> Result<SavedDraftData, FfiError> {
        self.run(move |owned| -> Answer<SavedDraftData> {
            Box::pin(async move {
                let composer = owned.composing.writable(&draft)?;
                settled(&composer).await;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                // The accounts read awaits, and another save may have
                // started meanwhile.
                settled(&composer).await;
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| collect(&composer, draft, outgoing, &settings.compose_defaults),
                );
                composer.saving.began(draft.account_id);
                let saved = mailrs_client::protection::saving::save(
                    &owned.core,
                    &draft,
                    // What the writer meant, not what Encrypt shows now: it
                    // turns itself off when a recipient has no key, and the
                    // message must still not go to Drafts readable.
                    composer.secret.get() || draft.encrypt,
                    draft.standard,
                )
                .await;
                let made = saved.as_ref().ok().map(|saved| saved.draft.draft_id.as_str());
                let gone =
                    composer
                        .saving
                        .landed(draft.account_id, draft.draft_id.as_deref(), made);
                saving::delete(&owned.core, gone);
                let saved = saved.map_err(|reason| FfiError::Failed { reason })?;
                // A composer that closed meanwhile holds no draft.
                if owned.composing.composers.borrow().contains_key(&composer.id) {
                    let key = editing::key(draft.account_id, &saved.draft.message_id);
                    owned.composing.editing.follow(&composer, key);
                }
                if saved.unscheduled {
                    composer.send_at.set(None);
                }
                Ok(SavedDraftData {
                    draft_id: saved.draft.draft_id,
                    unscheduled: saved
                        .unscheduled
                        .then(mailrs_client::drafts::unscheduled_line),
                })
            })
        })
        .await?
    }

    /// The hour of the Send Later message in `composer` came with the
    /// composer open: what to say, or none when nothing waited on it.
    pub async fn hour_passed(&self, composer: u64) -> Result<Option<String>, FfiError> {
        self.run(move |owned| -> Answer<Option<String>> {
            Box::pin(async move {
                Ok(owned
                    .composing
                    .hour_passed(composer, mailrs_sync::now_millis()))
            })
        })
        .await?
    }

    /// The writer threw `draft` away: every draft its composer saved goes,
    /// one a save still running makes included. A draft the composer
    /// opened on stays, since it was not this composer's to delete.
    pub async fn discard(&self, draft: DraftData) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                if let Some(composer) = owned.composing.close(draft.composer) {
                    saving::delete(&owned.core, composer.saving.discard());
                }
                Ok(())
            })
        })
        .await?
    }

    /// Writes `file`, attached to the draft of `composer`, to a scratch
    /// copy for Quick Look: its path, or why it cannot be shown. The copy
    /// holds the bytes the draft carries, even when the file on disk
    /// changed since. It goes when Swift forgets it or the composer closes.
    pub async fn preview_draft_file(
        &self,
        composer: u64,
        file: AttachmentFile,
    ) -> Result<PreviewData, FfiError> {
        self.run(move |owned| -> Answer<PreviewData> {
            Box::pin(async move {
                let open = owned.composing.composers.borrow().get(&composer).cloned();
                let open = open.ok_or(FfiError::Closed)?;
                let (dir, name) = (owned.previews.clone(), file.filename.clone());
                let written = owned
                    .core
                    .call(async move {
                        Ok::<_, anyhow::Error>(
                            tokio::task::spawn_blocking(move || {
                                mailrs_client::attachments::scratch::write(&dir, &name, &file.data)
                            })
                            .await??,
                        )
                    })
                    .await;
                let path = match written {
                    Ok(path) => path,
                    Err(err) => {
                        return Ok(PreviewData::Failed {
                            line: with_reason(
                                &gettext("Could not open {file}: {reason}"),
                                &err,
                                &[("file", &file.filename)],
                            ),
                        });
                    }
                };
                // A composer closed while the copy was written takes it along.
                if !owned.composing.composers.borrow().contains_key(&composer) {
                    let _ = std::fs::remove_file(&path);
                    return Err(FfiError::Closed);
                }
                open.scratch.kept(path.clone(), false);
                Ok(PreviewData::File {
                    path: path.to_string_lossy().into_owned(),
                })
            })
        })
        .await?
    }

    /// The forwarded original of `draft` as the composer shows it under
    /// the editor, read-only and as it will go out; none once the writer
    /// took it out, or when the message forwards nothing.
    pub async fn forwarded_page(&self, draft: DraftData, dark: bool) -> Result<Option<String>, FfiError> {
        self.run(move |owned| -> Answer<Option<String>> {
            Box::pin(async move {
                let open = owned.composing.composers.borrow().get(&draft.composer).cloned();
                let open = open.ok_or(FfiError::Closed)?;
                let parts: Vec<OutgoingAttachment> = draft
                    .attachments
                    .into_iter()
                    .map(|file| OutgoingAttachment {
                        mime_type: file.mime_type,
                        filename: file.filename,
                        data: file.data.into(),
                        content_id: file.content_id,
                    })
                    .collect();
                let forwarding = open.forwarding.borrow();
                Ok(forwarding
                    .as_ref()
                    .map(|f| compose::forwarded_page(f, &parts, dark)))
            })
        })
        .await?
    }

    /// Do Not Forward the Original: the message goes without it from the
    /// next save on. Answers the line that offers Undo, or none when there
    /// was nothing to take out.
    pub async fn drop_forwarded(&self, composer: u64) -> Result<Option<String>, FfiError> {
        self.run(move |owned| -> Answer<Option<String>> {
            Box::pin(async move {
                let open = owned.composing.composers.borrow().get(&composer).cloned();
                let open = open.ok_or(FfiError::Closed)?;
                let taken = open.forwarding.borrow_mut().take();
                Ok(taken.map(|original| {
                    open.dropped.replace(Some(original));
                    compose::forward_removed_line()
                }))
            })
        })
        .await?
    }

    /// Undo after Do Not Forward the Original: the original goes out with
    /// the message again. False when nothing was taken out.
    pub async fn restore_forwarded(&self, composer: u64) -> Result<bool, FfiError> {
        self.run(move |owned| -> Answer<bool> {
            Box::pin(async move {
                let open = owned.composing.composers.borrow().get(&composer).cloned();
                let open = open.ok_or(FfiError::Closed)?;
                let back = open.dropped.borrow_mut().take();
                let restored = back.is_some();
                if back.is_some() {
                    open.forwarding.replace(back);
                }
                Ok(restored)
            })
        })
        .await?
    }

    /// Deletes the scratch copy at `path` once Quick Look closed. Only a
    /// copy this composer wrote goes.
    pub async fn forget_draft_preview(&self, composer: u64, path: String) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                let open = owned.composing.composers.borrow().get(&composer).cloned();
                if let Some(open) = open {
                    open.scratch.forget(std::path::Path::new(&path));
                }
                Ok(())
            })
        })
        .await?
    }

    /// Lets the composer of `draft` go, keeping every draft it saved, as
    /// closing a composer window after its last save does.
    pub async fn close_composer(&self, draft: DraftData) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned.composing.close(draft.composer);
                Ok(())
            })
        })
        .await?
    }

    /// `draft` going out from `from` of `account` instead: the signature
    /// of the address it came from gives way to the new one's, as the GTK
    /// composer swaps it. A signature the writer edited stays as they
    /// left it, and so does everything else they wrote.
    pub async fn change_from(
        &self,
        draft: DraftData,
        account: i64,
        from: String,
    ) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let (old, new) = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| {
                        (
                            outgoing.signature(draft.account, &draft.from),
                            outgoing.signature(account, &from),
                        )
                    },
                );
                let (html, markdown) = match draft.format {
                    WritingFormat::Rich => {
                        let body = RichBody::from_html(&draft.html);
                        let html = compose::swap_rich_signature(
                            &body,
                            &old,
                            &new,
                            settings.signature_separator,
                        )
                        .map_or(draft.html.clone(), |swapped| swapped.to_html());
                        (html, draft.markdown.clone())
                    }
                    WritingFormat::Markdown => (
                        draft.html.clone(),
                        compose::restyle_signature(
                            &draft.markdown,
                            &old,
                            &new,
                            settings.signature_separator,
                        ),
                    ),
                };
                Ok(DraftData {
                    account,
                    from,
                    html,
                    markdown,
                    ..draft
                })
            })
        })
        .await?
    }

    /// Sends `draft` as it was written, after the Undo Send delay the
    /// settings give. The [`SendListener`] hears what becomes of it.
    /// The From row's parts for `draft`: the address the menu is on, the
    /// suffix added to it, and whether the message goes out from a masked
    /// address made for it.
    pub async fn sender(&self, draft: DraftData) -> Result<FromRowData, FfiError> {
        self.run(move |owned| -> Answer<FromRowData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let identities = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| outgoing.identities(),
                );
                sender_of(&identities, &draft)
            })
        })
        .await?
    }

    /// The message from the address the base `draft` is on takes with
    /// `suffix` added, or from the base itself for none. A suffix the
    /// address does not allow is refused in words.
    pub async fn use_suffix(
        &self,
        draft: DraftData,
        suffix: String,
    ) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let identities = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| outgoing.identities(),
                );
                let (base, _) =
                    base_of(&identities, draft.account, &draft.from).ok_or_else(|| {
                        FfiError::failed(gettext(
                            "Choose a sender and enter a permitted address suffix.",
                        ))
                    })?;
                let address = base
                    .suffixes
                    .address(&base.address, suffix.trim())
                    .ok_or_else(|| {
                        FfiError::failed(gettext(
                            "Choose a sender and enter a permitted address suffix.",
                        ))
                    })?;
                Ok(moved_to(
                    draft,
                    &address.email,
                    &base.signature,
                    settings.signature_separator,
                ))
            })
        })
        .await?
    }

    /// Makes a masked address for the first recipient's site and moves the
    /// message to it. The subject goes with it as the note, so Hide My
    /// Email says where the address was given out.
    pub async fn make_masked_address(&self, draft: DraftData) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                let identities = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| outgoing.identities(),
                );
                let chosen = base_of(&identities, draft.account, &draft.from)
                    .map(|(identity, _)| identity)
                    .or_else(|| {
                        identities
                            .iter()
                            .find(|i| i.account_id == draft.account && i.masks)
                    })
                    .filter(|identity| identity.masks)
                    .cloned()
                    .ok_or_else(|| {
                        FfiError::failed(fill(
                            &gettext("Could not make a masked address: {reason}"),
                            &[("reason", &gettext("this account makes none"))],
                        ))
                    })?;
                let to: Vec<Address> = draft
                    .to
                    .iter()
                    .flat_map(|one| parse_recipients(one))
                    .collect();
                let (site, note) = (compose::masked_site(&to), draft.subject.trim().to_string());
                let gmail = owned.core.gmail_settings();
                let account = chosen.account_id;
                let made = owned
                    .core
                    .call(async move { gmail.create_masked_address(account, &site, &note).await })
                    .await
                    .map_err(|err| {
                        FfiError::failed(fill(
                            &gettext("Could not make a masked address: {reason}"),
                            &[("reason", &err.to_string())],
                        ))
                    })?;
                Ok(moved_to(
                    draft,
                    &made.email,
                    &chosen.signature,
                    settings.signature_separator,
                ))
            })
        })
        .await?
    }

    /// The message written the other way: its styles as Markdown source,
    /// or its Markdown styled. The words stay.
    pub async fn switch_format(
        &self,
        draft: DraftData,
        to: WritingFormat,
    ) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                Ok(switched(draft, to))
            })
        })
        .await?
    }

    /// The times Send Later offers beside Choose a Time.
    pub fn send_later_choices(&self) -> Vec<LaterChoice> {
        let now = chrono::Local::now();
        mailrs_client::format::send_later_presets(now)
            .into_iter()
            .filter_map(|(key, label)| {
                let at = mailrs_client::format::send_later_at(key, now)?;
                Some(LaterChoice { label, at })
            })
            .collect()
    }

    /// Sends the message, now or at a time. `answer` is what the writer
    /// said to the question the last call asked, if it asked one.
    pub async fn send(
        &self,
        draft: DraftData,
        when: SendWhenData,
        answer: Option<SendAnswer>,
    ) -> Result<SendOutcome, FfiError> {
        self.run(move |owned| -> Answer<SendOutcome> {
            Box::pin(async move {
                let composer = owned.composing.writable(&draft)?;
                let key = draft.composer;
                match answer {
                    Some(SendAnswer::SendAnyway) => composer.file_answered.set(true),
                    Some(SendAnswer::SendReadable) => composer.secret.set(false),
                    None => {}
                }
                settled(&composer).await;
                let settings = owned.settings.settings();
                let accounts = accounts(&owned, &settings).await?;
                settled(&composer).await;
                let draft = with_outgoing(
                    &owned.core,
                    &*owned.settings,
                    &settings,
                    &accounts,
                    |outgoing| collect(&composer, draft, outgoing, &settings.compose_defaults),
                );
                let when = SendWhen::from(when);
                match step(
                    &composer,
                    &draft,
                    when,
                    mailrs_sync::now_millis(),
                    settings.check_attachments,
                ) {
                    Step::Refuse(problem) => {
                        return Ok(SendOutcome::Refused {
                            problems: vec![problem],
                        });
                    }
                    Step::Ask(question) => return Ok(SendOutcome::Ask { question }),
                    Step::Go => {}
                }
                // The sent message's own draft goes with the send; the ones
                // its saves left in other accounts are this composer's to
                // delete.
                // A second Send pressed while this one waited holds the
                // composer too, and only one of them may send.
                match owned.composing.close(key) {
                    Some(open) if Rc::ptr_eq(&open, &composer) => {}
                    _ => return Err(FfiError::failed("that composer is closed")),
                }
                saving::delete(&owned.core, composer.saving.left(draft.account_id));
                // The next message of this account starts from the address
                // this one went from.
                if let Some(account) = accounts.iter().find(|a| a.id == draft.account_id) {
                    owned.change_settings(mailrs_client::settings::Change::LastSender {
                        account: account.email.clone(),
                        email: draft.from.email.clone(),
                    });
                }
                let window: Rc<dyn SendNotices> = owned.composing.clone();
                owned
                    .sending
                    .send_for(draft, when, Signature::AsWritten, window);
                Ok(SendOutcome::Handed)
            })
        })
        .await?
    }

    /// Calls back the message [`SendListener::queued`] named by `token`,
    /// while it is still inside its delay; the listener then hears it
    /// `undone`. False once it went or was called back already.
    pub async fn undo_send(&self, token: u64) -> Result<bool, FfiError> {
        self.run(move |owned| -> Answer<bool> {
            Box::pin(async move {
                let held = owned.composing.held.borrow_mut().remove(&token);
                Ok(held.is_some_and(|held| owned.sending.undo(held)))
            })
        })
        .await?
    }

    /// Hands every message still inside its Undo delay to the outbox, for
    /// an app about to quit, and answers once each has gone or waits there,
    /// after [`mailrs_client::sending::QUIT_PATIENCE`] at most. Swift saves
    /// its open composers first.
    pub async fn prepare_to_quit(&self) -> Result<QuitOutcome, FfiError> {
        self.run(move |owned| -> Answer<QuitOutcome> {
            Box::pin(async move {
                // A delete or a move whose Undo is still up goes out first.
                crate::calendar::commit_all(&owned).await;
                owned.let_all_deletes_go();
                let mut unkept = owned.sending.flush_for_quit().await.into_iter();
                let Some(first) = unkept.next() else {
                    owned.update_quits().await;
                    return Ok(QuitOutcome::Ready);
                };
                let reason = first.problem().to_string();
                first.hand_back();
                unkept.for_each(Unkept::hand_back);
                Ok(QuitOutcome::KeptOpen { reason })
            })
        })
        .await?
    }

    /// Sets who hears of the messages Swift sends, in place of any before.
    pub fn on_sending(&self, listener: Arc<dyn SendListener>) {
        self.post(move |owned| {
            owned.composing.listener.replace(Some(listener));
        });
    }
}

impl PenguinMail {
    /// The assistant's way in, for this crate's tests: a message with
    /// `subject` from `account`, saved or not, opened in a composer.
    #[cfg(feature = "fake")]
    pub async fn assistant_composes(
        &self,
        account: i64,
        subject: String,
        saved: bool,
    ) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let known = accounts(&owned, &settings).await?;
                let mut draft =
                    with_outgoing(&owned.core, &*owned.settings, &settings, &known, |o| {
                        o.blank(account)
                    });
                draft.subject = subject;
                draft.markdown = "Hello".into();
                if saved {
                    draft.draft_id = Some("assistant-draft".into());
                }
                owned
                    .compose_for_assistant(draft)
                    .await
                    .map_err(|reason| FfiError::Failed { reason })
            })
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::{Composing, WritingFormat, guessed_mime, quit_patience_seconds, scheduled_line};
    use mailrs_client::compose::Draft;
    use mailrs_client::settings::ComposeFormat;
    use mailrs_domain::Address;

    #[test]
    fn the_suggestions_are_read_again_for_a_new_window_and_for_new_mail() {
        let composing = Composing::default();
        // A list that was read.
        composing.people.found_for_test();
        assert!(!composing.people.is_stale());
        composing.open(a_ready_draft(), None);
        assert!(
            composing.people.is_stale(),
            "a new composer reads the list again"
        );
        composing.people.found_for_test();
        composing
            .people
            .heard(&mailrs_domain::ChangeEvent::NewMail {
                account_id: 1,
                message_ids: Vec::new(),
            });
        assert!(composing.people.is_stale(), "new mail brings new people");
        composing.people.found_for_test();
        composing
            .people
            .heard(&mailrs_domain::ChangeEvent::LabelsChanged { account_id: 1 });
        assert!(!composing.people.is_stale(), "other news leaves the list");
    }

    #[test]
    fn a_save_replaces_only_a_draft_its_account_holds() {
        use super::draft_to_replace;
        let composer = Composing::default();
        let mut draft = a_ready_draft();
        draft.draft_id = Some("a0".into());
        let data = composer.open(draft, None);
        let held = composer.composer(&data).unwrap();
        // Saved once in the other account, then moved back.
        held.saving.began(2);
        held.saving.landed(2, None, Some("b1"));
        assert_eq!(draft_to_replace(&held, 2).as_deref(), Some("b1"));
        assert_eq!(draft_to_replace(&held, 1).as_deref(), Some("a0"));
        assert_eq!(
            draft_to_replace(&held, 3),
            None,
            "a third account holds none"
        );
    }

    #[test]
    fn a_scheduled_message_says_when_it_goes() {
        let at = mailrs_sync::now_millis() + 3 * 24 * 3_600_000;
        let said = scheduled_line(at);
        assert!(said.starts_with("Scheduled to send "), "{said}");
        assert!(said.len() > "Scheduled to send ".len(), "{said}");
    }

    fn a_ready_draft() -> Draft {
        let mut draft = Draft::new(
            1,
            Address {
                name: None,
                email: "me@example.com".into(),
            },
        );
        draft.to = vec![Address {
            name: None,
            email: "ann@example.com".into(),
        }];
        draft.markdown = "Hello".into();
        draft
    }

    #[test]
    fn an_encrypted_draft_whose_key_went_missing_asks_before_going_readable() {
        use super::{SendQuestionKind, Step, step};
        use mailrs_client::compose::SendWhen;
        let composer = Composing::default();
        let mut draft = a_ready_draft();
        draft.encrypt = true;
        let data = composer.open(draft.clone(), None);
        let held = composer.composer(&data).unwrap();
        // Encrypt went off because a recipient lost their key, while the
        // writer still means the message to be secret.
        draft.encrypt = false;
        *held.unreadable.borrow_mut() = "Ann has no key.".into();
        let Step::Ask(question) = step(&held, &draft, SendWhen::Now, 0, false) else {
            panic!("a readable send of a secret message is asked about");
        };
        assert_eq!(question.kind, SendQuestionKind::Readable);
        assert!(question.detail.ends_with("Ann has no key."), "{question:?}");
        held.secret.set(false);
        assert_eq!(step(&held, &draft, SendWhen::Now, 0, false), Step::Go);
    }

    #[test]
    fn a_draft_opens_with_the_options_it_was_saved_with() {
        let mut draft = Draft::new(
            1,
            Address {
                name: None,
                email: "me@example.com".into(),
            },
        );
        draft.sign = true;
        draft.encrypt = true;
        draft.receipt = true;
        draft.plain_only = true;
        draft.send_at = Some(1_900_000_000_000);
        draft.markdown = "**hi**".into();
        let data = Composing::default().open_in(draft, None, ComposeFormat::Markdown);
        assert!(data.sign && data.encrypt && data.receipt && data.plain_only);
        assert_eq!(data.send_at, Some(1_900_000_000_000));
        assert_eq!(data.format, WritingFormat::Markdown);
        assert_eq!(data.markdown, "**hi**");
        assert!(data.html.is_empty());
        assert!(data.locked.is_none());
    }

    #[test]
    fn the_quit_waits_as_long_as_sending_does() {
        assert_eq!(
            u64::from(quit_patience_seconds()),
            mailrs_client::sending::QUIT_PATIENCE.as_secs()
        );
    }

    #[test]
    fn a_file_without_a_type_gets_one_from_its_extension() {
        assert_eq!(guessed_mime("Report.PDF"), "application/pdf");
        assert_eq!(guessed_mime("photo.jpeg"), "image/jpeg");
        assert_eq!(guessed_mime("archive.unknown"), "application/octet-stream");
        assert_eq!(guessed_mime("no-extension"), "application/octet-stream");
    }
}
