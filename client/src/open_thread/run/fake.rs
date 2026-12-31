//! The thread run with no window: the thread on screen in memory behind
//! both ports, an answer waiting for each call that takes time, and a log
//! of what the run asked for, in order.
//!
//! The named changes go through the same [`OpenThread`] methods the
//! conversation view uses, and a change the view redraws for draws the
//! page through the same [`OpenThread::page`], so the thread under test
//! changes and reads the way the one on screen does. Nothing here starts a
//! widget or talks to Gmail.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use mailrs_domain::invitation::Invitation;
use mailrs_domain::{
    AccountId, Address, EpochMillis, FlagColor, Memberships, MessageBody, MessageMeta, Target,
    ThreadSummary,
};
use mailrs_store::outbox::Queued;
use mailrs_sync::{Opened, Spot};

use super::{
    Answer, Card, Desk, Effects, Fetched, InlinePictures, Preferences, ReceiptCard, Stored,
    ThreadRun,
};
use crate::inline::InlineImage;
use crate::invitation::strip::{Strip, Verdict};
use crate::invitation::{AddTo, Showing};
use crate::open_thread::Translation;
use crate::open_thread::{Cleaned, Document, Loose, OpenThread, Origin, Page, ToClean, Unsent};
use crate::protection::Read;
use crate::render::Theme;
use crate::sender_warning::{Judged, Received, Warned, Warning};
use crate::wanted::Screen as OnScreen;

/// The account and thread every fixture belongs to.
pub const ACCOUNT: AccountId = 1;
pub const THREAD: &str = "t1";
/// The thread the reader opens instead, mid-run.
pub const ELSEWHERE: &str = "t2";

/// One thing the run asked the window for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    Stored,
    Show,
    Ensure,
    Messages,
    MessagesArrived,
    Bodies,
    BodiesArrived,
    Clean,
    Cleaned,
    Parse,
    Images,
    ImagesArrived,
    Replace,
    Buttons,
    Clear,
    Thumbnails,
    ThumbnailsArrived,
    OpenInvitation,
    ShowInvitation,
    OfferCalendarAccess,
    Busy,
    Clashes,
    Series,
    SeriesKnown,
    AddTargets,
    AddTargetsKnown,
    OnCalendar,
    OnCalendarKnown,
    Strip,
    StripKnown,
    Engines,
    Card,
    Sleep,
    MarkRead,
    Translate,
    Translated,
    Turn,
    EngineAnswered,
    FlagColor,
    SetFlag,
    Queued,
    Unsent,
    ReceiptAnswered,
    ReceiptCard,
    AnswerReceipt,
    SentCopy,
    ReportChecked,
}

/// The window the run reads and writes.
pub struct Screen {
    /// The thread on screen, or `None` with nothing open.
    pub open: Option<OpenThread>,
    /// The latest thread asked for.
    pub ticket: u64,
    /// What the store holds, by thread id.
    pub stored: HashMap<String, Stored>,
    /// Holds the store's answer for a thread until the test lets go.
    pub holds: HashMap<String, oneshot::Receiver<()>>,
    /// Holds the server's answer about the whole thread until the test
    /// lets go.
    pub ensure_hold: Option<oneshot::Receiver<()>>,
    /// Holds the answer to the second fetch of bodies, the folded ones',
    /// until the test lets go.
    pub folded_hold: Option<oneshot::Receiver<()>>,
    /// Holds the first answer about inline pictures until the test lets go.
    pub pictures_hold: Option<oneshot::Receiver<()>>,
    /// The message ids each fetch of inline pictures asked for.
    pub pictures_asked: Vec<Vec<String>>,
    /// What the store lists for the thread after Gmail answered.
    pub messages: Vec<MessageMeta>,
    /// The message ids each fetch of bodies asked for, oldest first.
    pub asked: Vec<Vec<String>>,
    /// What Gmail hands back, by message id.
    pub gmail: HashMap<String, MessageBody>,
    /// The pictures Gmail has for each message's `cid:` names.
    pub pictures: InlinePictures,
    pub thumbnails: HashMap<String, String>,
    pub invitation: Result<Option<Opened>, String>,
    pub busy: Result<Vec<String>, String>,
    /// What the calendar says about the series, in words.
    pub series: Result<Option<String>, String>,
    /// The series lines put on the card.
    pub series_lines: Vec<String>,
    /// The calendars the account offers a file's events.
    pub add_targets: Result<Vec<AddTo>, String>,
    /// The calendars put on the card, with the UID each list was for.
    pub targets_shown: Vec<(String, Vec<AddTo>)>,
    /// What the calendar's copy says about the invitation's event.
    pub on_calendar: Result<Option<Spot>, String>,
    /// The spots put on the card, with the UID each was for.
    pub spots: Vec<(String, Spot)>,
    /// What the calendar's copy gives for the hours around the invitation.
    pub strip: Result<Option<Strip>, String>,
    /// The start each strip was asked around, when a spot gave one.
    pub strip_asked: Vec<Option<EpochMillis>>,
    /// The strips put on the card, with the UID each was for.
    pub strips: Vec<(String, Strip)>,
    /// The invitation on the card while it offers no Show in Calendar.
    pub off_calendar: Option<Invitation>,
    pub flag_color: Option<FlagColor>,
    /// Whether the person gets mail at more than one address.
    pub several_addresses: bool,
    /// What the outbox holds, by row id.
    pub queued: HashMap<i64, Queued>,
    pub translation: Result<Vec<Option<String>>, String>,
    /// The Mark as Read setting.
    pub delay: Option<u32>,
    /// Whether the person is looking at the conversation.
    pub viewed: bool,
    pub language: Option<String>,
    pub requested_languages: Vec<String>,
    pub languages_during_translation: Vec<String>,
    pub language_revision: u64,
    pub destination: Result<String, String>,
    /// The languages the person never translates, by code.
    pub never: Vec<String>,
    /// The step the reader opens something else during.
    pub moves_on: Option<Step>,
    /// What opening something else does to the thread on screen. Another
    /// thread, unless a test says otherwise.
    pub moving: fn(&mut OpenThread),
    /// What the run asked for, oldest first.
    pub steps: Vec<Step>,
    /// The threads that went on screen, in order.
    pub shown: Vec<String>,
    pub cards: Vec<Card>,
    /// The invitations put on the card, by UID, and `None` for the card
    /// taken down.
    pub invitations: Vec<Option<String>>,
    /// Every card shown whole, for what it offered.
    pub event_cards: Vec<Showing>,
    pub marked: Vec<Target>,
    pub toasts: Vec<String>,
    /// Every whole page the window loaded, oldest first.
    pub loads: Vec<String>,
    /// The messages each patch replaced, oldest first.
    pub patches: Vec<Vec<String>>,
    /// The page on screen, with every patch applied.
    pub document: Option<Document>,
    /// The Read Receipts setting: ask, or never ask.
    pub offers_receipts: bool,
    /// What the store says about whether a receipt was answered.
    pub receipt_answered: Result<bool, String>,
    /// Holds the next answer to whether a receipt was answered until the
    /// test lets go.
    pub receipt_hold: Option<oneshot::Receiver<()>>,
    /// How sending or declining a receipt ends.
    pub receipt_answer: Result<(), String>,
    pub receipt_cards: Vec<ReceiptCard>,
    /// Sender addresses the store would warn about.
    pub doubted: Vec<String>,
    /// The doubt is a failed check, rather than a name known elsewhere.
    pub failed_check: bool,
    /// How often the store was asked about the senders.
    pub warning_asks: usize,
    /// The store is counting who is known.
    pub counting: bool,
    /// Every address said known or taken back.
    pub known: Vec<(String, bool)>,
    /// How saving a known address ends.
    pub know_answer: Result<(), String>,
    /// Every answer given, with whether it sent.
    pub receipt_answers: Vec<(String, bool)>,
    /// The Message-IDs the person's Sent mail holds, with each message's
    /// recipients.
    pub sent: Vec<(String, Vec<String>)>,
    /// The threads that cleaned HTML, one for each time it was asked.
    pub cleaners: Vec<std::thread::ThreadId>,
    /// Cleaning fails, as it does when the worker panics.
    pub clean_fails: bool,
    pub image_senders: Vec<String>,
    pub images_always_allowed: bool,
    /// The messages the store holds as held back, and as loaded.
    pub pictures_held: std::collections::BTreeSet<String>,
    pub pictures_loaded: std::collections::BTreeSet<String>,
    pub receipts_kept: std::collections::BTreeSet<String>,
}

pub struct FakeWindow(pub RefCell<Screen>);

/// A message of the fixture thread from Ann.
pub fn meta(id: &str, unread: bool) -> MessageMeta {
    MessageMeta {
        account_id: ACCOUNT,
        id: id.to_string(),
        thread_id: THREAD.to_string(),
        rfc822_msgid: None,
        from: Some(Address {
            name: Some("Ann".to_string()),
            email: "ann@example.com".to_string(),
        }),
        to: Vec::new(),
        cc: Vec::new(),
        subject: "Kite plans".to_string(),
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

/// A body in English, which the interface is in too.
pub fn body(text: &str) -> MessageBody {
    MessageBody {
        text: Some(text.to_string()),
        provenance: mailrs_domain::Provenance {
            delivered_to: Some(vec![]),
            reply_to: Some(vec![]),
            ..Default::default()
        },
        ..MessageBody::default()
    }
}

/// A body with an HTML part and no text part.
pub fn html_body(html: &str) -> MessageBody {
    MessageBody {
        html: Some(html.to_string()),
        provenance: mailrs_domain::Provenance {
            delivered_to: Some(vec![]),
            reply_to: Some(vec![]),
            ..Default::default()
        },
        ..MessageBody::default()
    }
}

/// A body in European Portuguese, which the card offers to translate.
pub fn portuguese() -> MessageBody {
    body(
        "Olá Ana, a reunião de amanhã fica para as dez horas. Não te esqueças de \
         trazer os documentos que eu te pedi, para podermos ver tudo com calma \
         antes de falar com o banco. Um abraço e até amanhã.",
    )
}

/// A body carrying an invitation to a meeting nobody has answered yet.
pub fn invited() -> MessageBody {
    MessageBody {
        calendar: Some(ics()),
        ..body("You are invited.")
    }
}

/// A loose message from the fixture file, as the desktop would hand it over.
pub fn loose() -> Loose {
    loose_with(crate::open_thread::loose::fixture_raw())
}

/// A loose message made of `raw`.
pub fn loose_with(raw: Vec<u8>) -> Loose {
    Loose {
        raw: std::sync::Arc::new(raw),
        account_id: ACCOUNT,
        has_account: true,
        origin: Origin::File("/tmp/kites.eml".into()),
    }
}

pub fn ics() -> String {
    [
        "BEGIN:VCALENDAR",
        "METHOD:REQUEST",
        "BEGIN:VEVENT",
        "UID:kites@example.com",
        "SEQUENCE:0",
        "SUMMARY:Kite flying",
        "DTSTART:20300310T090000Z",
        "DTEND:20300310T100000Z",
        "ORGANIZER;CN=Ann:mailto:ann@example.com",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
    .join("\r\n")
}

/// What reading that invitation gives back.
pub fn opened_invitation() -> Opened {
    Opened {
        invitation: mailrs_domain::invitation::read(&ics()).expect("the fixture reads"),
        also: Vec::new(),
        change: None,
        answer: None,
    }
}

/// What reading an invitation to one Tuesday of a weekly event gives
/// back. It carries no rule of its own.
pub fn opened_occurrence() -> Opened {
    let ics = ics().replace("SEQUENCE:0", "SEQUENCE:0\r\nRECURRENCE-ID:20300310T090000Z");
    Opened {
        invitation: mailrs_domain::invitation::read(&ics).expect("the fixture reads"),
        also: Vec::new(),
        change: None,
        answer: None,
    }
}

/// A ticket the fixture's sender published: no request, no answer.
pub fn opened_publish() -> Opened {
    let ics = ics().replace("METHOD:REQUEST", "METHOD:PUBLISH");
    Opened {
        invitation: mailrs_domain::invitation::read(&ics).expect("the fixture reads"),
        also: Vec::new(),
        change: None,
        answer: None,
    }
}

/// The account's own calendar, which a file's events go on.
pub fn personal() -> AddTo {
    AddTo {
        account_id: ACCOUNT,
        calendar: "primary".to_string(),
        label: "Personal".to_string(),
        primary: true,
    }
}

/// Where the fixture meeting sits on the calendar.
pub fn spot() -> Spot {
    Spot {
        account_id: ACCOUNT,
        calendar: "primary".to_string(),
        id: "kites".to_string(),
        start: 1_899_363_600_000,
    }
}

/// The hours around the fixture meeting, with nothing else on.
pub fn strip() -> Strip {
    Strip {
        heading: "Your morning".to_string(),
        hours: Vec::new(),
        blocks: Vec::new(),
        lanes: 1,
        verdict: Verdict::Free,
    }
}

/// What reading a cancellation of the fixture meeting gives back.
pub fn opened_cancellation() -> Opened {
    let ics = ics().replace("METHOD:REQUEST", "METHOD:CANCEL");
    Opened {
        invitation: mailrs_domain::invitation::read(&ics).expect("the fixture reads"),
        also: Vec::new(),
        change: None,
        answer: None,
    }
}

/// A body whose HTML shows a picture by `cid:`.
pub fn with_inline_picture() -> MessageBody {
    MessageBody {
        attachments: vec![mailrs_domain::Attachment {
            part_id: "2".to_string(),
            filename: "logo.png".to_string(),
            mime_type: "image/png".to_string(),
            size: 3,
            attachment_id: Some("a9".to_string()),
            content_id: Some("logo@kites".to_string()),
        }],
        ..html_body("<p>Our logo</p><img src=\"cid:logo@kites\">")
    }
}

/// A body with a picture attached, which wants a thumbnail.
pub fn with_picture() -> MessageBody {
    MessageBody {
        attachments: vec![mailrs_domain::Attachment {
            part_id: "2".to_string(),
            filename: "kite.png".to_string(),
            mime_type: "image/png".to_string(),
            size: 10,
            attachment_id: Some("a1".to_string()),
            content_id: None,
        }],
        ..body("A picture of the kite.")
    }
}

/// The row a reader clicks to open the fixture thread.
pub fn row(thread_id: &str) -> ThreadSummary {
    ThreadSummary {
        account_id: ACCOUNT,
        id: thread_id.to_string(),
        subject: "Kite plans".to_string(),
        from_email: "ann@example.com".to_string(),
        ..ThreadSummary::default()
    }
}

/// A message the outbox holds under row 7: to Ann, and stuck when
/// `problem` says why.
pub fn queued(problem: Option<&str>) -> Queued {
    let draft = crate::open_thread::queued::draft_to(ACCOUNT, "ann@example.com", "See you.");
    Queued {
        id: 7,
        account_id: ACCOUNT,
        subject: draft.subject.clone(),
        recipients: "ann@example.com".to_string(),
        composer: serde_json::to_string(&draft).expect("a draft writes"),
        problem: problem.map(str::to_string),
        attempts: 1,
        ..Queued::default()
    }
}

impl FakeWindow {
    /// A window with nothing open, where the store holds the fixture
    /// thread with one unread message and no body, and Gmail has that
    /// body.
    pub fn new() -> Rc<FakeWindow> {
        let stored = Stored {
            messages: vec![meta("m1", true)],
            bodies: HashMap::new(),
            left: false,
        };
        Rc::new(FakeWindow(RefCell::new(Screen {
            open: None,
            ticket: 0,
            stored: HashMap::from([(THREAD.to_string(), stored)]),
            holds: HashMap::new(),
            ensure_hold: None,
            folded_hold: None,
            pictures_hold: None,
            pictures_asked: Vec::new(),
            messages: vec![meta("m1", true)],
            asked: Vec::new(),
            gmail: HashMap::from([("m1".to_string(), body("Hello"))]),
            pictures: HashMap::from([(
                "m1".to_string(),
                HashMap::from([(
                    "logo@kites".to_string(),
                    InlineImage {
                        mime: "image/png".to_string(),
                        bytes: vec![1, 2, 3].into(),
                    },
                )]),
            )]),
            thumbnails: HashMap::from([("a1".to_string(), "data:image/png;base64,".to_string())]),
            invitation: Ok(Some(opened_invitation())),
            busy: Ok(vec!["Design crit".to_string()]),
            series: Ok(Some("Every Tuesday, 6 left".to_string())),
            series_lines: Vec::new(),
            add_targets: Ok(vec![personal()]),
            targets_shown: Vec::new(),
            on_calendar: Ok(None),
            spots: Vec::new(),
            strip: Ok(None),
            strip_asked: Vec::new(),
            strips: Vec::new(),
            off_calendar: None,
            flag_color: Some(FlagColor::Orange),
            several_addresses: false,
            queued: HashMap::new(),
            translation: Ok(vec![Some("Hello Ana".to_string())]),
            delay: Some(2),
            viewed: true,
            language: Some("English".into()),
            requested_languages: Vec::new(),
            languages_during_translation: Vec::new(),
            language_revision: 0,
            destination: Ok("The message goes to a model on this computer.".to_string()),
            never: Vec::new(),
            moves_on: None,
            moving: |open| open.thread_id = ELSEWHERE.to_string(),
            steps: Vec::new(),
            shown: Vec::new(),
            cards: Vec::new(),
            invitations: Vec::new(),
            event_cards: Vec::new(),
            marked: Vec::new(),
            toasts: Vec::new(),
            loads: Vec::new(),
            patches: Vec::new(),
            document: None,
            offers_receipts: true,
            receipt_answered: Ok(false),
            receipt_hold: None,
            receipt_answer: Ok(()),
            receipt_cards: Vec::new(),
            doubted: Vec::new(),
            failed_check: false,
            warning_asks: 0,
            counting: false,
            known: Vec::new(),
            know_answer: Ok(()),
            receipt_answers: Vec::new(),
            sent: Vec::new(),
            cleaners: Vec::new(),
            clean_fails: false,
            image_senders: Vec::new(),
            images_always_allowed: false,
            pictures_held: Default::default(),
            pictures_loaded: Default::default(),
            receipts_kept: Default::default(),
        })))
    }

    /// A window where Gmail and the store both hold `body` for m1.
    pub fn with_body(body: MessageBody) -> Rc<FakeWindow> {
        let window = FakeWindow::new();
        window.with(|screen| {
            screen.gmail.insert("m1".to_string(), body);
        });
        window
    }

    pub fn with<R>(&self, change: impl FnOnce(&mut Screen) -> R) -> R {
        change(&mut self.0.borrow_mut())
    }

    /// The run, with this window behind both ports.
    pub fn run(self: &Rc<Self>) -> ThreadRun {
        ThreadRun::new(
            Rc::clone(self) as Rc<dyn Desk>,
            Rc::clone(self) as Rc<dyn Effects>,
        )
    }

    pub fn steps(&self) -> Vec<Step> {
        self.0.borrow().steps.clone()
    }

    pub fn took(&self, step: Step) -> bool {
        self.0.borrow().steps.contains(&step)
    }

    /// The thread on screen, read.
    pub fn open<R>(&self, read: impl FnOnce(&OpenThread) -> R) -> Option<R> {
        self.0.borrow().open.as_ref().map(read)
    }

    /// Notes a step, and moves the reader on when the test asked for that
    /// to happen during this one.
    fn reached(&self, step: Step) {
        self.with(|screen| {
            screen.steps.push(step);
            if screen.moves_on == Some(step)
                && let Some(open) = screen.open.as_mut()
            {
                (screen.moving)(open);
            }
        });
    }

    /// Changes the thread on screen, as a named change on the view does.
    fn change<R: Default>(&self, step: Step, change: impl FnOnce(&mut OpenThread) -> R) -> R {
        self.reached(step);
        self.with(|screen| screen.open.as_mut().map(change).unwrap_or_default())
    }

    fn read<R: Default>(&self, read: impl FnOnce(&OpenThread) -> R) -> R {
        self.open(read).unwrap_or_default()
    }

    /// Draws the thread on screen, as the view does after a change it
    /// redraws for: a whole page loads, and a patch replaces articles in
    /// the one loaded before.
    fn draw(&self) {
        let theme = Theme {
            dark: false,
            accent: "#3584e4".to_string(),
            accent_text: "#1a5fb4".to_string(),
            summarize: false,
            colors: None,
            font: String::new(),
        };
        self.with(
            |screen| match screen.open.as_mut().map(|open| open.page(&theme)) {
                Some(Page::Whole(document)) => {
                    screen.loads.push(document.html(""));
                    screen.document = Some(document);
                }
                Some(Page::Patch(patch)) if !patch.is_empty() => {
                    screen
                        .patches
                        .push(patch.iter().map(|a| a.message_id.clone()).collect());
                    if let Some(document) = screen.document.as_mut() {
                        document.patch(&patch);
                    }
                }
                _ => {}
            },
        );
    }

    /// The page on screen now, as HTML.
    pub fn page(&self) -> String {
        self.with(|screen| {
            screen
                .document
                .as_ref()
                .map(|document| document.html(""))
                .unwrap_or_default()
        })
    }
}

impl OnScreen for FakeWindow {
    fn is_showing(&self, target: &Target) -> bool {
        self.read(|open| open.target() == *target)
    }
}

impl Desk for FakeWindow {
    fn open_thread(&self, read: &mut dyn FnMut(&OpenThread)) {
        if let Some(open) = self.0.borrow().open.as_ref() {
            read(open);
        }
    }

    fn start_loading(&self) -> u64 {
        self.with(|screen| {
            screen.ticket += 1;
            screen.ticket
        })
    }

    fn still_loading(&self, ticket: u64) -> bool {
        self.with(|screen| screen.ticket == ticket)
    }

    fn own_addresses(&self) -> Vec<String> {
        vec!["me@example.com".to_string()]
    }

    fn me(&self, _account_id: AccountId) -> Vec<String> {
        vec!["me@example.com".to_string()]
    }

    fn several_addresses(&self) -> bool {
        self.with(|screen| screen.several_addresses)
    }

    fn images_allowed(&self, senders: &[String]) -> bool {
        self.with(|screen| {
            screen.images_always_allowed
                || (!senders.is_empty()
                    && senders
                        .iter()
                        .all(|sender| screen.image_senders.contains(sender)))
        })
    }

    fn images_always_allowed(&self) -> bool {
        self.with(|screen| screen.images_always_allowed)
    }

    fn photos(&self, _senders: &[String], _checked: &HashSet<String>) -> crate::render::Photos {
        HashMap::new()
    }

    fn is_vip(&self, email: &str) -> bool {
        email == "ann@example.com"
    }

    fn invitation_off_calendar(&self) -> Option<Invitation> {
        self.with(|screen| screen.off_calendar.clone())
    }

    fn translation_destination(&self) -> Result<String, String> {
        self.with(|screen| screen.destination.clone())
    }

    fn preferences(&self) -> Preferences {
        self.with(|screen| Preferences {
            mark_read_delay: screen.delay,
            translation_language: screen.language.clone(),
            translation_revision: Some(screen.language_revision),
            never_translate: screen.never.clone(),
            offers_receipts: screen.offers_receipts,
            show_cards: false,
        })
    }

    fn viewed(&self) -> bool {
        self.with(|screen| screen.viewed)
    }
}

impl Effects for FakeWindow {
    fn stored(
        &self,
        _account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Stored, String>> {
        self.reached(Step::Stored);
        let (held, stored) = self.with(|screen| {
            (
                screen.holds.remove(&thread_id),
                screen.stored.get(&thread_id).cloned().unwrap_or_default(),
            )
        });
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.await;
            }
            Ok(stored)
        })
    }

    fn ensure_thread(
        &self,
        _account_id: AccountId,
        _thread_id: String,
    ) -> Answer<'_, Result<(), String>> {
        self.reached(Step::Ensure);
        let held = self.with(|screen| screen.ensure_hold.take());
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.await;
            }
            Ok(())
        })
    }

    fn checked_senders(
        &self,
        _account_id: AccountId,
        _thread_id: String,
    ) -> Answer<'_, HashSet<String>> {
        Box::pin(async { HashSet::new() })
    }

    fn thread_messages(
        &self,
        _account_id: AccountId,
        _thread_id: String,
    ) -> Answer<'_, Result<Vec<MessageMeta>, String>> {
        self.reached(Step::Messages);
        let messages = self.with(|screen| screen.messages.clone());
        Box::pin(async move { Ok(messages) })
    }

    fn bodies(
        &self,
        _account_id: AccountId,
        message_ids: Vec<String>,
    ) -> Answer<'_, Vec<(String, Result<MessageBody, String>)>> {
        self.reached(Step::Bodies);
        self.with(|screen| screen.asked.push(message_ids.clone()));
        let bodies: Vec<(String, Result<MessageBody, String>)> = self.with(|screen| {
            message_ids
                .into_iter()
                .map(|id| {
                    let body = screen.gmail.get(&id).cloned().ok_or("gone".to_string());
                    (id, body)
                })
                .collect()
        });
        let held = self.with(|screen| match screen.asked.len() {
            2 => screen.folded_hold.take(),
            _ => None,
        });
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.await;
            }
            bodies
        })
    }

    /// Cleans on a thread of its own, as the window cleans on a worker,
    /// and notes which thread did it.
    fn parse_loose(&self, raw: Arc<Vec<u8>>) -> Answer<'_, crate::open_thread::Parsed> {
        self.reached(Step::Parse);
        Box::pin(async move { crate::open_thread::loose::parse(&raw) })
    }

    fn clean(&self, html: ToClean) -> Answer<'_, HashMap<String, Cleaned>> {
        self.reached(Step::Clean);
        if self.with(|screen| screen.clean_fails) {
            let failed = html.stand_ins().failures();
            return Box::pin(async move { failed });
        }
        let (done, cleaned) = oneshot::channel();
        std::thread::spawn(move || {
            let made = (std::thread::current().id(), html.clean());
            let _ = done.send(made);
        });
        Box::pin(async move {
            let (worker, cleaned) = cleaned
                .await
                .unwrap_or_else(|_| (std::thread::current().id(), HashMap::new()));
            self.with(|screen| screen.cleaners.push(worker));
            cleaned
        })
    }

    fn inline_images(
        &self,
        _account_id: AccountId,
        bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, InlinePictures> {
        self.reached(Step::Images);
        let held = self.with(|screen| {
            let mut ids: Vec<String> = bodies.iter().map(|(id, _)| id.clone()).collect();
            ids.sort();
            screen.pictures_asked.push(ids);
            screen.pictures_hold.take()
        });
        let found = self.with(|screen| {
            bodies
                .into_iter()
                .map(|(id, _)| {
                    let pictures = screen.pictures.get(&id).cloned().unwrap_or_default();
                    (id, pictures)
                })
                .collect()
        });
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.await;
            }
            found
        })
    }

    fn thumbnails(
        &self,
        _account_id: AccountId,
        _bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, HashMap<String, String>> {
        self.reached(Step::Thumbnails);
        let found = self.with(|screen| screen.thumbnails.clone());
        Box::pin(async move { found })
    }

    fn open_invitation(
        &self,
        _account_id: AccountId,
        _message_id: String,
        _ics: String,
    ) -> Answer<'_, Result<Option<Opened>, String>> {
        self.reached(Step::OpenInvitation);
        let opened = self.with(|screen| screen.invitation.clone());
        Box::pin(async move { opened })
    }

    fn busy(
        &self,
        _account_id: AccountId,
        _invitation: Invitation,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        self.reached(Step::Busy);
        let busy = self.with(|screen| screen.busy.clone());
        Box::pin(async move { busy })
    }

    fn series(
        &self,
        _account_id: AccountId,
        _invitation: Invitation,
    ) -> Answer<'_, Result<Option<String>, String>> {
        self.reached(Step::Series);
        let series = self.with(|screen| screen.series.clone());
        Box::pin(async move { series })
    }

    fn add_targets(&self, _account_id: AccountId) -> Answer<'_, Result<Vec<AddTo>, String>> {
        self.reached(Step::AddTargets);
        let found = self.with(|screen| screen.add_targets.clone());
        Box::pin(async move { found })
    }

    fn on_calendar(
        &self,
        _account_id: AccountId,
        _invitation: Invitation,
    ) -> Answer<'_, Result<Option<Spot>, String>> {
        self.reached(Step::OnCalendar);
        let found = self.with(|screen| screen.on_calendar.clone());
        Box::pin(async move { found })
    }

    fn strip(
        &self,
        _account_id: AccountId,
        _invitation: Invitation,
        at: Option<EpochMillis>,
    ) -> Answer<'_, Result<Option<Strip>, String>> {
        self.reached(Step::Strip);
        let found = self.with(|screen| {
            screen.strip_asked.push(at);
            screen.strip.clone()
        });
        Box::pin(async move { found })
    }

    fn flag_color(
        &self,
        _account_id: AccountId,
        _thread_id: String,
    ) -> Answer<'_, Result<Option<FlagColor>, String>> {
        self.reached(Step::FlagColor);
        let color = self.with(|screen| screen.flag_color);
        Box::pin(async move { Ok(color) })
    }

    fn translate(
        &self,
        into: String,
        _pieces: Vec<String>,
    ) -> Answer<'_, Result<Vec<Option<String>>, String>> {
        self.reached(Step::Translate);
        self.with(|screen| {
            screen.requested_languages.push(into);
            for language in std::mem::take(&mut screen.languages_during_translation) {
                screen.language_revision += 1;
                screen.language = Some(language);
            }
        });
        let said = self.with(|screen| screen.translation.clone());
        Box::pin(async move { said })
    }

    fn sleep(&self, _seconds: u32) -> Answer<'_, ()> {
        self.reached(Step::Sleep);
        Box::pin(async {})
    }

    fn show(&self, thread: OpenThread) {
        self.reached(Step::Show);
        self.with(|screen| {
            screen.shown.push(thread.thread_id.clone());
            screen.open = Some(thread);
        });
        self.draw();
    }

    fn queued(&self, id: i64) -> Answer<'_, Result<Option<Queued>, String>> {
        self.reached(Step::Queued);
        let found = self.with(|screen| screen.queued.get(&id).cloned());
        Box::pin(async move { Ok(found) })
    }

    fn receipt_answered(
        &self,
        _account_id: AccountId,
        _message_id: String,
    ) -> Answer<'_, Result<bool, String>> {
        self.reached(Step::ReceiptAnswered);
        let (answered, held) =
            self.with(|screen| (screen.receipt_answered.clone(), screen.receipt_hold.take()));
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.await;
            }
            answered
        })
    }

    fn pictures_seen(
        &self,
        _account_id: AccountId,
        held: Vec<String>,
        loaded: Vec<String>,
    ) -> Answer<'_, ()> {
        self.with(|screen| {
            for id in held {
                if !screen.pictures_loaded.contains(&id) {
                    screen.pictures_held.insert(id);
                }
            }
            for id in loaded {
                screen.pictures_held.remove(&id);
                screen.pictures_loaded.insert(id);
            }
        });
        Box::pin(async {})
    }

    fn receipt_kept(&self, _account_id: AccountId, message_id: String) -> Answer<'_, ()> {
        self.with(|screen| screen.receipts_kept.insert(message_id));
        Box::pin(async {})
    }

    fn bookings(
        &self,
        _account_id: AccountId,
        _thread_id: String,
        _bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, Result<super::BookingCards, String>> {
        Box::pin(async { Ok(None) })
    }

    fn answer_receipt(
        &self,
        _account_id: AccountId,
        message_id: String,
        send: bool,
    ) -> Answer<'_, Result<(), String>> {
        self.reached(Step::AnswerReceipt);
        let answer = self.with(|screen| {
            screen.receipt_answers.push((message_id, send));
            screen.receipt_answer.clone()
        });
        Box::pin(async move { answer })
    }

    fn warnings(
        &self,
        _account_id: AccountId,
        _own: Vec<String>,
        received: Vec<Received>,
    ) -> Answer<'_, Result<Judged, String>> {
        // Warns about every message from an address the test doubts.
        let found = self.with(|screen| {
            screen.warning_asks += 1;
            received
                .into_iter()
                .filter(|one| screen.doubted.contains(&one.email))
                .map(|one| {
                    let warned = Warned {
                        address: one.email.clone(),
                        name: one.email,
                        doubt: match screen.failed_check {
                            true => Warning::Unconfirmed,
                            false => Warning::KnownName {
                                known: "ann@old.example".into(),
                                first_message: None,
                            },
                        },
                    };
                    (one.message_id, warned)
                })
                .collect()
        });
        let counting = self.with(|screen| screen.counting);
        Box::pin(async move {
            Ok(Judged {
                warnings: found,
                counting,
            })
        })
    }

    fn know_sender(&self, address: String, known: bool) -> Answer<'_, Result<(), String>> {
        let answer = self.with(|screen| {
            screen.known.push((address, known));
            screen.know_answer.clone()
        });
        Box::pin(async move { answer })
    }

    fn sent_recipients(
        &self,
        _account_id: AccountId,
        rfc822_msgid: String,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        self.reached(Step::SentCopy);
        let recipients = self.with(|screen| {
            screen
                .sent
                .iter()
                .filter(|(id, _)| *id == rfc822_msgid)
                .flat_map(|(_, to)| to.clone())
                .collect()
        });
        Box::pin(async move { Ok(recipients) })
    }

    fn sender_vip(&self, _vip: bool) {}

    fn messages_arrived(&self, fresh: Vec<MessageMeta>) -> Vec<String> {
        let missing = self.change(Step::MessagesArrived, |open| open.take_messages(&fresh));
        if missing.is_empty() {
            self.draw();
        }
        missing
    }

    fn replace_messages(&self, fresh: Vec<MessageMeta>) -> bool {
        let changed = self.change(Step::Replace, |open| open.replace_messages(fresh));
        if !changed {
            self.draw();
        }
        changed
    }

    fn bodies_arrived(&self, fetched: Fetched) {
        self.change(Step::BodiesArrived, |open| {
            open.take_bodies(fetched.bodies, fetched.cleaned)
        });
        self.draw();
    }

    fn cleaned(&self, cleaned: HashMap<String, Cleaned>) {
        self.change(Step::Cleaned, |open| open.take_cleaned(cleaned));
        self.draw();
    }

    fn images_arrived(&self, found: InlinePictures) {
        self.change(Step::ImagesArrived, |open| open.take_images(found));
        self.draw();
    }

    fn thumbnails_arrived(&self, found: HashMap<String, String>) {
        self.change(Step::ThumbnailsArrived, |open| {
            open.thumbnails.extend(found)
        });
        self.draw();
    }

    fn render_buttons(&self) {
        self.reached(Step::Buttons);
    }

    fn clear(&self) {
        self.reached(Step::Clear);
        self.with(|screen| screen.open = None);
    }

    fn show_invitation(&self, showing: Option<Showing>) {
        let at = showing.as_ref().map(|showing| showing.message_id.clone());
        self.change(Step::ShowInvitation, |open| open.take_invitation_place(at));
        self.draw();
        self.with(|screen| {
            if let Some(showing) = showing.as_ref() {
                screen.event_cards.push(showing.clone());
            }
            screen.invitations.push(
                showing
                    .as_ref()
                    .map(|showing| showing.invitation.uid.clone()),
            );
            screen.off_calendar = showing.map(|showing| showing.invitation);
        });
    }

    fn offer_calendar_access(&self, _account_id: AccountId) {
        self.reached(Step::OfferCalendarAccess);
    }

    fn clashes(&self, _uid: String, _busy: Vec<String>) {
        self.reached(Step::Clashes);
    }

    fn series_known(&self, _uid: String, line: String) {
        self.reached(Step::SeriesKnown);
        self.with(|screen| screen.series_lines.push(line));
    }

    fn add_targets_known(&self, uid: String, targets: Vec<AddTo>) {
        self.reached(Step::AddTargetsKnown);
        self.with(|screen| screen.targets_shown.push((uid, targets)));
    }

    fn on_calendar_known(&self, uid: String, spot: Spot) {
        self.reached(Step::OnCalendarKnown);
        self.with(|screen| {
            screen.spots.push((uid, spot));
            screen.off_calendar = None;
        });
    }

    fn strip_known(&self, uid: String, strip: Strip) {
        self.reached(Step::StripKnown);
        self.with(|screen| screen.strips.push((uid, strip)));
    }

    fn start_engines(&self) {
        self.reached(Step::Engines);
    }

    fn translation_card(&self, card: Card) {
        self.reached(Step::Card);
        self.with(|screen| screen.cards.push(card));
    }

    fn bookings_known(&self, _message_id: String, _cards: Vec<crate::render::cards::Card>) {}

    fn receipt_card(&self, card: ReceiptCard) {
        self.change(Step::ReceiptCard, |open| {
            open.take_receipt_card(card.clone())
        });
        self.with(|screen| screen.receipt_cards.push(card));
        self.draw();
    }

    fn warnings_known(&self, warnings: HashMap<String, Warned>) {
        if let Some(open) = self.0.borrow_mut().open.as_mut() {
            open.take_warnings(warnings);
        }
        self.draw();
    }

    fn sender_known(&self, message_id: String, known: bool) {
        if let Some(open) = self.0.borrow_mut().open.as_mut() {
            open.take_sender_known(&message_id, known);
        }
        self.draw();
    }

    fn report_checked(&self, message_id: String, sent: bool) {
        self.change(Step::ReportChecked, |open| {
            open.report_checked(message_id, sent)
        });
        self.draw();
    }

    fn translated(&self, message_id: String, translation: Translation) {
        let card = Card::Done {
            from: translation.from,
            cut: translation.cut,
            shown: true,
        };
        let kept = self.change(Step::Translated, |open| {
            open.take_translation(message_id, translation)
        });
        if !kept {
            return;
        }
        self.with(|screen| screen.cards.push(card));
        self.draw();
    }

    fn keep_translations(&self, into: &str) {
        let changed = self.with(|screen| {
            screen
                .open
                .as_mut()
                .is_some_and(|open| open.keep_translations(into))
        });
        if changed {
            self.draw();
        }
    }

    fn turn_translation(&self, message_id: &str) -> bool {
        let turned = self.change(Step::Turn, |open| open.turn_translation(message_id));
        let Some((from, cut, shown)) = turned else {
            return false;
        };
        self.with(|screen| screen.cards.push(Card::Done { from, cut, shown }));
        self.draw();
        true
    }

    fn engine_answered(&self, message_id: String, read: Read) -> bool {
        let opened = self.change(Step::EngineAnswered, |open| {
            open.take_engine_answer(message_id, read)
        });
        self.draw();
        opened
    }

    fn set_flag_color(&self, color: Option<FlagColor>) {
        self.change(Step::SetFlag, |open| open.flag_color = color);
    }

    fn unsent_changed(&self, unsent: Unsent) {
        self.change(Step::Unsent, |open| open.take_unsent(unsent));
    }

    fn mark_read(&self, target: Target) {
        self.reached(Step::MarkRead);
        self.with(|screen| screen.marked.push(target));
    }

    fn toast(&self, text: String) {
        self.with(|screen| screen.toasts.push(text));
    }
}
