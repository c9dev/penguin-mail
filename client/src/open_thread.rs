//! The thread on screen, as plain data: its messages and their bodies,
//! what the reader opened and allowed, and what the engine and the model
//! made of it. The conversation view draws one; the thread run and the
//! engine run read and change it, and their tests build one without a
//! widget.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use mailrs_domain::{AccountId, Address, FlagColor, MessageBody, MessageMeta, Role, Target};

use crate::protection::run::{Claimed, Installed};
use crate::protection::{self, Engine, Mark};
use crate::translation::{Body, Language, Prose};

mod bookings;
pub mod core_thread;
mod inline;
pub mod links;
pub mod loose;
pub mod menus;
mod page;
pub mod pictures;
pub mod queued;
mod receipt;
pub mod run;
pub mod scripts;
pub mod source;
pub mod translation_card;
mod warnings;

use crate::inline::InlineImage;
pub use loose::{Loose, Origin, Parsed};
#[cfg(test)]
pub use page::Document;
pub use page::{Article, Cleaned, Drawing, Page, ToClean};
pub use queued::Unsent;

/// One message in the reader's language, kept for as long as the thread
/// stays open. It never reaches the store: it is text the model derived,
/// and tomorrow's model would write it differently.
pub struct Translation {
    /// The language requested when these words were translated.
    pub into: String,
    /// The language it arrived in, when the words said which.
    pub from: Option<Language>,
    /// The body with its prose translated, beside the one that arrived
    /// rather than in place of it.
    pub body: Arc<MessageBody>,
    /// The body the words were translated from. A translation of a body
    /// the thread no longer holds says nothing about the one it holds.
    pub arrived: Arc<MessageBody>,
    /// The translated HTML after cleaning, which is what the page draws.
    /// `None` for a message with no HTML part.
    pub clean: Option<Cleaned>,
    /// Set when the message was too long and only its start was
    /// translated.
    pub cut: bool,
    /// Whether the page shows this rather than what arrived. The window
    /// turns it over when the reader asks for the original back.
    pub shown: bool,
}

/// What a question about loading a thread's remote pictures was asked
/// about: the thread, its senders and its messages, and which of those the
/// engine had decrypted. The answer holds only while all of it is the same,
/// so a new participant, another thread, or words that were still encrypted
/// never inherit the answer to an older question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagesAsked {
    pub target: Target,
    pub senders: Vec<String>,
    pub messages: Vec<String>,
    pub decrypted: Vec<String>,
}

/// How far the body of a message to answer has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyState {
    /// Not here yet.
    Loading,
    Loaded,
    /// It did not come, and is not asked for again.
    Failed,
}

/// What a reply or a forward starts from, read off the open thread.
pub struct Answering {
    pub account_id: AccountId,
    pub target: MessageMeta,
    pub delivered_to: Vec<String>,
    /// The original's `Reply-To` addresses.
    pub reply_to: Vec<Address>,
    /// The words to quote.
    pub text: String,
    pub html: Option<String>,
    pub thread: Vec<MessageMeta>,
    /// The files a forward sends on, each with its place in the message's
    /// list of files, which the files an engine opened are numbered by.
    pub attachments: Vec<(usize, mailrs_domain::Attachment)>,
    /// Whether the message arrived encrypted, which makes the new message
    /// start with Encrypt on. The composer then asks before it sends the
    /// quote in the clear to somebody it cannot encrypt to.
    pub secret: bool,
}

impl Answering {
    /// What a reply to `target` starts from when its thread is not on
    /// screen. An encrypted message has only ciphertext to give here, so
    /// nothing of it is quoted.
    pub fn off_screen(target: MessageMeta, thread: Vec<MessageMeta>, body: &MessageBody) -> Self {
        let secret = protection::ciphertext(body);
        Answering {
            account_id: target.account_id,
            delivered_to: body.provenance.delivery_addresses().to_vec(),
            reply_to: body.provenance.reply_to.clone().unwrap_or_default(),
            text: match secret {
                true => String::new(),
                false => crate::compose::quoted_body_text(body),
            },
            html: None,
            thread,
            attachments: Vec::new(),
            secret,
            target,
        }
    }

    /// What a reply to, or with `forward` a forward of, `target` starts
    /// from, given its body when that came. `secret` says the message
    /// arrived encrypted.
    fn of(
        account_id: AccountId,
        thread: Vec<MessageMeta>,
        target: MessageMeta,
        body: Option<&MessageBody>,
        forward: bool,
        secret: bool,
    ) -> Self {
        Answering {
            account_id,
            delivered_to: body
                .map(|b| b.provenance.delivery_addresses().to_vec())
                .unwrap_or_default(),
            reply_to: body
                .and_then(|b| b.provenance.reply_to.clone())
                .unwrap_or_default(),
            text: match body {
                Some(body) => crate::compose::quoted_body_text(body),
                None => target.snippet.clone(),
            },
            // A forward keeps the original's HTML and its files, so what
            // goes out is the message that arrived.
            html: body.filter(|_| forward).and_then(|body| body.html.clone()),
            attachments: body
                .filter(|_| forward)
                .map(|body| {
                    body.files_to_carry()
                        .into_iter()
                        .map(|i| (i, body.attachments[i].clone()))
                        .collect()
                })
                .unwrap_or_default(),
            secret,
            thread,
            target,
        }
    }

    /// As [`OpenThread::answering`], for a message no window shows, from
    /// what the store and the server hold of it. `None` for a forward with
    /// no body. Ciphertext is not quoted.
    pub fn stored(
        account_id: AccountId,
        thread: Vec<MessageMeta>,
        target: MessageMeta,
        body: Option<&MessageBody>,
        forward: bool,
    ) -> Option<Self> {
        if forward && body.is_none() {
            return None;
        }
        let secret = body.is_some_and(protection::ciphertext);
        let mut answering = Self::of(account_id, thread, target, body, forward, secret);
        if secret && !forward {
            answering.text.clear();
        }
        Some(answering)
    }
}

/// Everything shown for one open thread.
pub struct OpenThread {
    pub account_id: AccountId,
    pub thread_id: String,
    pub subject: String,
    pub messages: Vec<MessageMeta>,
    /// Missing entries are still loading; `Err` holds why a body failed.
    /// A body is shared with whoever reads it, and its identity says
    /// whether a cleaned copy or an article was made from it.
    pub bodies: HashMap<String, Result<Arc<MessageBody>, String>>,
    pub expanded: HashSet<String>,
    pub images_allowed: bool,
    /// The global Always setting also covers senders who join later.
    pub images_always_allowed: bool,
    /// Set when the view shows one message of the thread, not all of it.
    pub only_message: Option<String>,
    pub me: Vec<String>,
    /// Whether the person gets mail at more than one address, so "me" in a
    /// recipient list also says which one.
    pub several_addresses: bool,
    /// The pictures each message names by `cid:`, by content id, once they
    /// have arrived. A message missing here is still waiting for them.
    pub inline_images: HashMap<String, HashMap<String, InlineImage>>,
    /// How many times a message's pictures were replaced, which goes into
    /// the address the page asks for each by. See [`inline`].
    image_versions: HashMap<String, u32>,
    /// Pictures for the attachment rows: Gmail's attachment id to a small
    /// `data:` URI. Shared across the thread, since an id is unique.
    pub thumbnails: HashMap<String, String>,
    /// Files the engine cut out of a signed or encrypted message, by
    /// message id, in the order that message's attachment list gives them.
    /// For an encrypted message Gmail holds only the ciphertext, so these
    /// bytes are the only copy, and they live no longer than this window.
    pub opened_files: HashMap<String, Vec<Vec<u8>>>,
    /// The messages that arrived encrypted and were opened here. A reply
    /// to one starts encrypted.
    pub sealed: HashSet<String>,
    /// Contact photos by lower-case sender address, as `data:` URIs shared
    /// with the photo cache. A sender with none keeps the initials avatar.
    pub photos: crate::render::Photos,
    /// Lower-case sender addresses whose every message in this thread
    /// passed DMARC on the account's server, which may show a sender logo.
    pub checked_senders: HashSet<String>,
    /// Set once the user unsubscribed from this thread's list.
    pub unsubscribed: bool,
    /// What the engine made of each protected message in this thread, by
    /// message id, once it has run. It stays here so redrawing the thread
    /// never asks again, and so the card survives the body being replaced
    /// by the one that was inside the encryption.
    pub marks: HashMap<String, Mark>,
    /// Set by a front end that reads none of the sender warning's links.
    pub bare_warnings: bool,
    /// The protected messages an engine run has claimed. Either engine may
    /// hold a pinentry in front of the person for as long as they take,
    /// and asking about one message twice would put up two of them.
    pub asked: HashSet<String>,
    /// Held by the engine run that is asking. A second run waits here, so
    /// the thread has one pinentry up at a time.
    pub engine_turn: Rc<futures::lock::Mutex<()>>,
    /// The flag colour chosen here, when the thread is flagged.
    pub flag_color: Option<FlagColor>,
    /// Read marks for mail that went on the page while the person was not
    /// looking at it.
    pub unseen: RefCell<Vec<Target>>,
    /// The messages whose inline pictures are here or on their way.
    pub inline_asked: RefCell<HashSet<String>>,
    /// The offer last put on the translation card, and the message it is
    /// about. The same offer is not put up again, since the person may
    /// have pressed its button.
    pub offered: RefCell<Option<run::Offer>>,
    /// The invitation last read for the card, and the message it came in.
    /// The same one is not read again, for the same reason.
    pub invitation_read: RefCell<Option<Option<(String, String)>>>,
    /// Messages translated in this window, by message id. They go no
    /// further than this: a translation is text a model derived, and
    /// tomorrow's model would write it differently.
    pub translations: HashMap<String, Translation>,
    /// Set when the pane shows a queued message rather than a Gmail
    /// thread: what it says above the message, and which buttons.
    pub queued: Option<Unsent>,
    /// Set when the pane shows a message from its own bytes, in no
    /// mailbox: the bytes themselves, and where they came from.
    pub loose: Option<Loose>,
    /// The message the event card sits in, which keeps a place for it in
    /// the page. `None` while the card is down.
    invitation_at: Option<String>,
    /// The message the receipt card asks about, and whether its answer is
    /// on its way. `None` while the card is down.
    receipt_card: Option<(String, bool)>,
    /// The booking and account cards, and the message they sit in. `None`
    /// while there are none.
    cards: Option<(String, Vec<crate::render::cards::Card>)>,
    /// The messages whose receipt card was answered while this thread
    /// was open. A store read that started before the answer was kept
    /// still says "not answered", and must not bring the card back.
    receipts_answered: HashSet<String>,
    /// The read receipts in the thread checked against the person's Sent
    /// mail, by message id: true for one that answers a message there.
    /// Only those draw as a line.
    reports: HashMap<String, bool>,
    /// The sender warnings, by message id.
    warnings: HashMap<String, crate::sender_warning::Warned>,
    /// Addresses, in lower case, the reader said they know while this
    /// thread was open.
    said_known: HashSet<String>,
    /// The cleaned HTML of each body the page draws, by message id.
    cleaned: HashMap<String, page::Cleaned>,
    /// How much of the sender's design the page draws.
    drawing: page::Drawing,
    /// The articles last built, and what the page on screen holds.
    drawn: page::Drawn,
    /// Whether the newest body offers a way off the list, kept with the
    /// body it was read from, since the header asks on every draw and a
    /// link in the body takes a search of it to find.
    unsubscribe_offered: std::cell::RefCell<Option<(std::sync::Weak<MessageBody>, bool)>>,
}

/// The message a reply to the conversation answers: the newest one that is
/// not a draft. The window and the Mac composer's core both answer this one.
pub fn reply_target(messages: &[MessageMeta]) -> Option<&MessageMeta> {
    messages.iter().rev().find(|m| !m.in_role(Role::Drafts))
}

impl OpenThread {
    /// A thread as the store first shows it: `messages` oldest first and
    /// the bodies already fetched. Unread messages and the newest one
    /// start open; nothing has been allowed, claimed or translated yet.
    pub fn new(
        target: &Target,
        subject: String,
        messages: Vec<MessageMeta>,
        bodies: HashMap<String, MessageBody>,
        me: Vec<String>,
    ) -> OpenThread {
        let mut expanded: HashSet<String> = messages
            .iter()
            .filter(|m| m.is_unread())
            .map(|m| m.id.clone())
            .collect();
        if let Some(last) = messages.last() {
            expanded.insert(last.id.clone());
        }
        OpenThread {
            account_id: target.account_id,
            thread_id: target.thread_id.clone(),
            subject,
            messages,
            bodies: bodies
                .into_iter()
                .map(|(id, body)| (id, Ok(Arc::new(body))))
                .collect(),
            expanded,
            images_allowed: false,
            images_always_allowed: false,
            only_message: target.message_id.clone(),
            me,
            several_addresses: false,
            inline_images: HashMap::new(),
            image_versions: HashMap::new(),
            thumbnails: HashMap::new(),
            opened_files: HashMap::new(),
            sealed: HashSet::new(),
            photos: HashMap::new(),
            checked_senders: HashSet::new(),
            unsubscribed: false,
            marks: HashMap::new(),
            bare_warnings: false,
            asked: HashSet::new(),
            engine_turn: Rc::default(),
            inline_asked: RefCell::default(),
            offered: RefCell::default(),
            invitation_read: RefCell::default(),
            flag_color: None,
            unseen: RefCell::default(),
            translations: HashMap::new(),
            queued: None,
            loose: None,
            invitation_at: None,
            receipt_card: None,
            cards: None,
            receipts_answered: HashSet::new(),
            reports: HashMap::new(),
            warnings: HashMap::new(),
            said_known: HashSet::new(),
            cleaned: HashMap::new(),
            drawing: Default::default(),
            drawn: page::Drawn::default(),
            unsubscribe_offered: Default::default(),
        }
    }

    pub fn is_draft(&self) -> bool {
        self.messages
            .last()
            .is_some_and(|m| m.in_role(Role::Drafts))
    }

    pub fn starred(&self) -> bool {
        self.messages.iter().any(|m| m.is_flagged())
    }

    pub fn unread(&self) -> bool {
        self.messages.iter().any(|m| m.is_unread())
    }

    pub fn muted(&self) -> bool {
        self.messages.iter().any(|m| m.is_muted())
    }

    /// What a mail action on this conversation applies to.
    pub fn target(&self) -> Target {
        Target {
            account_id: self.account_id,
            thread_id: self.thread_id.clone(),
            message_id: self.only_message.clone(),
        }
    }

    /// The message a reply answers: the newest one that is not a draft
    /// ([`reply_target`]). A queued message has not gone yet, so nobody can
    /// answer it.
    pub fn reply_target(&self) -> Option<&MessageMeta> {
        if self.queued.is_some() {
            return None;
        }
        reply_target(&self.messages)
    }

    /// The message `answering` reads: `only`, or the one a reply answers.
    fn answered(&self, only: Option<&str>) -> Option<&MessageMeta> {
        match only {
            Some(id) => self.messages.iter().find(|m| m.id == id),
            None => self.reply_target(),
        }
    }

    /// How far the body of the message `answering` would read has come, or
    /// `None` when there is no such message.
    pub fn body_state(&self, only: Option<&str>) -> Option<BodyState> {
        let target = self.answered(only)?;
        Some(match self.bodies.get(&target.id) {
            None => BodyState::Loading,
            Some(Ok(_)) => BodyState::Loaded,
            Some(Err(_)) => BodyState::Failed,
        })
    }

    /// What a reply to or a forward of one message starts from: `only`, or
    /// the message a reply answers when it names none. `None` when there
    /// is no such message, and for a forward whose message has no body:
    /// what it would send is the list's one line of preview and none of
    /// the files. A reply may quote that line once the body has failed.
    pub fn answering(&self, only: Option<&str>, forward: bool) -> Option<Answering> {
        let target = self.answered(only)?.clone();
        let body = self
            .bodies
            .get(&target.id)
            .and_then(|body| body.as_ref().ok());
        if forward && body.is_none() {
            return None;
        }
        let secret = self.sealed.contains(&target.id);
        Some(Answering::of(
            self.account_id,
            self.messages.clone(),
            target,
            body.map(Arc::as_ref),
            forward,
            secret,
        ))
    }

    /// The newest message that carries an invitation, with the
    /// `text/calendar` part it arrived in.
    pub fn invitation(&self) -> Option<(&MessageMeta, &str)> {
        self.messages.iter().rev().find_map(|meta| {
            // An imported invitation is not one to answer.
            if mailrs_domain::is_imported(&meta.id) {
                return None;
            }
            let body = self.bodies.get(&meta.id)?.as_ref().ok()?;
            Some((meta, body.calendar.as_deref()?))
        })
    }

    /// Every message that arrived signed or encrypted and has no engine
    /// run yet, newest first, with the engine call each needs. The newest
    /// is the one being read, so it goes first.
    pub fn protected(&self) -> Vec<(&MessageMeta, Engine)> {
        self.messages
            .iter()
            .rev()
            .filter(|meta| !self.asked.contains(&meta.id))
            .filter_map(|meta| {
                let body = self.bodies.get(&meta.id)?.as_ref().ok()?;
                Some((meta, protection::engine(body)?))
            })
            .collect()
    }

    /// Those messages, claimed for one engine run, with what the engine
    /// needs to read each. `installed` says which engines this computer
    /// has, so a message whose engine is missing is left unclaimed for the
    /// day it turns up. Once per message: a second call leaves out what
    /// the first took, because either engine may hold a pinentry in front
    /// of the person for as long as they take and asking twice would put
    /// up two of them.
    pub fn take_protected(&mut self, installed: Installed) -> Vec<Claimed> {
        let wanted: Vec<(String, Engine)> = self
            .protected()
            .into_iter()
            .filter(|(_, opening)| installed.runs(*opening))
            .map(|(meta, opening)| (meta.id.clone(), opening))
            .collect();
        let target = self.target();
        let mut claimed = Vec::new();
        for (message_id, opening) in wanted {
            let Some(Ok(body)) = self.bodies.get(&message_id) else {
                continue;
            };
            let body = MessageBody::clone(body);
            self.asked.insert(message_id.clone());
            claimed.push(Claimed {
                target: target.clone(),
                message_id,
                opening,
                body,
                turn: Rc::clone(&self.engine_turn),
            });
        }
        claimed
    }

    /// What the protection card says: the mark of the newest message an
    /// engine answered about, which is the one being read.
    pub fn card(&self) -> Option<&Mark> {
        self.messages
            .iter()
            .rev()
            .find_map(|meta| self.marks.get(&meta.id))
    }

    /// Whether this is the thread one of `targets` names. A target for
    /// one message of the thread counts, since acting on it changes the
    /// thread on screen.
    pub fn among(&self, targets: &[Target]) -> bool {
        targets
            .iter()
            .any(|t| t.account_id == self.account_id && t.thread_id == self.thread_id)
    }

    /// The newest sender who is not the user: the person Block Sender,
    /// the VIP toggle and a category move act on.
    pub fn other_sender(&self) -> Option<&Address> {
        self.messages
            .iter()
            .rev()
            .filter_map(|m| m.from.as_ref())
            .find(|a| {
                !self
                    .me
                    .iter()
                    .any(|mine| mine.eq_ignore_ascii_case(&a.email))
            })
    }

    /// Who sent the newest message, the user included, in lower case.
    /// Remote images are allowed per sender of what is on screen.
    pub fn newest_sender(&self) -> Option<String> {
        self.messages
            .last()
            .and_then(|m| m.from.as_ref())
            .map(|a| a.email.to_lowercase())
            .filter(|a| !a.trim().is_empty())
    }

    /// Every message's sender, oldest first, with an empty address for a
    /// message that names none.
    pub fn senders(&self) -> Vec<String> {
        self.messages
            .iter()
            .map(|m| m.from.as_ref().map(|a| a.email.clone()).unwrap_or_default())
            .collect()
    }

    /// What a question about loading this thread's remote pictures asks
    /// about now.
    pub fn images_asked(&self) -> ImagesAsked {
        let mut decrypted: Vec<String> = self.sealed.iter().cloned().collect();
        decrypted.sort();
        ImagesAsked {
            decrypted,
            target: self.target(),
            senders: self.image_senders(),
            messages: self.messages.iter().map(|m| m.id.clone()).collect(),
        }
    }

    /// Whether the answer to `asked` still applies to this thread.
    pub fn answers(&self, asked: &ImagesAsked) -> bool {
        self.images_asked() == *asked
    }

    /// Whether trust in the senders is enough to load this thread's remote
    /// pictures. Not once a message in it was decrypted: somebody who
    /// altered it on its way can have put the words it held into a
    /// picture's address, so the person says yes to that thread itself.
    pub fn trust_loads_images(&self) -> bool {
        self.sealed.is_empty()
    }

    /// Distinct sender addresses covered by a thread-wide image permission.
    /// An empty entry keeps messages without a sender in the decision.
    pub fn image_senders(&self) -> Vec<String> {
        let mut senders: Vec<String> = self
            .senders()
            .into_iter()
            .map(|sender| sender.trim().to_lowercase())
            .collect();
        senders.sort();
        senders.dedup();
        senders
    }

    fn restrict_images(&mut self, fresh: &[MessageMeta]) {
        if self.images_allowed && !self.images_always_allowed {
            let allowed = self.image_senders();
            self.images_allowed = fresh.iter().all(|message| {
                let sender = message
                    .from
                    .as_ref()
                    .map(|from| from.email.trim().to_lowercase())
                    .unwrap_or_default();
                allowed.contains(&sender)
                    && (!sender.is_empty() || self.messages.iter().any(|old| old.id == message.id))
            });
        }
    }

    /// The messages with web pictures: those on the page open with them
    /// held back, and those allowed to load them. `None` for a message
    /// that is in no mailbox, which the Privacy page does not count.
    pub fn pictures_seen(&self) -> Option<(Vec<String>, Vec<String>)> {
        if self.is_loose() || mailrs_sync::outbox_id(&self.thread_id).is_some() {
            return None;
        }
        let remote = self
            .messages
            .iter()
            .filter(|meta| self.loads_from_web(&meta.id));
        if self.images_allowed {
            // A folded one loads them too once its body is on the page.
            return Some((Vec::new(), remote.map(|meta| meta.id.clone()).collect()));
        }
        let held = remote
            .filter(|meta| self.expanded.contains(&meta.id))
            // The person's own mail tells no sender anything.
            .filter(|meta| {
                !meta.from.as_ref().is_some_and(|from| {
                    self.me
                        .iter()
                        .any(|me| me.eq_ignore_ascii_case(&from.email))
                })
            })
            .map(|meta| meta.id.clone())
            .collect();
        Some((held, Vec::new()))
    }

    /// Whether a reply can quote the message it answers: that message's
    /// body has arrived, or failed for good.
    pub fn quotable(&self) -> bool {
        self.reply_target()
            .is_some_and(|m| self.bodies.contains_key(&m.id))
    }

    /// The newest message and its body, when that message offers a way
    /// off the list: a `List-Unsubscribe` header, or a link in the body
    /// that reads as leaving. The second is why the whole body comes
    /// back rather than the header alone.
    pub fn list_unsubscribe(&self) -> Option<(&MessageMeta, &MessageBody)> {
        // Nothing an imported message says about leaving a list is acted on.
        let target = self
            .reply_target()
            .filter(|m| !mailrs_domain::is_imported(&m.id))?;
        let body = self.bodies.get(&target.id)?.as_ref().ok()?;
        let mut seen = self.unsubscribe_offered.borrow_mut();
        let offered = match &*seen {
            Some((from, offered)) if from.ptr_eq(&Arc::downgrade(body)) => *offered,
            _ => {
                let offered = mailrs_sync::unsubscribe::choose_with_body(
                    body.list_unsubscribe.as_deref(),
                    body.one_click_unsubscribe,
                    body.html.as_deref(),
                )
                .is_some();
                *seen = Some((Arc::downgrade(body), offered));
                offered
            }
        };
        offered.then_some((target, &**body))
    }

    /// The lower-case address of the sender the list band speaks for,
    /// when the message has one.
    pub fn list_sender(&self) -> Option<String> {
        let (meta, _) = self.list_unsubscribe()?;
        let email = meta.from.as_ref()?.email.trim().to_lowercase();
        Some(email).filter(|e| !e.is_empty())
    }

    /// Takes in the thread's messages as the store now has them, and
    /// answers with the ids whose bodies are still missing. A message that
    /// was not here before and arrived unread opens, since the reader has
    /// not seen it; one they closed themselves stays closed. A thread
    /// showing one message keeps only that one, and an empty answer from
    /// the store leaves the list alone.
    pub fn take_messages(&mut self, fresh: &[MessageMeta]) -> Vec<String> {
        let fresh: Vec<MessageMeta> = fresh
            .iter()
            .filter(|m| self.only_message.as_ref().is_none_or(|id| &m.id == id))
            .cloned()
            .collect();
        if !fresh.is_empty() {
            self.open_arrivals(&fresh);
            self.restrict_images(&fresh);
            self.forget_sent_drafts(&fresh);
            self.messages = fresh;
        }
        self.missing_bodies()
    }

    /// Opens the messages of `fresh` that were not here before and arrived
    /// unread: the reader has not seen them.
    fn open_arrivals(&mut self, fresh: &[MessageMeta]) {
        for meta in fresh {
            if !self.messages.iter().any(|m| m.id == meta.id) && meta.is_unread() {
                self.expanded.insert(meta.id.clone());
            }
        }
    }

    /// The messages whose bodies are still to fetch: none stored, or one
    /// stored before delivery headers were kept. A body that failed to
    /// come is not asked for again.
    pub fn missing_bodies(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|m| match self.bodies.get(&m.id) {
                None => true,
                Some(Ok(body)) => body.provenance.wants_refresh(),
                Some(Err(_)) => false,
            })
            .map(|m| m.id.clone())
            .collect()
    }

    /// Drops what came from the bodies of drafts that `fresh` says have gone
    /// out, which may have changed on the way, and answers whether there were any.
    fn forget_sent_drafts(&mut self, fresh: &[MessageMeta]) -> bool {
        let sent: Vec<&String> = self
            .messages
            .iter()
            .filter(|old| old.is_draft())
            .filter(|old| fresh.iter().any(|m| m.id == old.id && !m.is_draft()))
            .map(|old| &old.id)
            .collect();
        for id in &sent {
            self.bodies.remove(*id);
            self.marks.remove(*id);
            self.asked.remove(*id);
            self.opened_files.remove(*id);
            self.translations.remove(*id);
            // It may name more pictures than the draft did. A new version
            // makes the page ask for each again.
            self.inline_images.remove(*id);
            self.inline_asked.get_mut().remove(*id);
            *self.image_versions.entry(id.to_string()).or_insert(0) += 1;
            // The card may still say the message is translated.
            self.offered.take();
        }
        !sent.is_empty()
    }

    /// Replaces the messages and answers whether their ids or image
    /// permission changed, or a draft went out, requiring a redraw.
    pub fn replace_messages(&mut self, fresh: Vec<MessageMeta>) -> bool {
        let same = self
            .messages
            .iter()
            .map(|m| &m.id)
            .eq(fresh.iter().map(|m| &m.id));
        let was_allowed = self.images_allowed;
        self.open_arrivals(&fresh);
        self.restrict_images(&fresh);
        let sent = self.forget_sent_drafts(&fresh);
        self.messages = fresh;
        // Read elsewhere meanwhile: a mark kept past that would undo a
        // later Mark as Unread.
        let messages = &self.messages;
        self.unseen.get_mut().retain(|target| {
            let named = |m: &&MessageMeta| target.message_id.as_ref().is_none_or(|id| &m.id == id);
            messages.iter().filter(named).any(MessageMeta::is_unread)
        });
        !same || sent || was_allowed != self.images_allowed
    }

    /// Bodies as Gmail sent them, with the HTML already cleaned away from
    /// the GTK thread. The pictures they name come later.
    pub fn take_bodies(
        &mut self,
        bodies: Vec<(String, Result<Arc<MessageBody>, String>)>,
        cleaned: HashMap<String, Cleaned>,
    ) {
        for (id, body) in bodies {
            // A delivery refresh must not replace content the engine already checked.
            if self.marks.contains_key(&id)
                && let Some(Ok(current)) = self.bodies.get_mut(&id)
            {
                if let Ok(fresh) = body
                    && fresh.provenance.outer_headers_read()
                    && (current.provenance.delivered_to != fresh.provenance.delivered_to
                        || current.provenance.reply_to != fresh.provenance.reply_to
                        || current.provenance.list != fresh.provenance.list
                        || current.provenance.forwarded != fresh.provenance.forwarded)
                {
                    Arc::make_mut(current)
                        .provenance
                        .take_outer_headers(&fresh.provenance);
                }
                continue;
            }
            self.cleaned.remove(&id);
            self.bodies.insert(id, body);
        }
        self.take_cleaned(cleaned);
    }

    /// One message's translation, which the page shows in place of what
    /// arrived. False when the message has another body now than the one
    /// translated, and the translation is dropped.
    pub fn take_translation(&mut self, message_id: String, translation: Translation) -> bool {
        let current = self.bodies.get(&message_id).is_some_and(
            |body| matches!(body, Ok(body) if Arc::ptr_eq(body, &translation.arrived)),
        );
        if current {
            self.translations.insert(message_id, translation);
        }
        current
    }

    /// What the engine made of the protected message: the mark for the
    /// card, and the body and the files cut from what it checked or opened.
    /// Answers whether it gave a body. The pictures Gmail fetched for the
    /// message as it arrived go, since one could come from a part the
    /// signature does not cover; the ones the new body shows come out of
    /// its own files.
    pub fn take_engine_answer(&mut self, message_id: String, read: protection::Read) -> bool {
        self.marks.insert(message_id.clone(), read.mark);
        let Some(mut body) = read.body else {
            return false;
        };
        // Delivery belongs to the outer transport headers, not the signed part.
        if let Some(Ok(original)) = self.bodies.get(&message_id) {
            body.provenance.take_outer_headers(&original.provenance);
        }
        // Pictures wait for the person again. See `trust_loads_images`.
        if read.sealed && self.sealed.insert(message_id.clone()) {
            self.images_allowed = false;
        }
        // The copy cleaned from what came before goes with it; the new
        // body says it is loading until its own copy is cleaned. So does a
        // translation: it covers the whole message, and the engine says
        // only part of it is what was signed.
        self.cleaned.remove(&message_id);
        self.translations.remove(&message_id);
        // The card may still say the message is translated.
        self.offered.take();
        self.bodies.insert(message_id.clone(), Ok(Arc::new(body)));
        let pictures = queued::pictures(self, &message_id, &read.files);
        self.replace_images(&message_id, pictures);
        if !read.files.is_empty() {
            self.opened_files.insert(message_id, read.files);
        }
        true
    }

    /// What the translation card says about a message translated here:
    /// the language it came from, whether it was cut short, and whether
    /// the page shows the translation.
    pub fn translation_of(&self, message_id: &str) -> Option<(Option<Language>, bool, bool)> {
        self.translations
            .get(message_id)
            .map(|said| (said.from, said.cut, said.shown))
    }

    /// Removes translations in a language that is no longer selected.
    pub fn keep_translations(&mut self, into: &str) -> bool {
        let before = self.translations.len();
        self.translations.retain(|_, said| said.into == into);
        self.translations.len() != before
    }

    /// Turns a translated message over, and answers with what the card
    /// should now say. `None` when the message has no translation.
    pub fn turn_translation(&mut self, message_id: &str) -> Option<(Option<Language>, bool, bool)> {
        let said = self.translations.get_mut(message_id)?;
        said.shown = !said.shown;
        Some((said.from, said.cut, said.shown))
    }

    /// The words the sender of `message_id` wrote in the thread's other
    /// messages, without what they quoted. A short note borrows its
    /// language from these when its own words are too few to tell.
    pub fn same_writer(&self, message_id: &str) -> String {
        let writer = |meta: &MessageMeta| meta.from.as_ref().map(|a| a.email.to_lowercase());
        let Some(who) = self
            .messages
            .iter()
            .find(|meta| meta.id == message_id)
            .and_then(writer)
        else {
            return String::new();
        };
        let mut out = String::new();
        for meta in self.messages.iter().rev() {
            if meta.id == message_id || writer(meta).as_deref() != Some(who.as_str()) {
                continue;
            }
            let Some(Ok(body)) = self.bodies.get(&meta.id) else {
                continue;
            };
            // The raw HTML is enough to count words in: `Prose` skips the
            // stylesheet and the tags either way.
            let prose = match (&body.text, &body.html) {
                (Some(text), _) if !text.trim().is_empty() => Prose::read(Body::Text(text)),
                (_, Some(html)) => Prose::read(Body::Html(html)),
                _ => continue,
            };
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&prose.sample());
        }
        out
    }

    /// A message's body as it arrived, which is what a translation is
    /// built from, with the start of the address of each picture it names.
    pub fn arrived(&self, message_id: &str) -> Option<(Arc<MessageBody>, String)> {
        let body = Arc::clone(self.bodies.get(message_id)?.as_ref().ok()?);
        Some((body, self.picture_prefix(message_id)))
    }

    /// The bodies with a picture attached that has no thumbnail yet. Every
    /// body counts, not only the ones just fetched: a message read before
    /// is already in the store, and its pictures are as worth showing.
    pub fn wanting_thumbnails(&self) -> Vec<(String, Arc<MessageBody>)> {
        self.bodies
            .iter()
            .filter_map(|(id, body)| Some((id, body.as_ref().ok()?)))
            .filter(|(_, body)| {
                let missing = |a: &mailrs_domain::Attachment| {
                    a.attachment_id
                        .as_deref()
                        .is_some_and(|id| !self.thumbnails.contains_key(id))
                        && a.mime_type.starts_with("image/")
                };
                body.attachments.iter().any(missing) && {
                    let shown = crate::render::shown_images(body);
                    (body.attachments.iter().enumerate()).any(|(i, a)| missing(a) && !shown[i])
                }
            })
            .map(|(id, body)| (id.clone(), Arc::clone(body)))
            .collect()
    }
}

/// A message with nothing set but its id, for tests of the code that reads
/// an open thread.
#[cfg(test)]
pub(crate) fn test_meta(id: &str) -> MessageMeta {
    MessageMeta {
        account_id: 1,
        id: id.to_string(),
        thread_id: "t1".to_string(),
        rfc822_msgid: None,
        from: None,
        to: Vec::new(),
        cc: Vec::new(),
        subject: String::new(),
        date: 0,
        snippet: String::new(),
        size: 0,
        has_attachments: false,
        held: mailrs_domain::Memberships::read(),
        roles: vec![],
        list_unsubscribe: None,
        one_click: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Answering, OpenThread};
    use mailrs_domain::{Memberships, MessageBody, MessageMeta, Target};
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};

    /// One message of a thread, read unless `unread`.
    fn message(id: &str, unread: bool) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: id.to_string(),
            thread_id: "t1".to_string(),
            rfc822_msgid: None,
            from: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: "Lunch".to_string(),
            date: 0,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: match unread {
                true => Memberships::default(),
                false => Memberships::read(),
            },
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        }
    }

    /// Outlook sends a draft under the id it had, with its last words.
    #[test]
    fn a_draft_that_went_out_is_read_again_while_open() {
        let mut draft = message("m1", false);
        draft.held.keywords.push("$draft".into());
        for opened_again in [true, false] {
            let mut open = thread(vec![draft.clone()]);
            let early = MessageBody {
                text: Some("half a".into()),
                ..MessageBody::default()
            };
            open.bodies.insert("m1".into(), Ok(early.into()));
            open.asked.insert("m1".into());
            open.inline_images.insert("m1".into(), HashMap::new());
            open.inline_asked.get_mut().insert("m1".into());
            let address = open.picture_prefix("m1");
            assert!(!open.replace_messages(vec![draft.clone()]));
            assert!(open.bodies.contains_key("m1"), "still a draft");
            let sent = message("m1", false);
            if opened_again {
                open.take_messages(std::slice::from_ref(&sent));
            } else {
                assert!(open.replace_messages(vec![sent]), "drawn again");
            }
            assert_eq!(open.missing_bodies(), ["m1"]);
            assert!(open.asked.is_empty(), "an encrypted one is opened again");
            assert!(
                open.inline_images.is_empty() && open.inline_asked.get_mut().is_empty(),
                "its pictures are fetched again"
            );
            assert_ne!(open.picture_prefix("m1"), address);
        }
    }

    #[test]
    fn an_imported_message_is_not_trusted_to_invite_or_unsubscribe() {
        let body = MessageBody {
            calendar: Some("BEGIN:VCALENDAR".into()),
            list_unsubscribe: Some("<https://example.com/leave>".into()),
            ..MessageBody::default()
        };
        for (id, trusted) in [("m1", true), ("import/1", false)] {
            let mut open = thread(vec![message(id, false)]);
            open.bodies
                .insert(id.into(), Ok(std::sync::Arc::new(body.clone())));
            assert_eq!(open.invitation().is_some(), trusted, "{id}");
            assert_eq!(open.list_unsubscribe().is_some(), trusted, "{id}");
        }
    }

    #[test]
    fn a_reply_off_screen_quotes_the_words_but_never_ciphertext() {
        let answer = |text: &str| {
            let body = MessageBody {
                text: Some(text.to_string()),
                ..MessageBody::default()
            };
            Answering::off_screen(message("m1", false), Vec::new(), &body)
        };
        let plain = answer("Noon?");
        assert_eq!((plain.text.as_str(), plain.secret), ("Noon?", false));
        let sealed = answer("-----BEGIN PGP MESSAGE-----\nhQEMA");
        assert_eq!((sealed.text.as_str(), sealed.secret), ("", true));
    }

    #[test]
    fn a_reply_quotes_an_html_table_in_its_pipe_shape() {
        let html = "<table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table>";
        let body = MessageBody {
            text: Some("DayMon".into()),
            html: Some(html.into()),
            ..MessageBody::default()
        };
        let off_screen = Answering::off_screen(message("m1", false), Vec::new(), &body);
        assert_eq!(off_screen.text, "| Day |\n| --- |\n| Mon |");

        let mut open = thread(vec![message("m1", false)]);
        open.bodies.insert("m1".into(), Ok(body.into()));
        let answering = open.answering(None, false).expect("something to answer");
        assert_eq!(answering.text, "| Day |\n| --- |\n| Mon |");
    }

    /// A thread with these messages on screen and nothing else filled in.
    fn thread(messages: Vec<MessageMeta>) -> OpenThread {
        OpenThread {
            account_id: 1,
            thread_id: "t1".to_string(),
            subject: "Lunch".to_string(),
            messages,
            warnings: HashMap::new(),
            said_known: HashSet::new(),
            bodies: HashMap::new(),
            expanded: HashSet::new(),
            images_allowed: false,
            images_always_allowed: false,
            only_message: None,
            me: Vec::new(),
            several_addresses: false,
            inline_images: HashMap::new(),
            image_versions: HashMap::new(),
            thumbnails: HashMap::new(),
            opened_files: HashMap::new(),
            sealed: HashSet::new(),
            photos: HashMap::new(),
            checked_senders: HashSet::new(),
            unsubscribed: false,
            marks: HashMap::new(),
            bare_warnings: false,
            asked: HashSet::new(),
            engine_turn: Default::default(),
            inline_asked: RefCell::default(),
            offered: RefCell::default(),
            invitation_read: RefCell::default(),
            flag_color: None,
            unseen: RefCell::default(),
            translations: HashMap::new(),
            queued: None,
            loose: None,
            invitation_at: None,
            receipt_card: None,
            cards: None,
            receipts_answered: HashSet::new(),
            reports: HashMap::new(),
            drawing: Default::default(),
            cleaned: HashMap::new(),
            drawn: super::page::Drawn::default(),
            unsubscribe_offered: Default::default(),
        }
    }

    #[test]
    fn a_held_read_mark_goes_once_the_mail_is_read_elsewhere() {
        let mut open = thread(vec![message("m1", true), message("m2", true)]);
        let (whole, one) = (
            Target::thread(1, "t1"),
            Target {
                message_id: Some("m1".into()),
                ..Target::thread(1, "t1")
            },
        );
        open.unseen = RefCell::new(vec![whole.clone(), one]);
        open.replace_messages(vec![message("m1", false), message("m2", true)]);
        assert_eq!(*open.unseen.borrow(), [whole]);
        open.replace_messages(vec![message("m1", false), message("m2", false)]);
        assert!(open.unseen.borrow().is_empty());
    }

    #[test]
    fn the_reply_target_is_the_newest_message_that_is_not_a_draft() {
        use mailrs_domain::Role;

        let mut draft = message("m3", false);
        draft.roles = vec![Role::Drafts];
        let messages = vec![message("m1", false), message("m2", false), draft];
        assert_eq!(
            super::reply_target(&messages).map(|m| m.id.as_str()),
            Some("m2")
        );
        // The thread answers with the same rule.
        assert_eq!(
            thread(messages.clone())
                .reply_target()
                .map(|m| m.id.as_str()),
            Some("m2")
        );
        // Nothing but a draft: nobody to answer.
        assert!(super::reply_target(&messages[2..]).is_none());
        assert!(super::reply_target(&[]).is_none());
    }

    #[test]
    fn a_body_the_engine_opened_brings_its_own_pictures_and_no_others() {
        use crate::protection::{Mark, Read, Tone};
        use mailrs_domain::{Attachment, MessageBody};

        let mut open = thread(vec![message("m1", false)]);
        open.bodies
            .insert("m1".to_string(), Ok(MessageBody::default().into()));
        // What Gmail fetched for the message as it arrived, including a
        // picture from a part nobody signed.
        let stranger = crate::inline::InlineImage {
            mime: "image/png".to_string(),
            bytes: vec![0].into(),
        };
        open.take_images(HashMap::from([(
            "m1".to_string(),
            HashMap::from([("stranger".to_string(), stranger)]),
        )]));
        assert!(matches!(
            open.picture("m1", 0, "stranger"),
            crate::inline::Served::Ready(_)
        ));
        let signed = MessageBody {
            html: Some("<img src=\"cid:logo\">".to_string()),
            attachments: vec![Attachment {
                part_id: "0".to_string(),
                filename: "logo.png".to_string(),
                mime_type: "image/png".to_string(),
                size: 1,
                attachment_id: None,
                content_id: Some("logo".to_string()),
            }],
            ..MessageBody::default()
        };
        open.take_engine_answer(
            "m1".to_string(),
            Read {
                mark: Mark {
                    title: "Signed by Ann".to_string(),
                    detail: None,
                    tone: Tone::Good,
                },
                body: Some(signed),
                files: vec![vec![1]],
                sealed: false,
                revocation_unchecked: false,
            },
        );
        let pictures = &open.inline_images["m1"];
        assert_eq!(pictures.len(), 1, "{pictures:?}");
        assert_eq!(*pictures["logo"].bytes, [1]);
        assert_eq!(pictures["logo"].mime, "image/png");
        // The page's old address for the stranger reaches nothing now, and
        // the logo comes under a new one.
        use crate::inline::Served;
        assert_eq!(open.picture("m1", 0, "stranger"), Served::Gone);
        assert_eq!(open.picture("m1", 0, "logo"), Served::Gone);
        assert!(matches!(open.picture("m1", 1, "logo"), Served::Ready(_)));
        assert_eq!(open.picture_prefix("m1"), "mailrs-cid:1/m1/1/");
    }

    fn translation_of(arrived: &std::sync::Arc<mailrs_domain::MessageBody>) -> super::Translation {
        super::Translation {
            into: "en".into(),
            from: None,
            body: std::sync::Arc::new(mailrs_domain::MessageBody {
                text: Some("Mallory and Ada, translated".into()),
                ..Default::default()
            }),
            arrived: std::sync::Arc::clone(arrived),
            clean: None,
            cut: false,
            shown: true,
        }
    }

    #[test]
    fn a_failed_check_kept_from_before_lists_were_noted_is_asked_for_again() {
        use mailrs_domain::{Authentication, Provenance};
        let kept = |dmarc| {
            std::sync::Arc::new(MessageBody {
                provenance: Provenance {
                    delivered_to: Some(Vec::new()),
                    reply_to: Some(Vec::new()),
                    authentication: Some(Authentication {
                        dmarc,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let mut open = thread(vec![message("m1", false), message("m2", false)]);
        open.bodies.insert("m1".into(), Ok(kept(Some(false))));
        open.bodies.insert("m2".into(), Ok(kept(Some(true))));
        assert_eq!(open.missing_bodies(), ["m1"]);

        // The engine has read the message, and the refresh still says it
        // came through a list.
        open.take_engine_answer("m1".into(), engine_read("Ada signed this.", false));
        let mut fresh = (*kept(Some(false))).clone();
        fresh.provenance.list = Some(true);
        fresh.provenance.forwarded = Some(false);
        open.take_bodies(
            vec![("m1".into(), Ok(std::sync::Arc::new(fresh)))],
            HashMap::new(),
        );
        let now = open.bodies["m1"].as_ref().unwrap();
        assert_eq!(now.provenance.list, Some(true));
        assert_eq!(now.text.as_deref(), Some("Ada signed this."));
    }

    #[test]
    fn a_translation_made_before_the_engine_answered_is_dropped_with_the_old_body() {
        let mut open = thread(vec![message("m1", false)]);
        let arrived = std::sync::Arc::new(mailrs_domain::MessageBody {
            text: Some("Mallory wrote this.\nAda signed this.".into()),
            ..Default::default()
        });
        open.bodies
            .insert("m1".into(), Ok(std::sync::Arc::clone(&arrived)));
        open.take_translation("m1".into(), translation_of(&arrived));
        assert!(open.translations.contains_key("m1"));

        open.take_engine_answer("m1".into(), engine_read("Ada signed this.", false));

        assert!(
            open.translations.is_empty(),
            "the card says only Ada's words are checked"
        );
    }

    #[test]
    fn a_translation_that_finishes_after_the_body_changed_is_not_kept() {
        let mut open = thread(vec![message("m1", false)]);
        let arrived = std::sync::Arc::new(mailrs_domain::MessageBody::default());
        open.bodies
            .insert("m1".into(), Ok(std::sync::Arc::clone(&arrived)));
        open.take_engine_answer("m1".into(), engine_read("Ada signed this.", false));

        open.take_translation("m1".into(), translation_of(&arrived));

        assert!(open.translations.is_empty());
    }

    #[test]
    fn a_forward_waits_for_a_body_that_has_not_come() {
        let mut open = thread(vec![message("m1", false)]);
        assert_eq!(open.body_state(None), Some(super::BodyState::Loading));
        assert!(open.answering(None, true).is_none());
        assert!(open.answering(Some("m1"), true).is_none());

        open.bodies.insert("m1".into(), Err("offline".into()));
        assert_eq!(open.body_state(None), Some(super::BodyState::Failed));
        assert!(open.answering(None, true).is_none());
        let reply = open
            .answering(None, false)
            .expect("a reply quotes the preview");
        assert_eq!(reply.text, open.messages[0].snippet);

        open.bodies.insert(
            "m1".into(),
            Ok(std::sync::Arc::new(mailrs_domain::MessageBody::default())),
        );
        assert_eq!(open.body_state(None), Some(super::BodyState::Loaded));
        assert!(open.answering(None, true).is_some());
    }

    #[test]
    fn a_message_no_window_shows_is_forwarded_only_with_its_body() {
        let stored = |body: Option<&mailrs_domain::MessageBody>, forward| {
            Answering::stored(1, Vec::new(), message("m1", false), body, forward)
        };
        assert!(stored(None, true).is_none(), "only a preview line to send");
        let reply = stored(None, false).expect("a reply quotes the preview");
        assert_eq!(reply.text, message("m1", false).snippet);

        let sealed = mailrs_domain::MessageBody {
            text: Some("-----BEGIN PGP MESSAGE-----\nhQE".into()),
            ..Default::default()
        };
        let reply = stored(Some(&sealed), false).unwrap();
        assert!(reply.secret, "the answer starts encrypted");
        assert_eq!(reply.text, "", "ciphertext is not quoted");
    }

    #[test]
    fn a_forward_carries_an_attached_message_and_not_the_files_inside_it() {
        let file = |part_id: &str, name: &str, mime_type: &str| mailrs_domain::Attachment {
            part_id: part_id.into(),
            filename: name.into(),
            mime_type: mime_type.into(),
            size: 1,
            attachment_id: Some(part_id.into()),
            content_id: None,
        };
        let mut open = thread(vec![message("m1", false)]);
        open.bodies.insert(
            "m1".into(),
            Ok(std::sync::Arc::new(mailrs_domain::MessageBody {
                attachments: vec![
                    file("1", "plan.pdf", "application/pdf"),
                    file("2", "report.eml", "message/rfc822"),
                    file("2.1", "a.pdf", "application/pdf"),
                    file("2.2", "logo.png", "image/png"),
                    file("3", "other.txt", "text/plain"),
                ],
                ..Default::default()
            })),
        );

        let forward = open.answering(None, true).expect("something to forward");

        let names: Vec<&str> = forward
            .attachments
            .iter()
            .map(|(_, a)| a.filename.as_str())
            .collect();
        assert_eq!(names, ["plan.pdf", "report.eml", "other.txt"]);
    }

    /// What an engine gives back for a message it opened out of its
    /// encryption, or checked in the clear.
    fn engine_read(text: &str, sealed: bool) -> crate::protection::Read {
        crate::protection::Read {
            mark: crate::protection::Mark {
                title: "Encrypted".to_string(),
                detail: None,
                tone: crate::protection::Tone::Unchecked,
            },
            body: Some(mailrs_domain::MessageBody {
                text: Some(text.to_string()),
                ..mailrs_domain::MessageBody::default()
            }),
            files: Vec::new(),
            sealed,
            revocation_unchecked: false,
        }
    }

    /// The oracle this pins: a stranger puts somebody else's ciphertext in
    /// a message, the window opens it without asking, and a reply quotes
    /// the plaintext back to the stranger in the clear.
    #[test]
    fn a_reply_to_a_message_that_arrived_encrypted_starts_encrypted() {
        let mut open = thread(vec![message("m1", false)]);
        open.bodies.insert(
            "m1".into(),
            Ok(std::sync::Arc::new(mailrs_domain::MessageBody {
                provenance: mailrs_domain::Provenance {
                    delivered_to: Some(vec!["alias@example.com".into()]),
                    reply_to: Some(vec![mailrs_domain::Address {
                        name: None,
                        email: "desk@example.org".into(),
                    }]),
                    ..Default::default()
                },
                ..Default::default()
            })),
        );
        open.take_engine_answer(
            "m1".to_string(),
            engine_read("The key is under the mat.", true),
        );

        let answering = open.answering(None, false).expect("something to answer");
        assert!(answering.secret);
        assert_eq!(answering.delivered_to, ["alias@example.com"]);
        // The outer headers outlive the engine's answer, which replaces the body.
        assert_eq!(answering.reply_to[0].email, "desk@example.org");
        assert_eq!(answering.text, "The key is under the mat.");
        assert!(
            open.answering(Some("m1"), true)
                .is_some_and(|forward| forward.secret)
        );
    }

    #[test]
    fn a_delayed_delivery_refresh_keeps_the_body_the_engine_opened() {
        use mailrs_domain::{Attachment, MessageBody};
        use std::sync::Arc;

        for sealed in [false, true] {
            for engine_first in [false, true] {
                for refresh_fails in [false, true] {
                    let mut open = thread(vec![message("m1", false)]);
                    let original = MessageBody {
                        text: Some("Original protected body".into()),
                        html: Some("<p>Original protected body</p>".into()),
                        ..Default::default()
                    };
                    open.bodies
                        .insert("m1".into(), Ok(Arc::new(original.clone())));
                    if !engine_first {
                        assert_eq!(open.take_messages(&[]), ["m1"]);
                    }
                    let mut read = engine_read("Opened content", sealed);
                    read.mark.title = "Signature checked".into();
                    read.mark.tone = crate::protection::Tone::Good;
                    let mark = read.mark.clone();
                    let inside = read.body.as_mut().unwrap();
                    inside.html = Some("<p>Opened content</p>".into());
                    inside.attachments.push(Attachment {
                        part_id: "0".into(),
                        filename: "inside.txt".into(),
                        mime_type: "text/plain".into(),
                        size: 6,
                        attachment_id: None,
                        content_id: None,
                    });
                    read.files = vec![b"inside".to_vec()];
                    open.asked.insert("m1".into());
                    open.take_engine_answer("m1".into(), read);
                    open.take_cleaned(open.to_clean().clean());
                    if engine_first {
                        assert_eq!(open.take_messages(&[]), ["m1"]);
                    }

                    let id = "m1".to_string();
                    let mut fresh = original;
                    fresh.provenance.delivered_to = Some(vec!["alias@example.com".into()]);
                    fresh.provenance.reply_to = Some(vec![]);
                    let fresh = Arc::new(fresh);
                    let cleaned = super::ToClean::of(1, [(&id, &fresh)]).clean();
                    let result = if refresh_fails {
                        Err("offline".into())
                    } else {
                        Ok(fresh)
                    };
                    open.take_bodies(vec![(id, result)], cleaned);
                    open.take_cleaned(open.to_clean().clean());

                    let body = open.bodies["m1"].as_ref().unwrap();
                    assert_eq!(body.text.as_deref(), Some("Opened content"));
                    assert_eq!(body.html.as_deref(), Some("<p>Opened content</p>"));
                    assert_eq!(body.attachments[0].filename, "inside.txt");
                    assert_eq!(open.opened_files["m1"], [b"inside".to_vec()]);
                    assert_eq!(open.marks["m1"], mark);
                    assert!(open.asked.contains("m1"));
                    assert_eq!(open.sealed.contains("m1"), sealed);
                    assert_eq!(
                        body.provenance.delivered_to,
                        (!refresh_fails).then(|| vec!["alias@example.com".into()])
                    );
                    assert!(open.to_clean().is_empty());
                    let reply = open.answering(None, false).unwrap();
                    assert_eq!(reply.text, "Opened content");
                    assert_eq!(reply.secret, sealed);
                }
            }
        }
    }

    #[test]
    fn a_reply_to_a_message_in_the_clear_starts_as_the_writer_left_it() {
        let mut open = thread(vec![message("m1", false)]);
        open.take_engine_answer("m1".to_string(), engine_read("Meet at six.", false));

        let answering = open.answering(None, false).expect("something to answer");
        assert!(!answering.secret);
    }

    fn sent_by(id: &str, sender: &str) -> MessageMeta {
        let mut meta = message(id, false);
        meta.from = Some(mailrs_domain::Address {
            name: None,
            email: sender.to_string(),
        });
        meta
    }

    #[test]
    fn a_reported_card_goes_back_only_to_a_message_of_its_own_thread() {
        use crate::render::cards::Card;
        use mailrs_domain::booking::{Booking, Key, Kind, Links, Source, State, Stay, Tag};
        let card = Card {
            id: 7,
            booking: Booking {
                key: Key::new(Tag::Stay, "a.example", Some("1"), ""),
                kind: Kind::Stay(Stay::default()),
                state: State::Confirmed,
                source: Source::Assistant,
                verified: true,
                version_at: 0,
                links: Links::default(),
                before: vec![],
            },
            file: None,
            synced: None,
            reader: None,
            status: vec![],
        };
        let mut open = thread(vec![message("m1", false)]);
        open.take_cards("m1".into(), vec![card]);
        let (at, taken) = open.take_card(7).expect("the page held it");
        assert_eq!(at, "m1");
        assert!(open.cards_of("m1").is_empty());
        open.restore_card("elsewhere".into(), taken.clone());
        assert!(
            open.cards_of("elsewhere").is_empty(),
            "not a message of this thread"
        );
        open.restore_card(at, taken);
        assert_eq!(open.cards_of("m1").len(), 1);
    }

    #[test]
    fn new_senders_cannot_inherit_a_threads_image_permission() {
        let first = sent_by("m1", "ann@example.com");
        let stranger = sent_by("m2", "bob@example.com");
        let mut open = thread(vec![first.clone()]);
        open.images_allowed = true;
        open.take_messages(&[first.clone(), stranger.clone()]);
        assert!(!open.images_allowed);

        let mut open = thread(vec![first.clone()]);
        open.images_allowed = true;
        assert!(open.replace_messages(vec![first, stranger]));
        assert!(!open.images_allowed);
    }

    #[test]
    fn an_answer_about_pictures_holds_only_for_what_it_was_asked_about() {
        let ann = sent_by("m1", "Ann@Example.com");
        let open = thread(vec![ann.clone()]);
        let asked = open.images_asked();
        assert_eq!(asked.senders, ["ann@example.com"]);
        assert!(open.answers(&asked));
        // A new participant.
        let joined = thread(vec![ann.clone(), sent_by("m2", "bob@example.com")]);
        assert!(!joined.answers(&asked));
        // One more message from the same sender is a new question too.
        assert!(!thread(vec![ann, sent_by("m3", "ann@example.com")]).answers(&asked));
        // Another thread.
        let mut other = thread(vec![sent_by("m1", "ann@example.com")]);
        other.thread_id = "elsewhere".into();
        assert!(!other.answers(&asked));
    }

    #[test]
    fn a_changed_sender_revokes_images_even_when_message_ids_stay() {
        let mut open = thread(vec![sent_by("m1", "ann@example.com")]);
        open.images_allowed = true;
        assert!(open.replace_messages(vec![sent_by("m1", "bob@example.com")]));
        assert!(!open.images_allowed);
    }

    #[test]
    fn another_message_from_the_same_sender_keeps_the_permission() {
        let first = sent_by("m1", "Ann@example.com");
        let mut open = thread(vec![first.clone()]);
        open.images_allowed = true;
        open.take_messages(&[first, sent_by("m2", "ann@example.com")]);
        assert!(open.images_allowed);
        assert_eq!(open.image_senders(), ["ann@example.com"]);
    }

    #[test]
    fn new_messages_without_a_sender_do_not_inherit_permission() {
        let mut open = thread(vec![message("m1", false)]);
        open.images_allowed = true;
        open.take_messages(&[message("m1", false), message("m2", false)]);
        assert!(!open.images_allowed);
    }

    #[test]
    fn an_opened_message_waits_to_be_asked_for_its_pictures() {
        let mut open = thread(vec![sent_by("m1", "ann@example.com")]);
        open.images_allowed = true;
        open.images_always_allowed = true;
        let asked = open.images_asked();
        // A signature alone hides nothing.
        open.take_engine_answer("m1".into(), engine_read("Signed.", false));
        assert!(open.images_allowed && open.trust_loads_images());
        assert!(open.answers(&asked));
        open.take_engine_answer("m1".into(), engine_read("The key.", true));
        assert!(!open.images_allowed && !open.trust_loads_images());
        // A question put before the message was opened is not answered now.
        assert!(!open.answers(&asked));
        // Pressing Load Images holds when the engine answers once more.
        open.images_allowed = true;
        open.take_engine_answer("m1".into(), engine_read("The key.", true));
        assert!(open.images_allowed);
    }

    #[test]
    fn the_global_always_setting_covers_new_senders() {
        let mut open = thread(vec![sent_by("m1", "ann@example.com")]);
        open.images_allowed = true;
        open.images_always_allowed = true;
        open.take_messages(&[sent_by("m2", "bob@example.com")]);
        assert!(open.images_allowed);
        open.replace_messages(vec![sent_by("m3", "eve@example.com")]);
        assert!(open.images_allowed);
    }

    #[test]
    fn a_message_that_arrives_unread_opens() {
        let mut open = thread(vec![message("m1", false)]);
        open.take_messages(&[message("m1", false), message("m2", true)]);
        assert!(open.expanded.contains("m2"));
    }

    #[test]
    fn a_message_that_arrives_read_stays_closed() {
        let mut open = thread(vec![message("m1", false)]);
        open.take_messages(&[message("m1", false), message("m2", false)]);
        assert!(open.expanded.is_empty());
    }

    #[test]
    fn a_message_the_reader_closed_does_not_open_again() {
        let mut open = thread(vec![message("m1", true)]);
        open.take_messages(&[message("m1", true)]);
        assert!(open.expanded.is_empty());
    }

    #[test]
    fn a_thread_showing_one_message_keeps_only_that_one() {
        let mut open = thread(vec![message("m2", false)]);
        open.only_message = Some("m2".to_string());
        open.take_messages(&[message("m1", true), message("m2", false)]);
        let ids: Vec<&str> = open.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m2"]);
    }

    #[test]
    fn the_messages_with_no_body_yet_are_the_ones_asked_for() {
        let mut open = thread(Vec::new());
        open.bodies
            .insert("m1".to_string(), Err("gone".to_string()));
        let missing = open.take_messages(&[message("m1", false), message("m2", false)]);
        assert_eq!(missing, ["m2"]);
    }

    #[test]
    fn old_cached_text_stays_visible_while_delivery_headers_are_requested() {
        let mut open = thread(vec![message("m1", false)]);
        let mut cached = mailrs_domain::MessageBody {
            text: Some("Cached text".into()),
            ..Default::default()
        };
        open.bodies
            .insert("m1".into(), Ok(std::sync::Arc::new(cached.clone())));
        assert_eq!(open.take_messages(&[]), ["m1"]);
        assert_eq!(open.answering(None, false).unwrap().text, "Cached text");
        // A body kept since delivery headers were read still lacks Reply-To.
        cached.provenance.delivered_to = Some(vec![]);
        open.bodies
            .insert("m1".into(), Ok(std::sync::Arc::new(cached.clone())));
        assert_eq!(open.take_messages(&[]), ["m1"]);
        cached.provenance.reply_to = Some(vec![]);
        open.bodies
            .insert("m1".into(), Ok(std::sync::Arc::new(cached)));
        assert!(open.take_messages(&[]).is_empty());
    }

    #[test]
    fn an_empty_answer_from_the_store_leaves_the_messages_alone() {
        let mut open = thread(vec![message("m1", false)]);
        open.take_messages(&[]);
        let ids: Vec<&str> = open.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m1"]);
    }

    #[test]
    fn the_same_ids_in_the_same_order_are_not_a_change() {
        let mut open = thread(vec![message("m1", false), message("m2", false)]);
        assert!(!open.replace_messages(vec![message("m1", true), message("m2", false)]));
    }

    #[test]
    fn a_message_the_thread_did_not_have_is_a_change() {
        let mut open = thread(vec![message("m1", false)]);
        assert!(open.replace_messages(vec![message("m1", false), message("m2", false)]));
    }
}
