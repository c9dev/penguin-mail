//! The open conversation, as Swift shows it, under both owners. A
//! recording `ThreadSink` keeps every page and patch in the order Swift
//! would get them.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use futures::future::{BoxFuture, LocalBoxFuture};
use mailrs_client::core::Core;
use mailrs_client::settings::{MarkRead, RemoteImages};
use mailrs_ffi::Scaler;
use mailrs_ffi::{
    ArticlePatch, AttachmentRow, ImageOffer, PenguinMail, PreviewData, SettingsHandle, ThemeKind,
    ThreadHandle, ThreadHold, ThreadKey, ThreadSink,
};

/// One call the sink heard.
#[derive(Debug, Clone)]
enum Seen {
    Whole {
        html: String,
        base_url: String,
        images_allowed: bool,
    },
    Patch(Vec<ArticlePatch>),
    Attachments(Vec<AttachmentRow>),
    OfferImages(Option<ImageOffer>),
    Remember(#[allow(dead_code)] Option<mailrs_ffi::RememberData>),
    Card(#[allow(dead_code)] Option<mailrs_ffi::TranslationCardData>),
    Seal(Option<mailrs_ffi::SealData>),
    Band(bool),
    Invitation(#[allow(dead_code)] Option<Box<mailrs_ffi::InvitationCardData>>),
    Toast(String),
    Cleared,
}

struct Recorder(async_channel::Sender<Seen>);

impl ThreadSink for Recorder {
    fn whole(&self, html: String, base_url: String, images_allowed: bool) {
        let _ = self.0.try_send(Seen::Whole {
            html,
            base_url,
            images_allowed,
        });
    }
    fn patch(&self, articles: Vec<ArticlePatch>) {
        let _ = self.0.try_send(Seen::Patch(articles));
    }
    fn attachments(&self, items: Vec<AttachmentRow>) {
        let _ = self.0.try_send(Seen::Attachments(items));
    }
    fn offer_images(&self, offer: Option<ImageOffer>) {
        let _ = self.0.try_send(Seen::OfferImages(offer));
    }
    fn offer_remember(&self, offer: Option<mailrs_ffi::RememberData>) {
        let _ = self.0.try_send(Seen::Remember(offer));
    }
    fn translation(&self, card: Option<mailrs_ffi::TranslationCardData>) {
        let _ = self.0.try_send(Seen::Card(card));
    }
    fn seal(&self, seal: Option<mailrs_ffi::SealData>) {
        let _ = self.0.try_send(Seen::Seal(seal));
    }
    fn list_band(&self, offered: bool) {
        let _ = self.0.try_send(Seen::Band(offered));
    }
    fn invitation(&self, card: Option<mailrs_ffi::InvitationCardData>) {
        let _ = self.0.try_send(Seen::Invitation(card.map(Box::new)));
    }
    fn toast(&self, text: String) {
        let _ = self.0.try_send(Seen::Toast(text));
    }
    fn cleared(&self) {
        let _ = self.0.try_send(Seen::Cleared);
    }
}

/// A conversation on screen and what its sink heard, in order.
struct Shown {
    thread: Arc<ThreadHandle>,
    seen: async_channel::Receiver<Seen>,
    log: Vec<Seen>,
}

impl Shown {
    fn new(thread: Arc<ThreadHandle>, seen: async_channel::Receiver<Seen>) -> Shown {
        Shown {
            thread,
            seen,
            log: Vec::new(),
        }
    }

    fn open(running: &Running) -> Shown {
        let (sink, seen) = async_channel::unbounded();
        let thread =
            Arc::clone(&running.mail).open_thread(Arc::new(Recorder(sink)), ThemeKind::Light);
        thread.set_viewed(true);
        Shown::new(thread, seen)
    }

    /// Takes what the sink hears until `done` says the page is where the
    /// test wants it.
    fn until(&mut self, running: &mut Running, what: &str, done: impl Fn(&Shown) -> bool) {
        while !done(self) {
            let seen = self.seen.clone();
            let next = running
                .wait_for(30, what, async move { seen.recv().await })
                .expect("the sink is open");
            self.log.push(next);
        }
    }

    /// Takes what the sink hears for `secs`, for a test that wants to know
    /// nothing more came.
    fn settle(&mut self, running: &mut Running, secs: u64) {
        let seen = self.seen.clone();
        let heard = running.wait(secs + 30, async move {
            let mut heard = Vec::new();
            loop {
                let next = crate::common::within(secs, seen.recv()).await;
                match next {
                    Some(Ok(next)) => heard.push(next),
                    _ => return heard,
                }
            }
        });
        self.log.extend(heard);
    }

    /// The latest offer to load pictures.
    fn offer(&self) -> Option<ImageOffer> {
        self.log.iter().rev().find_map(|seen| match seen {
            Seen::OfferImages(offer) => Some(offer.clone()),
            _ => None,
        })?
    }

    fn wholes(&self) -> Vec<&str> {
        self.log
            .iter()
            .filter_map(|seen| match seen {
                Seen::Whole { html, .. } => Some(html.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// A demo thread, found by its subject, with its messages' ids.
#[derive(Debug, Clone)]
struct Demo {
    key: ThreadKey,
    messages: Vec<String>,
}

fn demo_thread(running: &mut Running, subject: &'static str) -> Demo {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, Demo> {
                Box::pin(async move {
                    core.read(move |c| {
                        let (account, thread_id): (i64, String) = c.query_row(
                            "SELECT account_id, id FROM threads WHERE subject = ?1",
                            [subject],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )?;
                        let messages =
                            mailrs_store::messages::thread_messages(c, account, &thread_id)?
                                .into_iter()
                                .map(|m| m.id)
                                .collect();
                        Ok(Demo {
                            key: ThreadKey {
                                account,
                                thread_id,
                                message_id: None,
                            },
                            messages,
                        })
                    })
                    .await
                    .expect("the demo thread")
                })
            }),
        )
        .unwrap()
}

/// A keyring with one key of Ada's, and the environment pointing at it for
/// as long as this lives.
struct Gpg {
    home: tempfile::TempDir,
    pgp: mailrs_pgp::Pgp,
    _var: crate::common::DemoVar,
}

impl Drop for Gpg {
    fn drop(&mut self) {
        // The agent gpg started for the throwaway keyring goes with it.
        let _ = std::process::Command::new("gpgconf")
            .arg("--homedir")
            .arg(self.home.path())
            .args(["--kill", "gpg-agent"])
            .status();
    }
}

/// A keyring whose agent can never put a pinentry up. None when this
/// computer has no gpg, which fails the test when
/// `PENGUIN_MAIL_REQUIRE_CRYPTO` is set.
fn gpg() -> Option<Gpg> {
    let Ok(pgp) = mailrs_pgp::Pgp::find() else {
        eprintln!("skipping: no gpg on PATH");
        if std::env::var_os("PENGUIN_MAIL_REQUIRE_CRYPTO").is_some() {
            panic!("PENGUIN_MAIL_REQUIRE_CRYPTO is set and gpg is missing");
        }
        return None;
    };
    let home = tempfile::tempdir().expect("a temp directory");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    // Without this the agent asks the person at the keyboard.
    std::fs::write(
        home.path().join("gpg-agent.conf"),
        "pinentry-program /bin/false\n",
    )
    .unwrap();
    let made = std::process::Command::new(pgp.program())
        .args(["--batch", "--no-tty", "--homedir"])
        .arg(home.path())
        .args([
            "--passphrase",
            "",
            "--quick-generate-key",
            "Ada Lovelace <ada@example.test>",
        ])
        .args(["future-default", "default", "0"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("gpg runs");
    assert!(made.success(), "gpg could not make a test key");
    let pgp = pgp.with_home(home.path());
    // The demo reads its keyring from the environment, as the app does.
    let var = crate::common::DemoVar::set("GNUPGHOME", home.path());
    Some(Gpg {
        home,
        pgp,
        _var: var,
    })
}

impl Gpg {
    /// `entity` as mail from Ada to Dana about `subject`.
    fn mail(&self, entity: Vec<u8>, subject: &str) -> Vec<u8> {
        let mut raw = format!(
            "From: Ada Lovelace <ada@example.test>\r\nTo: Dana <dana@fastmail.example>\r\n\
             Subject: {subject}\r\nDate: Thu, 17 Dec 2026 09:00:00 +0000\r\n\
             Message-ID: <{}@example.test>\r\nMIME-Version: 1.0\r\n",
            subject.replace(' ', "-")
        )
        .into_bytes();
        raw.extend(entity);
        raw
    }

    fn signed(&self) -> Vec<u8> {
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nThe garden gate is mended.\r\n";
        self.mail(
            self.pgp.sign(part, "ada@example.test").expect("gpg signs"),
            "Signed gate news",
        )
    }

    fn encrypted(&self) -> Vec<u8> {
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nThe shed code is 4417.\r\n";
        let readers = mailrs_pgp::Readers::named(["ada@example.test"]);
        self.mail(
            self.pgp
                .encrypt(part, &readers, Some("ada@example.test"))
                .expect("gpg encrypts"),
            "Sealed shed news",
        )
    }
}

/// Delivers `raw` to the demo's IMAP account and waits for the thread it
/// makes to reach the store.
fn deliver_and_find(running: &mut Running, raw: Vec<u8>, subject: &'static str) -> Demo {
    let rota = demo_thread(running, "Allotment rota for October");
    let account = rota.key.account;
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    let imap = core.demo_imap(account).expect("the IMAP demo account");
                    imap.deliver("INBOX", raw, mailrs_sync::now_millis());
                })
            }),
        )
        .unwrap();
    for _ in 0..60 {
        // The sync checks on its own schedule; Check Mail is what a person presses.
        running.mail.check_mail(Some(account));
        let mail = Arc::clone(&running.mail);
        let found = running
            .wait(
                30,
                mail.on_owner(move |core| -> LocalBoxFuture<'static, Option<Demo>> {
                    Box::pin(async move {
                        core.read(move |c| {
                            let thread_id: String = c.query_row(
                                "SELECT id FROM threads WHERE subject = ?1 AND account_id = ?2",
                                rusqlite::params![subject, account],
                                |row| row.get(0),
                            )?;
                            Ok(Demo {
                                key: ThreadKey {
                                    account,
                                    thread_id,
                                    message_id: None,
                                },
                                messages: Vec::new(),
                            })
                        })
                        .await
                        .ok()
                    })
                }),
            )
            .unwrap();
        if let Some(found) = found {
            return found;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    panic!("the delivered message never reached the store");
}

fn last_seal(open: &Shown) -> Option<mailrs_ffi::SealData> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Seal(seal) => Some(seal.clone()),
        _ => None,
    })?
}

#[test]
fn a_signed_message_shows_its_seal() {
    let _demo = demo_lock();
    let Some(gpg) = gpg() else {
        return;
    };
    let raw = gpg.signed();
    let mut running = Running::open(crate::common::Mode::Thread);
    let signed = deliver_and_find(&mut running, raw, "Signed gate news");
    let mut open = Shown::open(&running);
    open.thread.show(signed.key.clone());
    open.until(&mut running, "the seal", |o| last_seal(o).is_some());
    let seal = last_seal(&open).unwrap();
    // Ada's own key signed it, and it is one of the keys the person holds.
    assert_eq!(seal.title, "Signed by Ada Lovelace <ada@example.test>");
    assert_eq!(seal.tone, mailrs_ffi::SealTone::Good, "{seal:?}");
    assert_eq!(
        seal.tone_name, "Checked",
        "the icon is named for a screen reader"
    );
}

#[test]
fn an_encrypted_message_reads_with_the_fixture_key() {
    let _demo = demo_lock();
    let Some(gpg) = gpg() else {
        return;
    };
    let raw = gpg.encrypted();
    let mut running = Running::open(crate::common::Mode::Thread);
    let sealed = deliver_and_find(&mut running, raw, "Sealed shed news");
    let mut open = Shown::open(&running);
    open.thread.show(sealed.key.clone());
    // What was inside the encryption replaces the ciphertext on the page.
    open.until(&mut running, "the opened body", |o| {
        o.log.iter().any(|seen| match seen {
            Seen::Whole { html, .. } => html.contains("The shed code is 4417."),
            Seen::Patch(articles) => articles
                .iter()
                .any(|a| a.html.contains("The shed code is 4417.")),
            _ => false,
        })
    });
    open.until(&mut running, "the seal", |o| last_seal(o).is_some());
}

#[test]
fn a_reply_to_a_message_that_arrived_encrypted_starts_encrypted() {
    let _demo = demo_lock();
    let Some(gpg) = gpg() else {
        return;
    };
    let raw = gpg.encrypted();
    let mut running = Running::open(crate::common::Mode::Thread);
    let sealed = deliver_and_find(&mut running, raw, "Sealed shed news");
    let mut open = Shown::open(&running);
    open.thread.show(sealed.key.clone());
    open.until(&mut running, "the seal", |o| last_seal(o).is_some());
    let mail = Arc::clone(&running.mail);
    let key = sealed.key.clone();
    let reply = running
        .wait(
            30,
            mail.respond(mailrs_ffi::ReplyKindData::Reply, key, None),
        )
        .expect("the reply opens");
    assert!(
        reply.encrypt,
        "a reply to what arrived encrypted starts encrypted"
    );
    assert!(
        reply.html.contains("The shed code is 4417.")
            || reply.markdown.contains("The shed code is 4417."),
        "the quote is what was read, not the ciphertext: {reply:?}"
    );
}

#[test]
fn closing_the_conversation_drops_the_engine_answer() {
    let _demo = demo_lock();
    let Some(gpg) = gpg() else {
        return;
    };
    let raw = gpg.signed();
    let mut running = Running::open(crate::common::Mode::Thread);
    let signed = deliver_and_find(&mut running, raw, "Signed gate news");
    let (held, holding) = async_channel::unbounded();
    let (release, released) = futures::channel::oneshot::channel();
    let hold = Arc::new(HoldActed {
        call: "engine",
        held,
        release: Mutex::new(Some(released)),
    });
    let (sink, seen) = async_channel::unbounded();
    let thread = PenguinMail::open_thread_holding(
        &Arc::clone(&running.mail),
        Arc::new(Recorder(sink)),
        ThemeKind::Light,
        hold,
    );
    let mut open = Shown::new(thread, seen);
    open.thread.show(signed.key.clone());
    // gpg has answered and the answer waits to be handed over.
    running.wait(30, holding.recv()).unwrap();
    open.thread.clear();
    open.until(&mut running, "the page to go", |o| {
        o.log.iter().any(|s| matches!(s, Seen::Cleared))
    });
    let since = open.log.len();
    release.send(()).unwrap();
    open.settle(&mut running, 2);
    assert!(
        open.log[since..]
            .iter()
            .all(|seen| !matches!(seen, Seen::Seal(Some(_)))),
        "a seal for a conversation that left: {:?}",
        &open.log[since..]
    );
}

fn last_invitation(open: &Shown) -> Option<mailrs_ffi::InvitationCardData> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Invitation(card) => Some(card.clone().map(|card| *card)),
        _ => None,
    })?
}

#[test]
fn a_demo_invitation_shows_its_card() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        let card = last_invitation(&open).unwrap();
        assert_eq!(card.title, "Offline editor design review", "{mode:?}");
        assert!(card.answerable, "{mode:?}");
        assert_eq!(card.answers.len(), 3, "{mode:?}");
        assert!(card.answers.iter().all(|a| !a.pressed), "{mode:?}");
        // Four times near the asked one, and Pick a Time last.
        assert_eq!(card.proposals.len(), 5, "{mode:?}");
        assert_eq!(card.proposals.last().map(|p| p.at), Some(None), "{mode:?}");
        assert!(
            card.meta
                .as_deref()
                .is_some_and(|m| m.contains("organizer")),
            "{mode:?}: {:?}",
            card.meta
        );
    }
}

#[test]
fn closing_the_conversation_drops_the_card() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        // Leaving takes the card down, and nothing the calendar says after
        // that puts one back.
        open.thread.clear();
        open.until(&mut running, "the card to go", |o| {
            o.log.iter().rev().find_map(|s| match s {
                Seen::Invitation(card) => Some(card.is_none()),
                _ => None,
            }) == Some(true)
        });
        let since = open.log.len();
        open.settle(&mut running, 2);
        assert!(
            open.log[since..]
                .iter()
                .all(|s| !matches!(s, Seen::Invitation(Some(_)))),
            "{mode:?}: a card for a conversation that left"
        );
    }
}

#[test]
fn a_no_to_a_whole_series_is_asked_about_with_its_meetings() {
    use mailrs_ffi::InvitationAnswerKind::{No, Yes};
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let planning = demo_thread(&mut running, "Updated invitation: Sprint planning");
        let mut open = Shown::open(&running);
        open.thread.show(planning.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        let thread = Arc::clone(&open.thread);
        let mut asked = |kind, series| {
            let thread = Arc::clone(&thread);
            running
                .wait(30, async move { thread.decline_question(kind, series).await })
                .unwrap()
        };
        let line = asked(No, true).expect("a No to every meeting is asked about");
        assert!(line.starts_with("Decline "), "{line}");
        assert!(line.contains("of this series?"), "{line}");
        assert_eq!(asked(No, false), None);
        assert_eq!(asked(Yes, true), None);
    }
}

#[test]
fn answering_the_demo_invitation_says_the_calendar_changed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        // What the start-up passes said is not the answer's.
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.calendar_tick_for_tests());
        while running.events.try_recv().is_ok() {}
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move {
                thread
                    .answer_invitation(mailrs_ffi::InvitationAnswerKind::Yes, false, None)
                    .await
            })
            .expect("the answer goes");
        let events = running.events.clone();
        let heard = running.wait(30, async move {
            while let Ok(event) = events.recv().await {
                if matches!(event, mailrs_ffi::EngineEvent::CalendarChanged) {
                    return true;
                }
            }
            false
        });
        assert!(heard, "{mode:?}: the calendar was told it changed");
    }
}

/// Counts the pages an open calendar draws.
#[derive(Default)]
struct Pages(std::sync::atomic::AtomicUsize);

impl mailrs_ffi::CalendarSink for Pages {
    fn bar(&self, _bar: mailrs_ffi::CalendarBarData) {}

    fn page(&self, _page: mailrs_ffi::CalendarPageData) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn scroll(&self, _hour: f64) {}

    fn agenda(&self, _change: mailrs_ffi::AgendaChange) {}

    fn results(&self, _days: Vec<mailrs_ffi::AgendaDayData>, _none: Option<String>) {}
    fn sidebar(&self, _sidebar: mailrs_ffi::CalendarSidebarData) {}
    fn waiting(&self, _cards: Vec<mailrs_ffi::WaitingCardData>) {}
    fn nudge_over(&self, _spot: mailrs_ffi::EventSpotData, _done: bool) {}
    fn show_details(&self, _details: mailrs_ffi::EventDetailsData) {}
}

#[test]
fn answering_the_demo_invitation_draws_an_open_calendar_again() {
    use std::sync::atomic::Ordering;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        let pages = Arc::new(Pages::default());
        let mail = Arc::clone(&running.mail);
        let _calendar = running
            .wait(
                30,
                mail.open_calendar(Arc::clone(&pages) as Arc<dyn mailrs_ffi::CalendarSink>),
            )
            .unwrap();
        for _ in 0..300 {
            if pages.0.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // What the start-up passes drew is not the answer's.
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.calendar_tick_for_tests());
        std::thread::sleep(std::time::Duration::from_millis(800));
        let before = pages.0.load(Ordering::SeqCst);
        assert!(before > 0, "{mode:?}: the calendar drew once");
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move {
                thread
                    .answer_invitation(mailrs_ffi::InvitationAnswerKind::Yes, false, None)
                    .await
            })
            .expect("the answer goes");
        let mut drew = false;
        for _ in 0..300 {
            if pages.0.load(Ordering::SeqCst) > before {
                drew = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(drew, "{mode:?}: the open calendar drew again");
    }
}

#[test]
fn answering_a_demo_invitation_sends_the_reply() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move {
                thread
                    .answer_invitation(mailrs_ffi::InvitationAnswerKind::Yes, false, None)
                    .await
            })
            .expect("the answer goes");
        assert!(
            said.toast.starts_with("Replied Yes."),
            "{mode:?}: {}",
            said.toast
        );
        // The card now shows the answer, and says where it went.
        open.until(&mut running, "the pressed answer", |o| {
            last_invitation(o).is_some_and(|card| {
                card.answers
                    .iter()
                    .any(|a| a.pressed && a.kind == mailrs_ffi::InvitationAnswerKind::Yes)
                    && card.went.is_some()
            })
        });
        // A proposal is a question: the answer stays where it was.
        let card = last_invitation(&open).unwrap();
        let at = card
            .proposals
            .iter()
            .find_map(|p| p.at)
            .expect("a time to propose");
        let thread = Arc::clone(&open.thread);
        let proposed = running
            .wait(
                30,
                async move { thread.propose_invitation(at, false).await },
            )
            .expect("the proposal goes");
        assert_eq!(
            proposed, "New time proposed. The organizer decides.",
            "{mode:?}"
        );
        open.until(&mut running, "the proposal line", |o| {
            last_invitation(o).is_some_and(|card| {
                card.went
                    .as_deref()
                    .is_some_and(|w| w.starts_with("Proposed a new time"))
                    && card.answers.iter().any(|a| a.pressed)
            })
        });
    }
}

#[test]
fn an_answer_after_close_still_goes_and_says_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "invitation",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some()
        });
        let thread = Arc::clone(&open.thread);
        let answered = running.call(async move {
            thread
                .answer_invitation(mailrs_ffi::InvitationAnswerKind::No, false, None)
                .await
        });
        // The answer went and waits to be told to the card.
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        let since = open.log.len();
        release.send(()).unwrap();
        let said = running
            .wait(30, answered.recv())
            .unwrap()
            .expect("the answer still goes");
        assert_eq!(
            said.toast, "",
            "{mode:?}: the toast for a conversation that left"
        );
        open.settle(&mut running, 2);
        assert!(
            open.log[since..]
                .iter()
                .all(|s| !matches!(s, Seen::Invitation(Some(_)))),
            "{mode:?}: a card for a conversation that left"
        );
    }
}

/// Whether the list band is up, as the sink last heard.
fn band(open: &Shown) -> Option<bool> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Band(offered) => Some(*offered),
        _ => None,
    })
}

const NEWSLETTER: &str = "Three things to do with a glut of tomatoes";
const SALE: &str = "20% off travel guides this weekend";

#[test]
fn a_demo_list_message_unsubscribes_in_one_click() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let list = demo_thread(&mut running, NEWSLETTER);
        let mut open = Shown::open(&running);
        open.thread.show(list.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        let asked = running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the question");
        let mailrs_ffi::UnsubscribeStep::Confirm {
            heading,
            body,
            lines,
            verb,
        } = asked
        else {
            panic!("{mode:?}: {asked:?}");
        };
        assert_eq!(heading, "Unsubscribe from Cedar Kitchen?", "{mode:?}");
        // One request and no page, so there is nothing to say about loading one.
        assert_eq!(body, None, "{mode:?}");
        assert_eq!(verb, "Unsubscribe", "{mode:?}");
        assert_eq!(lines.len(), 1, "{mode:?}");
        assert_eq!(
            lines[0].text, "ask the sender to take you off the list",
            "{mode:?}"
        );
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move { thread.confirm_unsubscribe(true).await })
            .expect("the answer");
        assert_eq!(
            said,
            mailrs_ffi::UnsubscribeStep::Said {
                line: "Unsubscribed from Cedar Kitchen".into()
            },
            "{mode:?}"
        );
        open.until(&mut running, "the band to go", |o| band(o) == Some(false));
        // The list is kept as left: the thread offers nothing on its next opening.
        open.thread.show(list.key.clone());
        open.settle(&mut running, 2);
        assert_eq!(band(&open), Some(false), "{mode:?}: the band came back");
    }
}

#[test]
fn a_list_with_only_a_page_goes_to_the_browser() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        let asked = running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the question");
        let mailrs_ffi::UnsubscribeStep::Confirm { lines, .. } = asked else {
            panic!("{mode:?}: {asked:?}");
        };
        assert_eq!(lines[0].text, "open the page in the browser", "{mode:?}");
        let thread = Arc::clone(&open.thread);
        let step = running
            .wait(30, async move { thread.confirm_unsubscribe(true).await })
            .expect("the answer");
        let mailrs_ffi::UnsubscribeStep::OpenPage { url } = step else {
            panic!("{mode:?}: {step:?}");
        };
        assert!(url.ends_with("/linden-books"), "{mode:?}: {url}");
        // The person finishes it themselves, so the list is not left yet.
        assert_eq!(band(&open), Some(true), "{mode:?}");
    }
}

/// A web view that is only a script: it loads a page of the demo's list,
/// finds one email field and a button, and says the list is left once the
/// button is pressed.
struct FakeHost {
    page: Mutex<Option<Arc<mailrs_ffi::UnsubscribePage>>>,
    at: Mutex<String>,
    pressed: Mutex<bool>,
    /// Whether the button was pressed at any time, a reset or not.
    ever_pressed: Mutex<bool>,
    loads: Mutex<Vec<String>>,
    /// What the view was asked, in order: "reset", "load", "run".
    calls: Mutex<Vec<&'static str>>,
    /// Whether the press worked: false leaves the page as it was.
    works: bool,
}

impl FakeHost {
    fn new(works: bool) -> Arc<FakeHost> {
        Arc::new(FakeHost {
            page: Mutex::new(None),
            at: Mutex::new(String::new()),
            pressed: Mutex::new(false),
            ever_pressed: Mutex::new(false),
            loads: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            works,
        })
    }

    fn page(&self) -> Arc<mailrs_ffi::UnsubscribePage> {
        self.page
            .lock()
            .unwrap()
            .clone()
            .expect("the page was given")
    }
}

impl mailrs_ffi::UnsubscribeHost for FakeHost {
    fn reset(&self) {
        self.calls.lock().unwrap().push("reset");
        *self.pressed.lock().unwrap() = false;
        *self.at.lock().unwrap() = String::new();
    }

    fn load(&self, url: String) {
        self.calls.lock().unwrap().push("load");
        self.loads.lock().unwrap().push(url.clone());
        *self.at.lock().unwrap() = url;
        let page = self.page();
        page.load_started();
        page.load_finished();
    }

    fn at(&self) -> String {
        self.at.lock().unwrap().clone()
    }

    fn run(&self, token: u64, script: String) {
        let page = self.page();
        if script.contains("innerText.length") {
            return page.script_answered(token, "100".into());
        }
        if script.starts_with('(') {
            if self.works {
                *self.pressed.lock().unwrap() = true;
                *self.ever_pressed.lock().unwrap() = true;
            }
            return page.script_answered(token, r#"{"missing":[]}"#.into());
        }
        let text = match *self.pressed.lock().unwrap() {
            true => "You have been unsubscribed.",
            false => "Leave the Linden Books list?",
        };
        let forms = match *self.pressed.lock().unwrap() {
            true => String::new(),
            false => r#"{"id":0,"fields":[{"id":0,"kind":"email","label":"Email","value":"","checked":false,"required":true}],"buttons":[{"id":0,"label":"Unsubscribe"}]}"#.to_string(),
        };
        let json = format!(
            r#"{{"url":"{}","title":"Unsubscribe","text":"{text}","forms":[{forms}]}}"#,
            self.at()
        );
        page.script_answered(token, json);
    }
}

fn give_the_host(running: &mut Running, host: &Arc<FakeHost>) {
    let mail = Arc::clone(&running.mail);
    let given: Arc<dyn mailrs_ffi::UnsubscribeHost> = host.clone();
    let page = running
        .wait(30, async move { mail.set_unsubscribe_host(given).await })
        .expect("the host is taken");
    *host.page.lock().unwrap() = Some(page);
}

#[test]
fn closing_the_conversation_throws_the_page_it_read_away() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the first question");
        let thread = Arc::clone(&open.thread);
        running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second question");
        assert!(!host.at.lock().unwrap().is_empty(), "{mode:?}: a page is loaded");
        drop(open);
        // The owner has heard the close once it answers something else.
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.accounts()).unwrap();
        assert_eq!(host.calls.lock().unwrap().last(), Some(&"reset"), "{mode:?}");
        assert!(host.at.lock().unwrap().is_empty(), "{mode:?}");
    }
}

#[test]
fn a_page_is_read_out_of_sight_and_its_button_pressed_after_two_yeses() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        let asked = running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the first question");
        let mailrs_ffi::UnsubscribeStep::LoadPage { heading, url, .. } = asked else {
            panic!("{mode:?}: {asked:?}");
        };
        assert_eq!(heading, "Load Unsubscribe Pages?", "{mode:?}");
        assert!(url.ends_with("/linden-books"), "{mode:?}: {url}");
        assert!(
            host.loads.lock().unwrap().is_empty(),
            "{mode:?}: nothing is contacted before the person agrees"
        );
        let thread = Arc::clone(&open.thread);
        let read = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second question");
        let mailrs_ffi::UnsubscribeStep::Confirm { lines, verb, .. } = read else {
            panic!("{mode:?}: {read:?}");
        };
        assert_eq!(verb, "Unsubscribe", "{mode:?}");
        assert!(
            lines[0].text.starts_with("press “Unsubscribe” on"),
            "{mode:?}: {}",
            lines[0].text
        );
        assert_eq!(host.loads.lock().unwrap().len(), 1, "{mode:?}");
        assert!(
            !*host.pressed.lock().unwrap(),
            "{mode:?}: nothing pressed yet"
        );
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the answer");
        assert_eq!(
            said,
            mailrs_ffi::UnsubscribeStep::Said {
                line: "Unsubscribed from Linden Books".into()
            },
            "{mode:?}"
        );
        assert!(*host.ever_pressed.lock().unwrap(), "{mode:?}");
        open.until(&mut running, "the band to go", |o| band(o) == Some(false));
        // A view that kept nothing of the last run reads this one, and what
        // this one set goes with it.
        let calls = host.calls.lock().unwrap().clone();
        assert_eq!(calls.first(), Some(&"reset"), "{mode:?}: {calls:?}");
        assert_eq!(
            calls.iter().position(|c| *c == "reset"),
            Some(0),
            "{mode:?}: the first reset comes before the first load: {calls:?}"
        );
        assert!(
            calls.iter().position(|c| *c == "load").unwrap() > 0,
            "{mode:?}: {calls:?}"
        );
        assert_eq!(
            calls.last(),
            Some(&"reset"),
            "{mode:?}: reset after the press: {calls:?}"
        );
    }
}

#[test]
fn a_page_read_and_declined_is_thrown_away() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the first question");
        let thread = Arc::clone(&open.thread);
        running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second question");
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.confirm_unsubscribe(false).await })
            .expect("the no");
        let calls = host.calls.lock().unwrap().clone();
        assert_eq!(calls.last(), Some(&"reset"), "{mode:?}: {calls:?}");
        assert!(!*host.pressed.lock().unwrap(), "{mode:?}");
    }
}

#[test]
fn saying_no_to_loading_the_page_contacts_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the question");
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move { thread.confirm_unsubscribe(false).await })
            .expect("the answer");
        assert_eq!(
            said,
            mailrs_ffi::UnsubscribeStep::Said {
                line: String::new()
            },
            "{mode:?}"
        );
        assert!(host.loads.lock().unwrap().is_empty(), "{mode:?}");
        assert_eq!(band(&open), Some(true), "{mode:?}");
    }
}

#[test]
fn a_press_the_page_ignores_leaves_the_list_and_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(false);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the first question");
        let thread = Arc::clone(&open.thread);
        running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second question");
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the answer");
        // The page said nothing either way, so the line offers the page the
        // press left, as GTK's toast does.
        let mailrs_ffi::UnsubscribeStep::SaidOpening { line, url } = said else {
            panic!("{mode:?}: {said:?}");
        };
        assert!(!line.is_empty(), "{mode:?}");
        assert!(!line.starts_with("Unsubscribed from"), "{mode:?}: {line}");
        assert!(url.starts_with("http"), "{mode:?}: {url}");
        assert_eq!(band(&open), Some(true), "{mode:?}: the list is not left");
    }
}

#[test]
fn blocking_a_sender_trashes_their_mail() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let sale = demo_thread(&mut running, SALE);
        let mut open = Shown::open(&running);
        open.thread.show(sale.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        let asked = running
            .wait(30, async move { thread.block_question().await })
            .expect("the question")
            .expect("someone to block");
        assert_eq!(asked.heading, "Block Linden Books?", "{mode:?}");
        assert!(
            asked.body.contains("offers@lindenbooks.example"),
            "{mode:?}"
        );
        assert_eq!(asked.verb, "Block", "{mode:?}");
        let thread = Arc::clone(&open.thread);
        let inbox = mailrs_ffi::MailboxKey::Unified {
            standard: mailrs_ffi::StandardBox::Inbox,
        };
        let blocked = running
            .wait(30, async move { thread.block_sender(inbox).await })
            .expect("the answer");
        assert!(blocked.permission.is_none(), "{mode:?}");
        let act = blocked.act.expect("the thread goes to the Trash");
        assert_eq!(
            act.toast.as_deref(),
            Some("Blocked offers@lindenbooks.example"),
            "{mode:?}"
        );
        assert!(act.undo.is_some(), "{mode:?}: no Undo");
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
    }
}

#[test]
fn hiding_the_list_band_keeps_it_hidden_for_that_sender() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let list = demo_thread(&mut running, NEWSLETTER);
        let mut open = Shown::open(&running);
        open.thread.show(list.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.hide_list_notice().await })
            .expect("hidden");
        open.until(&mut running, "the band to go", |o| band(o) == Some(false));
        open.thread.show(list.key.clone());
        open.settle(&mut running, 2);
        assert_eq!(band(&open), Some(false), "{mode:?}: the band came back");
    }
}

#[test]
fn closing_the_conversation_drops_the_unsubscribe_words_and_keeps_the_act() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let list = demo_thread(&mut running, NEWSLETTER);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "unsubscribe",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(list.key.clone());
        open.until(&mut running, "the list band", |o| band(o) == Some(true));
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.unsubscribe().await })
            .expect("the question");
        let thread = Arc::clone(&open.thread);
        let answered = running.call(async move { thread.confirm_unsubscribe(true).await });
        // The list let go and waits to be told to the window.
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        let said = running
            .wait(30, answered.recv())
            .unwrap()
            .expect("the answer still goes");
        assert_eq!(
            said,
            mailrs_ffi::UnsubscribeStep::Said {
                line: String::new()
            },
            "{mode:?}: words for a conversation that left"
        );
        // The act stood: the next time the thread opens, it offers nothing.
        open.thread.show(list.key.clone());
        open.settle(&mut running, 2);
        assert_ne!(
            band(&open),
            Some(true),
            "{mode:?}: the list was not kept as left"
        );
    }
}

/// The id of the booking the page's card for `verb` names.
fn card_link(open: &Shown, verb: &str) -> Option<String> {
    let needle = format!("mailrs:card/{verb}/");
    let page = open.log.iter().rev().find_map(|seen| match seen {
        Seen::Whole { html, .. } if html.contains(&needle) => Some(html.clone()),
        Seen::Patch(articles) => articles
            .iter()
            .find(|a| a.html.contains(&needle))
            .map(|a| a.html.clone()),
        _ => None,
    })?;
    let at = page.find(&needle)?;
    let id: String = page[at + needle.len()..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some(format!("{needle}{id}"))
}

const STAY: &str = "Your booking is confirmed";

#[test]
fn a_demo_booking_adds_to_the_demo_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        open.until(&mut running, "the booking card", |o| {
            card_link(o, "calendar").is_some()
        });
        let link = card_link(&open, "calendar").unwrap();
        let thread = Arc::clone(&open.thread);
        let mut answer = running
            .wait(30, async move { thread.card(link).await })
            .expect("the card answers");
        if let mailrs_ffi::CardAnswer::ChooseCalendar { booking, targets } = &answer {
            let first = targets.first().expect("a calendar").clone();
            let (thread, booking) = (Arc::clone(&open.thread), *booking);
            answer = running
                .wait(30, async move {
                    thread
                        .add_booking(booking, first.account, first.calendar)
                        .await
                })
                .expect("the booking goes on the calendar");
        }
        match answer {
            mailrs_ffi::CardAnswer::Said { line, .. } => {
                assert!(line.starts_with("Added"), "{mode:?}: {line}")
            }
            other => panic!("{mode:?}: {other:?}"),
        }
        // The card offers Show in Calendar now.
        open.until(&mut running, "the card to show the filed events", |o| {
            card_link(o, "show").is_some()
        });
    }
}

/// Whether the latest drawing of the thread has `needle`: None before any.
fn page_has(open: &Shown, needle: &str) -> Option<bool> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Whole { html, .. } => Some(html.contains(needle)),
        Seen::Patch(articles) => articles
            .iter()
            .any(|a| a.html.contains("mailrs:card/") || a.html.contains("Casa do Miradouro"))
            .then(|| articles.iter().any(|a| a.html.contains(needle))),
        _ => None,
    })
}

#[test]
fn reporting_a_card_hides_it_and_undo_restores_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        open.until(&mut running, "the booking card", |o| {
            card_link(o, "calendar").is_some()
        });
        // A card read from markup offers no Report button, but the link
        // works for the booking all the same.
        let link = card_link(&open, "calendar")
            .unwrap()
            .replace("card/calendar/", "card/report/");
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move { thread.card(link).await })
            .expect("the report goes");
        let mailrs_ffi::CardAnswer::Said {
            line,
            undo: Some(token),
        } = said
        else {
            panic!("{mode:?}: {said:?}");
        };
        assert_eq!(line, "Card reported", "{mode:?}");
        open.until(&mut running, "the card to go", |o| {
            page_has(o, "mailrs:card/calendar/") == Some(false)
        });
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move { thread.undo_card(token).await })
            .expect("the undo goes");
        open.until(&mut running, "the card back", |o| {
            page_has(o, "mailrs:card/calendar/") == Some(true)
        });
    }
}

#[test]
fn closing_the_conversation_drops_a_card_answer_and_keeps_the_act() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "card",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(stay.key.clone());
        open.until(&mut running, "the booking card", |o| {
            card_link(o, "calendar").is_some()
        });
        // A card read from markup offers no Report button, but the link
        // works for the booking all the same.
        let link = card_link(&open, "calendar")
            .unwrap()
            .replace("card/calendar/", "card/report/");
        let thread = Arc::clone(&open.thread);
        let answered = running.call(async move { thread.card(link).await });
        // The report is made and waits to be told.
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        let said = running
            .wait(30, answered.recv())
            .unwrap()
            .expect("the card answers");
        assert_eq!(said, mailrs_ffi::CardAnswer::Nothing, "{mode:?}");
        // The report was made all the same: the mail no longer carries it.
        let (account, message) = (stay.key.account, stay.messages[0].clone());
        let mail = Arc::clone(&running.mail);
        let left = running
            .wait(
                30,
                mail.on_owner(move |core| -> LocalBoxFuture<'static, i64> {
                    Box::pin(async move {
                        core.read(move |c| {
                            c.query_row(
                                "SELECT COUNT(*) FROM booking_messages WHERE account_id = ?1 AND message_id = ?2",
                                rusqlite::params![account, message],
                                |row| row.get(0),
                            )
                            .map_err(Into::into)
                        })
                        .await
                        .unwrap()
                    })
                }),
            )
            .unwrap();
        assert_eq!(left, 0, "{mode:?}: the report was kept");
    }
}

/// Whether the store holds the thread as unread.
fn unread(key: ThreadKey) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, bool> + Send {
    move |core| {
        Box::pin(async move {
            core.read(move |c| mailrs_store::threads::get_thread(c, key.account, &key.thread_id))
                .await
                .unwrap()
                .expect("the thread")
                .unread
        })
    }
}

/// The subject as the page writes it.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const BANK: &str = "Your September statement is ready";

#[test]
fn opening_a_demo_thread_sends_one_whole_page_with_its_subject() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        // The rest of the opening, the whole thread from the server among
        // it, comes as patches at most.
        open.settle(&mut running, 2);
        let wholes = open.wholes();
        assert_eq!(wholes.len(), 1, "{mode:?}: {:?}", open.log);
        assert!(wholes[0].contains(&escaped(BANK)), "{mode:?}");
        assert!(
            wholes[0].contains(&format!("id=\"m-{}\"", bank.messages[0])),
            "{mode:?}: the message's article"
        );
        let Some(Seen::Whole { base_url, .. }) =
            open.log.iter().find(|s| matches!(s, Seen::Whole { .. }))
        else {
            unreachable!()
        };
        assert_eq!(base_url, "about:blank", "{mode:?}: no local files");
    }
}

/// Holds back the bodies of one message until the test lets them go, and
/// says when it holds them.
struct HoldBodies {
    message: String,
    held: async_channel::Sender<()>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl ThreadHold for HoldBodies {
    fn bodies(&self, message_ids: Vec<String>) -> Option<BoxFuture<'static, ()>> {
        if !message_ids.contains(&self.message) {
            return None;
        }
        let release = self.release.lock().unwrap().take()?;
        let _ = self.held.try_send(());
        Some(Box::pin(async move {
            let _ = release.await;
        }))
    }

    fn sleep(&self, _seconds: u32) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn acted(&self, _call: &str) -> Option<BoxFuture<'static, ()>> {
        None
    }
}

#[test]
fn a_late_body_for_a_thread_left_behind_never_reaches_the_sink() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // The IMAP account's thread, whose body the store does not hold,
        // so opening it fetches the body.
        let seeds = demo_thread(&mut running, "Seed order");
        let bank = demo_thread(&mut running, BANK);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldBodies {
            message: seeds.messages[0].clone(),
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(seeds.key.clone());
        // The body is asked for, and its answer waits to be handed over.
        running.wait(30, holding.recv()).unwrap();
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the bank's page", |o| {
            o.wholes().iter().any(|html| html.contains(&escaped(BANK)))
        });
        let since = open.log.len() - 1;
        // Now the first thread's body arrives, late.
        release.send(()).unwrap();
        open.settle(&mut running, 2);
        for seen in &open.log[since..] {
            match seen {
                Seen::Whole { html, .. } => {
                    assert!(html.contains(&escaped(BANK)), "{mode:?}");
                    for id in &seeds.messages {
                        assert!(
                            !html.contains(&format!("m-{id}")),
                            "{mode:?}: {id} on the page"
                        );
                    }
                }
                Seen::Patch(articles) => {
                    for article in articles {
                        assert!(
                            bank.messages.contains(&article.message_id),
                            "{mode:?}: {article:?}"
                        );
                    }
                }
                Seen::Cleared => panic!("{mode:?}: the bank's page went"),
                _ => {}
            }
        }
    }
}

/// Whether `html`'s policy lets remote pictures load.
fn loads_remote(html: &str) -> bool {
    html.contains("img-src data: mailrs-cid: https: http:")
}

#[test]
fn remote_images_stay_blocked_until_asked() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer to load pictures", |o| {
            o.offer().is_some()
        });
        open.settle(&mut running, 1);
        let offer = open.offer().expect("the offer");
        assert_eq!(offer.thread, bank.key, "{mode:?}");
        assert_eq!(offer.senders, ["statements@juniper.example"], "{mode:?}");
        assert_eq!(offer.messages, bank.messages, "{mode:?}");
        assert!(!open.wholes().is_empty(), "{mode:?}");
        assert!(
            open.wholes().iter().all(|html| !loads_remote(html)),
            "{mode:?}: blocked before anyone asked"
        );
        assert!(
            open.log.iter().all(|s| !matches!(
                s,
                Seen::Whole {
                    images_allowed: true,
                    ..
                }
            )),
            "{mode:?}: the page says pictures are blocked"
        );
        // Folding the message takes the offer down, and opening it again
        // brings it back.
        let message = bank.messages.last().unwrap().clone();
        open.thread.toggle(message.clone());
        open.until(&mut running, "no offer for a folded message", |o| {
            o.offer().is_none()
        });
        open.thread.toggle(message);
        open.until(&mut running, "the offer again", |o| o.offer().is_some());
        let before = open.log.len();
        open.thread.load_images(offer);
        open.until(&mut running, "the page with pictures", |o| {
            o.log[before..].iter().any(|s| {
                matches!(s, Seen::Whole { html, images_allowed: true, .. } if loads_remote(html))
            })
        });
        open.until(&mut running, "the offer to go", |o| {
            o.log[before..]
                .iter()
                .any(|s| matches!(s, Seen::OfferImages(None)))
        });

        // Someone who always loads them is never asked.
        crate::common::change_settings(&mut running, |s| s.remote_images = RemoteImages::Always);
        running.mail.accounts_changed();
        let mut again = Shown::open(&running);
        again.thread.show(bank.key.clone());
        again.until(&mut running, "the page", |o| !o.wholes().is_empty());
        assert!(
            loads_remote(again.wholes()[0]),
            "{mode:?}: the setting says always"
        );
        assert!(
            again.log.iter().any(|s| matches!(
                s,
                Seen::Whole {
                    images_allowed: true,
                    ..
                }
            )),
            "{mode:?}: and tells the web view so"
        );
        assert!(
            !again
                .log
                .iter()
                .any(|s| matches!(s, Seen::OfferImages(Some(_)))),
            "{mode:?}"
        );
    }
}

/// Stands in for the wait before marking read: says how long was asked
/// and lets it end when the test says.
struct HoldDelay {
    asked: async_channel::Sender<u32>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl ThreadHold for HoldDelay {
    fn bodies(&self, _message_ids: Vec<String>) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn sleep(&self, seconds: u32) -> Option<BoxFuture<'static, ()>> {
        let _ = self.asked.try_send(seconds);
        let release = self.release.lock().unwrap().take();
        Some(Box::pin(async move {
            if let Some(release) = release {
                let _ = release.await;
            }
        }))
    }

    fn acted(&self, _call: &str) -> Option<BoxFuture<'static, ()>> {
        None
    }
}

#[test]
fn the_thread_is_marked_read_after_the_settings_delay() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| s.mark_read = MarkRead::AfterDelay);
        running.mail.accounts_changed();
        let thesis = demo_thread(&mut running, "Thesis chapter 3 feedback");
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, mail.on_owner(unread(thesis.key.clone())))
                .unwrap()
        );
        let (asked, asking) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldDelay {
            asked,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &mail,
            Arc::new(Recorder(sink)),
            ThemeKind::Dark,
            hold,
        );
        thread.set_viewed(true);
        let open = Shown::new(thread, seen);
        open.thread.show(thesis.key.clone());
        let seconds = running.wait(30, asking.recv()).unwrap();
        assert_eq!(seconds, 2, "{mode:?}: the delay the settings ask for");
        assert!(
            running
                .wait(30, mail.on_owner(unread(thesis.key.clone())))
                .unwrap(),
            "{mode:?}: still unread while the delay runs"
        );
        release.send(()).unwrap();
        let mut read = false;
        for _ in 0..100 {
            if !running
                .wait(30, mail.on_owner(unread(thesis.key.clone())))
                .unwrap()
            {
                read = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            // The hosted owner's loop runs only while the test waits.
            running.wait(30, async {});
        }
        assert!(read, "{mode:?}: marked read once the delay passed");
    }
}

#[test]
fn an_attachment_is_saved_where_swift_chose() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let mut open = Shown::open(&running);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the files", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
        });
        let Some(Seen::Attachments(items)) = open
            .log
            .iter()
            .rfind(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
            .cloned()
        else {
            unreachable!()
        };
        let names: Vec<&str> = items.iter().map(|i| i.filename.as_str()).collect();
        assert_eq!(names, ["dock-sunrise.jpg", "ridge.jpg"], "{mode:?}");
        assert_eq!(items[0].id, format!("{}/0", lake.messages[0]), "{mode:?}");
        let to = std::env::temp_dir().join(format!(
            "penguin-mail-ffi-{}-{mode:?}-dock.jpg",
            std::process::id()
        ));
        let thread = Arc::clone(&open.thread);
        let (id, path) = (items[0].id.clone(), to.to_string_lossy().into_owned());
        running
            .wait(30, async move { thread.save_attachment(id, path).await })
            .expect("saved");
        let written = std::fs::read(&to).expect("the file");
        let _ = std::fs::remove_file(&to);
        assert!(!written.is_empty(), "{mode:?}");
        let saved = format!("Saved {}", to.file_name().unwrap().to_string_lossy());
        open.until(&mut running, "the toast", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Toast(text) if *text == saved))
        });
        let thread = Arc::clone(&open.thread);
        let missing = running.wait(30, async move {
            thread
                .save_attachment("nothing/9".into(), "/nowhere".into())
                .await
        });
        assert!(missing.is_err(), "{mode:?}");
    }
}

/// The unread messages of the thread, as the store holds them.
fn unread_messages(
    key: ThreadKey,
) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, Vec<String>> + Send {
    move |core| {
        Box::pin(async move {
            core.read(move |c| {
                mailrs_store::messages::thread_messages(c, key.account, &key.thread_id)
            })
            .await
            .unwrap()
            .into_iter()
            .filter(|m| m.is_unread())
            .map(|m| m.id)
            .collect()
        })
    }
}

/// Marks one message of `key`'s thread unread, as its own menu would.
fn mark_unread(
    key: ThreadKey,
    message: &str,
) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, ()> + Send {
    let message = message.to_string();
    move |core| {
        Box::pin(async move {
            let target = mailrs_domain::Target {
                account_id: key.account,
                thread_id: key.thread_id,
                message_id: Some(message),
            };
            let outcome = core
                .act(
                    vec![target],
                    mailrs_sync::MailAction::Triage(mailrs_sync::TriageAction::MarkUnread),
                    mailrs_sync::History::Skip,
                    mailrs_sync::MovedFrom::nowhere(),
                )
                .await;
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        })
    }
}

#[test]
fn a_row_for_one_message_opens_and_marks_read_that_message_alone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let hike = demo_thread(&mut running, "Saturday hike?");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.on_owner(mark_unread(hike.key.clone(), "hike-1")))
            .unwrap();
        let unread = running
            .wait(30, mail.on_owner(unread_messages(hike.key.clone())))
            .unwrap();
        assert_eq!(unread, ["hike-1", "hike-3"], "{mode:?}");
        let mut open = Shown::open(&running);
        // A list that does not group conversations names the message.
        let row = ThreadKey {
            message_id: Some("hike-3".into()),
            ..hike.key.clone()
        };
        open.thread.show(row);
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let page = open.wholes()[0].to_string();
        assert!(page.contains("id=\"m-hike-3\""), "{mode:?}");
        assert!(
            !page.contains("id=\"m-hike-1\""),
            "{mode:?}: only the one message"
        );
        let mut left = Vec::new();
        for _ in 0..100 {
            left = running
                .wait(30, mail.on_owner(unread_messages(hike.key.clone())))
                .unwrap();
            if !left.contains(&"hike-3".to_string()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(left, ["hike-1"], "{mode:?}: the other message stays unread");
    }
}

#[test]
fn loading_pictures_for_a_thread_left_behind_loads_nothing_on_the_next() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let thesis = demo_thread(&mut running, "Thesis chapter 3 feedback");
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer", |o| o.offer().is_some());
        let offer = open.offer().unwrap();
        // Another thread goes on screen, and the person presses Load on
        // the bank's offer before Swift has drawn it.
        open.thread.show(thesis.key.clone());
        open.until(&mut running, "the thesis", |o| {
            o.wholes()
                .iter()
                .any(|html| html.contains("Thesis chapter 3 feedback"))
        });
        open.thread.load_images(offer);
        open.settle(&mut running, 2);
        let at = open
            .log
            .iter()
            .position(|s| matches!(s, Seen::Whole { html, .. } if html.contains("Thesis chapter 3 feedback")))
            .unwrap();
        for seen in &open.log[at..] {
            if let Seen::Whole { html, .. } = seen {
                assert!(!loads_remote(html), "{mode:?}: the thesis loads nothing");
            }
        }
    }
}

/// Makes the lake photo's first picture one its body names by `cid:`,
/// as a newsletter's logo is, in the stored copy.
fn name_the_photo_inline(
    key: ThreadKey,
) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, ()> + Send {
    move |core| {
        Box::pin(async move {
            core.write(move |c| {
                let mut body = mailrs_store::bodies::peek_body(c, key.account, "lake-1")?
                    .expect("the stored body");
                body.html = Some("<p>The dock</p><img src=\"cid:dock\">".into());
                body.attachments[0].content_id = Some("dock".into());
                mailrs_store::bodies::put_body(c, key.account, "lake-1", &body, 0)
            })
            .await
            .unwrap();
        })
    }
}

#[test]
fn a_picture_the_body_names_is_served_only_while_its_thread_is_shown() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let bank = demo_thread(&mut running, BANK);
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.on_owner(name_the_photo_inline(lake.key.clone())))
            .unwrap();
        let mut open = Shown::open(&running);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let address = format!("mailrs-cid:{}/lake-1/0/dock", lake.key.account);
        assert!(
            open.wholes()[0].contains(&address),
            "{mode:?}: {}",
            open.wholes()[0]
        );
        let thread = Arc::clone(&open.thread);
        let asked = address.clone();
        let picture = running
            .wait(30, async move { thread.inline_picture(asked).await })
            .expect("the picture");
        assert_eq!(picture.mime, "image/jpeg", "{mode:?}");
        assert!(!picture.bytes.is_empty(), "{mode:?}");
        // Another account's address, or one once the thread left, reaches
        // nothing.
        let thread = Arc::clone(&open.thread);
        let elsewhere = format!("mailrs-cid:{}/lake-1/0/dock", lake.key.account + 1);
        assert!(
            running
                .wait(30, async move { thread.inline_picture(elsewhere).await })
                .is_err()
        );
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the bank", |o| {
            o.wholes().iter().any(|html| html.contains(&escaped(BANK)))
        });
        let thread = Arc::clone(&open.thread);
        assert!(
            running
                .wait(30, async move { thread.inline_picture(address).await })
                .is_err(),
            "{mode:?}: the lake has left"
        );
    }
}

/// Whether the latest article the sink was handed for `id` is open: the
/// whole page's, or a patch's after it.
fn article_open(open: &Shown, id: &str) -> Option<bool> {
    let mark = format!("id=\"m-{id}\"");
    let class_of = |html: &str| {
        let at = html.find(&mark)?;
        let start = html[..at].rfind("class=\"")?;
        let class = &html[start..at];
        Some(
            class
                .split_whitespace()
                .any(|c| c.trim_matches('"') == "expanded"),
        )
    };
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Whole { html, .. } => class_of(html),
        Seen::Patch(articles) => articles
            .iter()
            .find(|a| a.message_id == id)
            .and_then(|a| class_of(&a.html)),
        _ => None,
    })
}

#[test]
fn toggling_a_message_opens_or_closes_it_with_a_patch() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let roadmap = demo_thread(&mut running, "Q4 roadmap review");
        let mut open = Shown::open(&running);
        open.thread.show(roadmap.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        open.settle(&mut running, 2);
        let first = roadmap.messages[0].clone();
        let was = article_open(&open, &first).expect("the first message is on the page");
        let before = open.log.len();
        open.thread.toggle(first.clone());
        open.until(&mut running, "the toggled article", |o| {
            o.log[before..]
                .iter()
                .any(|s| matches!(s, Seen::Patch(a) if a.iter().any(|a| a.message_id == first)))
        });
        assert_eq!(
            article_open(&open, &first),
            Some(!was),
            "{mode:?}: the message flipped"
        );
        let before = open.log.len();
        open.thread.toggle(first.clone());
        open.until(&mut running, "the article again", |o| {
            o.log[before..]
                .iter()
                .any(|s| matches!(s, Seen::Patch(a) if a.iter().any(|a| a.message_id == first)))
        });
        assert_eq!(article_open(&open, &first), Some(was), "{mode:?}: and back");
    }
}

/// A message window holds a conversation of its own beside the main
/// window's: two handles, two threads, and each page reaches only its own
/// sink, whichever is shown first or left first.
#[test]
fn two_conversations_open_at_once_each_draw_their_own() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let roadmap = demo_thread(&mut running, "Q4 roadmap review");
        let mut main = Shown::open(&running);
        let mut window = Shown::open(&running);
        main.thread.show(bank.key.clone());
        window.thread.show(roadmap.key.clone());
        main.until(&mut running, "the main page", |o| !o.wholes().is_empty());
        window.until(&mut running, "the window's page", |o| {
            !o.wholes().is_empty()
        });
        assert!(main.wholes()[0].contains(&escaped(BANK)), "{mode:?}");
        assert!(
            window.wholes()[0].contains(&escaped("Q4 roadmap review")),
            "{mode:?}"
        );
        // Leaving the main window's thread leaves the window's alone.
        main.thread.clear();
        main.until(&mut running, "the main pane cleared", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        let first = roadmap.messages[0].clone();
        let before = window.log.len();
        window.thread.toggle(first.clone());
        window.until(&mut running, "the window's patch", |o| {
            o.log[before..]
                .iter()
                .any(|s| matches!(s, Seen::Patch(a) if a.iter().any(|a| a.message_id == first)))
        });
        main.settle(&mut running, 1);
        // Only the window's own message counts: the conversation the main
        // pane opened is marked read, and that patch is its own.
        assert!(
            !main
                .log
                .iter()
                .any(|s| matches!(s, Seen::Patch(a) if a.iter().any(|a| a.message_id == first))),
            "{mode:?}: the window's patch reached the main pane: {:?}",
            main.log
        );
        // Dropping the window's handle closes its conversation and no
        // other.
        drop(window);
        main.thread.show(roadmap.key.clone());
        main.until(&mut running, "the main page again", |o| {
            o.wholes().len() > 1
        });
        // The same conversation in two handles at once, as the reading
        // pane and a message window of it: each gets its own page, and a
        // message opened in one stays as it was in the other.
        let mut twin = Shown::open(&running);
        twin.thread.show(roadmap.key.clone());
        twin.until(&mut running, "the twin's page", |o| !o.wholes().is_empty());
        assert!(
            twin.wholes()[0].contains(&escaped("Q4 roadmap review")),
            "{mode:?}"
        );
        main.settle(&mut running, 1);
        twin.settle(&mut running, 1);
        let was = article_open(&main, &first).expect("the message is on the main page");
        let (main_before, twin_before) = (main.log.len(), twin.log.len());
        twin.thread.toggle(first.clone());
        twin.until(&mut running, "the twin's patch", |o| {
            o.log[twin_before..]
                .iter()
                .any(|s| matches!(s, Seen::Patch(a) if a.iter().any(|a| a.message_id == first)))
        });
        assert_eq!(
            article_open(&twin, &first),
            Some(!was),
            "{mode:?}: the twin flipped"
        );
        main.settle(&mut running, 1);
        // The main pane's own conversation is marked read once it is open,
        // and that patch is its own: only the twin's toggle of `first` must
        // stay out.
        assert!(
            !main.log[main_before..].iter().any(|s| match s {
                Seen::Patch(a) => a.iter().any(|a| a.message_id == first),
                Seen::Whole { .. } => true,
                _ => false,
            }),
            "{mode:?}: the twin's toggle reached the main pane: {:?}",
            &main.log[main_before..]
        );
        assert_eq!(
            article_open(&main, &first),
            Some(was),
            "{mode:?}: the main page kept it"
        );
    }
}

#[test]
fn categorizing_a_sender_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        // Nothing on screen: nobody to categorize.
        let thread = Arc::clone(&open.thread);
        let nobody = running
            .wait(30, async move {
                thread
                    .categorize_sender(mailrs_ffi::CategoryKind::Promotions)
                    .await
            })
            .unwrap();
        assert!(
            matches!(nobody, mailrs_ffi::CategorizeAnswer::Failed { .. }),
            "{mode:?}: {nobody:?}"
        );
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let thread = Arc::clone(&open.thread);
        let choices = running
            .wait(30, async move { thread.categorize_choices().await })
            .unwrap();
        assert!(!choices.is_empty(), "{mode:?}: the account offers slices");
        let thread = Arc::clone(&open.thread);
        let answer = running
            .wait(30, async move {
                thread
                    .categorize_sender(mailrs_ffi::CategoryKind::Promotions)
                    .await
            })
            .unwrap();
        match answer {
            mailrs_ffi::CategorizeAnswer::Done { line }
            | mailrs_ffi::CategorizeAnswer::NeedsPermission { line, .. } => {
                assert!(line.contains("Promotions"), "{mode:?}: {line}");
            }
            other => panic!("{mode:?}: {other:?}"),
        }
    }
}

fn menu_of(
    running: &mut Running,
    open: &Shown,
    message: &str,
) -> Option<mailrs_ffi::MessageMenuData> {
    let thread = Arc::clone(&open.thread);
    let message = message.to_string();
    running
        .wait(30, async move {
            thread
                .message_menu(
                    message,
                    mailrs_ffi::MailboxKey::Unified {
                        standard: mailrs_ffi::StandardBox::Inbox,
                    },
                )
                .await
        })
        .unwrap()
}

#[test]
fn the_message_menu_of_a_demo_message_has_reply_and_flag_colors() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let menu = menu_of(&mut running, &open, &bank.messages[0]).expect("a menu");
        let kinds: Vec<mailrs_ffi::MessageItemKind> =
            menu.groups.iter().flatten().map(|i| i.kind).collect();
        assert!(
            kinds.contains(&mailrs_ffi::MessageItemKind::Reply),
            "{mode:?}: {kinds:?}"
        );
        assert!(
            kinds.contains(&mailrs_ffi::MessageItemKind::FlagColor),
            "{mode:?}"
        );
        assert!(
            kinds.contains(&mailrs_ffi::MessageItemKind::Archive),
            "{mode:?}"
        );
        assert!(
            menu.heading.starts_with("Message from"),
            "{mode:?}: {}",
            menu.heading
        );
        assert!(
            menu_of(&mut running, &open, "no-such-message").is_none(),
            "{mode:?}: a message the thread lacks has no menu"
        );
    }
}

#[test]
fn closing_the_conversation_drops_its_menu() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        assert!(
            menu_of(&mut running, &open, &bank.messages[0]).is_some(),
            "{mode:?}"
        );
        open.thread.clear();
        assert!(
            menu_of(&mut running, &open, &bank.messages[0]).is_none(),
            "{mode:?}: a conversation that left the screen has no menu"
        );
    }
}

#[test]
fn opening_a_tracked_link_strips_it_when_asked() {
    // The off half of the preference is the client test of the same name.
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let tracked = "https://example.com/read?id=1&utm_source=news";
        // Stripping is on until the person turns it off.
        let mail = Arc::clone(&running.mail);
        let clean = running
            .wait(30, async move { mail.open_link(tracked.into()).await })
            .unwrap();
        assert_eq!(clean, "https://example.com/read?id=1", "{mode:?}");
        let menu = running.mail.link_menu(tracked.into()).expect("a link menu");
        assert_eq!(
            menu.items.len(),
            2,
            "{mode:?}: copy and copy without trackers"
        );
        assert!(
            running
                .mail
                .link_menu("javascript:alert(1)".into())
                .is_none()
        );
        let warned = running
            .mail
            .link_preview(
                "https://evil.example/login".into(),
                "https://bank.example".into(),
            )
            .expect("a preview");
        assert!(!warned.reason.is_empty(), "{mode:?}");
    }
}

#[test]
fn the_page_scripts_and_requests_come_from_rust() {
    let _demo = demo_lock();
    let running = Running::open(crate::common::BOTH[0]);
    let scripts = running.mail.page_scripts();
    assert!(scripts.menu.contains("mailrs:menu/") && scripts.menu.contains("mailrs:link/"));
    assert!(scripts.link_preview.contains("mailrsLink"));
    assert_eq!(
        running.mail.page_request("mailrs:menu/m1/5/6/1".into()),
        Some(mailrs_ffi::PageRequestData::Menu {
            message_id: "m1".into(),
            x: 5.0,
            y: 6.0
        })
    );
    assert!(
        running
            .mail
            .page_request("mailrs:toggle/m1".into())
            .is_none()
    );
}

/// Opens the lake photos' thread and waits for its two attachment rows.
fn lake(running: &mut Running) -> (Shown, Demo, Vec<AttachmentRow>) {
    let lake = demo_thread(running, "Photos from the lake");
    let mut open = Shown::open(running);
    open.thread.show(lake.key.clone());
    open.until(running, "the files", |o| {
        o.log
            .iter()
            .any(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
    });
    let Some(Seen::Attachments(items)) = open
        .log
        .iter()
        .rfind(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
        .cloned()
    else {
        unreachable!()
    };
    (open, lake, items)
}

#[test]
fn previewing_a_demo_attachment_writes_a_scratch_file() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (open, _, items) = lake(&mut running);
        let thread = Arc::clone(&open.thread);
        let id = items[0].id.clone();
        let shown = running
            .wait(30, async move { thread.preview_attachment(id).await })
            .expect("previewed");
        let PreviewData::File { path } = shown else {
            panic!("{mode:?}: {shown:?}");
        };
        let path = std::path::PathBuf::from(path);
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            "dock-sunrise.jpg",
            "{mode:?}"
        );
        assert!(!std::fs::read(&path).unwrap().is_empty(), "{mode:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode_of =
                |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode_of(&path), 0o600, "{mode:?}: private to the person");
            assert_eq!(mode_of(path.parent().unwrap()), 0o700, "{mode:?}");
        }
        // Quick Look closing gives the copy back.
        open.thread
            .forget_preview(path.to_string_lossy().into_owned());
        running.wait(30, async {});
        for _ in 0..50 {
            if !path.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            running.wait(30, async {});
        }
        assert!(!path.exists(), "{mode:?}: the copy goes with its panel");
        let thread = Arc::clone(&open.thread);
        let nothing = running.wait(30, async move {
            thread.preview_attachment("nothing/9".into()).await
        });
        assert!(nothing.is_err(), "{mode:?}");
    }
}

#[test]
fn save_all_says_how_many() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (open, lake, items) = lake(&mut running);
        let folder = tempfile::tempdir().unwrap();
        let message = lake.messages[0].clone();
        assert_eq!(items[0].message_id, message, "{mode:?}");
        let name = folder
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let save = |running: &mut Running| {
            let (thread, message) = (Arc::clone(&open.thread), message.clone());
            let to = folder.path().to_string_lossy().into_owned();
            running.wait(30, async move { thread.save_all(message, to).await })
        };
        let first = save(&mut running).expect("saved");
        assert_eq!(
            first.line,
            format!("Saved 2 attachments to {name}"),
            "{mode:?}"
        );
        assert_eq!(first.paths.len(), 2, "{mode:?}");
        assert!(folder.path().join("dock-sunrise.jpg").exists(), "{mode:?}");
        assert!(folder.path().join("ridge.jpg").exists(), "{mode:?}");
        // A second Save All never writes over the first.
        let second = save(&mut running).expect("saved again");
        assert_eq!(second.paths.len(), 2, "{mode:?}");
        assert!(
            folder.path().join("dock-sunrise (2).jpg").exists(),
            "{mode:?}"
        );
        // Rust said "Saving 2 attachments…" while it worked.
        let mut open = open;
        open.until(&mut running, "the toast", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Toast(t) if t == "Saving 2 attachments…"))
        });
        let thread = Arc::clone(&open.thread);
        let none = running.wait(30, async move {
            thread.save_all("nothing".into(), "/nowhere".into()).await
        });
        assert!(none.is_err(), "{mode:?}");
    }
}

/// Holds the answer of one async call until the test lets it go.
struct HoldActed {
    call: &'static str,
    held: async_channel::Sender<()>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl ThreadHold for HoldActed {
    fn bodies(&self, _message_ids: Vec<String>) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn sleep(&self, _seconds: u32) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn acted(&self, call: &str) -> Option<BoxFuture<'static, ()>> {
        if call != self.call {
            return None;
        }
        let release = self.release.lock().unwrap().take()?;
        let _ = self.held.try_send(());
        Some(Box::pin(async move {
            let _ = release.await;
        }))
    }
}

#[test]
fn closing_the_conversation_drops_a_preview() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "preview",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the files", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
        });
        let thread = Arc::clone(&open.thread);
        let id = format!("{}/1", lake.messages[0]);
        let answer = running.call(async move { thread.preview_attachment(id).await });
        // The file is written and the answer waits.
        running.wait(30, holding.recv()).unwrap();
        // The person moves off the conversation.
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        let answered = running.wait(30, answer.recv()).unwrap();
        assert!(answered.is_err(), "{mode:?}: {answered:?}");
        // The owner still answers, and the copy went with the answer.
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.accounts()).unwrap().is_empty(),
            "{mode:?}"
        );
        let owner = Arc::clone(&running.mail);
        let folder = owner.on_owner(|core: Rc<Core>| -> LocalBoxFuture<'static, _> {
            Box::pin(async move { core.demo_folder().map(|p| p.to_path_buf()) })
        });
        let demo = running
            .wait(30, folder)
            .unwrap()
            .expect("the demo's folder");
        assert!(
            !demo.join("previews").join("ridge.jpg").exists(),
            "{mode:?}: a copy for a conversation that left stays"
        );
    }
}

/// Shrinks everything to the same three bytes and says what it was asked.
struct Shrinker(async_channel::Sender<u32>);

impl Scaler for Shrinker {
    fn shrink(&self, bytes: Vec<u8>, edge: u32) -> Option<Vec<u8>> {
        assert!(!bytes.is_empty());
        let _ = self.0.try_send(edge);
        Some(b"png".to_vec())
    }
}

#[test]
fn swifts_scaler_gives_the_attachment_rows_their_pictures() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (asked, edges) = async_channel::unbounded();
        running.mail.set_scaler(Arc::new(Shrinker(asked)));
        let lake = demo_thread(&mut running, "Photos from the lake");
        let mut open = Shown::open(&running);
        open.thread.show(lake.key.clone());
        // "png" as a data: URI, in the row of a picture the body does not
        // show.
        let drawn = |s: &Seen| match s {
            Seen::Whole { html, .. } => html.contains("data:image/png;base64,cG5n"),
            Seen::Patch(articles) => articles
                .iter()
                .any(|a| a.html.contains("data:image/png;base64,cG5n")),
            _ => false,
        };
        open.until(&mut running, "the pictures on the rows", |o| {
            o.log.iter().any(drawn)
        });
        assert_eq!(running.wait(30, edges.recv()).unwrap(), 64, "{mode:?}");
    }
}

#[test]
fn rows_keep_their_paperclips_until_swift_hands_over_a_scaler() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (open, _, _) = lake(&mut running);
        let mut open = open;
        open.settle(&mut running, 2);
        let drawn = |s: &Seen| match s {
            Seen::Whole { html, .. } => html.contains("data:image/png;base64,"),
            Seen::Patch(articles) => articles
                .iter()
                .any(|a| a.html.contains("data:image/png;base64,")),
            _ => false,
        };
        assert!(!open.log.iter().any(drawn), "{mode:?}");
    }
}

fn remembered(open: &Shown) -> Option<mailrs_ffi::RememberData> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Remember(offer) => Some(offer.clone()),
        _ => None,
    })?
}

#[test]
fn a_one_time_load_offers_to_remember_the_sender() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer to load pictures", |o| {
            o.offer().is_some()
        });
        open.thread.load_images(open.offer().unwrap());
        open.until(&mut running, "the offer to remember", |o| {
            remembered(o).is_some()
        });
        let offer = remembered(&open).unwrap();
        assert_eq!(offer.sender, "statements@juniper.example", "{mode:?}");
        assert_eq!(offer.domain.as_deref(), Some("juniper.example"), "{mode:?}");
        assert_eq!(
            offer.line, "Always load images from statements@juniper.example?",
            "{mode:?}"
        );
        assert_eq!(
            offer.from_domain.as_deref(),
            Some("From Anyone at juniper.example"),
            "{mode:?}"
        );
    }
}

#[test]
fn always_loading_images_from_a_demo_sender_is_kept() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer to load pictures", |o| {
            o.offer().is_some()
        });
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move {
                thread
                    .always_load_images("statements@juniper.example".into(), true)
                    .await
            })
            .expect("remembered");
        assert_eq!(
            said, "Images from anyone at juniper.example will load from now on",
            "{mode:?}"
        );
        open.until(&mut running, "the page to load its pictures", |o| {
            o.log.iter().any(|s| {
                matches!(
                    s,
                    Seen::Whole {
                        images_allowed: true,
                        ..
                    }
                )
            })
        });
        // The next opening, from a handle of its own, asks nothing.
        let mut again = Shown::open(&running);
        again.thread.show(bank.key.clone());
        again.until(&mut running, "the page", |o| !o.wholes().is_empty());
        again.settle(&mut running, 1);
        assert!(again.offer().is_none(), "{mode:?}: remembered");
        assert!(
            again.log.iter().any(|s| matches!(
                s,
                Seen::Whole {
                    images_allowed: true,
                    ..
                }
            )),
            "{mode:?}"
        );
    }
}

#[test]
fn view_source_shows_the_message_as_it_arrived() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (open, lake, _) = lake(&mut running);
        let thread = Arc::clone(&open.thread);
        let shown = running
            .wait(30, async move { thread.source(None).await })
            .expect("source");
        assert_eq!(shown.title, "Message Source", "{mode:?}");
        assert!(
            shown.text.contains("Subject: Photos from the lake"),
            "{mode:?}: {}",
            shown.text
        );
        assert!(!shown.text.contains('\r'), "{mode:?}");
        assert_eq!(shown.file_name, "Photos from the lake.eml", "{mode:?}");
        assert!(!shown.raw.is_empty(), "{mode:?}");
        let thread = Arc::clone(&open.thread);
        let first = lake.messages[0].clone();
        let named = running
            .wait(30, async move { thread.source(Some(first)).await })
            .expect("a named message");
        assert!(named.text.contains("Subject:"), "{mode:?}");
        let thread = Arc::clone(&open.thread);
        let gone = running.wait(
            30,
            async move { thread.source(Some("nothing".into())).await },
        );
        assert!(gone.is_err(), "{mode:?}");
    }
}

#[test]
fn closing_the_conversation_drops_the_source() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "source",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the files", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
        });
        let thread = Arc::clone(&open.thread);
        let answer = running.call(async move { thread.source(None).await });
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        let answered = running.wait(30, answer.recv()).unwrap();
        assert!(
            answered.is_err(),
            "{mode:?}: the text of a conversation that left came back"
        );
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.accounts()).unwrap().is_empty(),
            "{mode:?}"
        );
    }
}

#[test]
fn exporting_two_demo_threads_writes_an_mbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let thesis = demo_thread(&mut running, "Thesis chapter 3 feedback");
        let mail = Arc::clone(&running.mail);
        let keys = vec![lake.key.clone(), thesis.key.clone()];
        let name = running.wait(30, mail.export_name(keys.clone())).unwrap();
        assert!(name.starts_with("2 conversations "), "{mode:?}: {name}");
        assert!(name.ends_with(".mbox"), "{mode:?}: {name}");
        let one = running
            .wait(30, mail.export_name(vec![lake.key.clone()]))
            .unwrap();
        assert!(one.starts_with("Photos from the lake "), "{mode:?}: {one}");
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join(&name);
        let line = running
            .wait(30, mail.export(keys, to.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(line, format!("Saved {name}"), "{mode:?}");
        let written = std::fs::read_to_string(&to).unwrap();
        assert!(
            written.matches("\nFrom ").count() + usize::from(written.starts_with("From ")) >= 2,
            "{mode:?}"
        );
        assert!(
            written.contains("Subject: Photos from the lake"),
            "{mode:?}"
        );
        // One message of the conversation on screen, as an .eml.
        let mut open = Shown::open(&running);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let thread = Arc::clone(&open.thread);
        let eml = running
            .wait(30, async move { thread.export_message_name(None).await })
            .unwrap()
            .expect("a name");
        assert_eq!(eml.split(' ').next(), Some("Photos"), "{mode:?}: {eml}");
        assert!(eml.ends_with(".eml"), "{mode:?}");
        let to = dir.path().join(&eml);
        let (thread, path) = (Arc::clone(&open.thread), to.to_string_lossy().into_owned());
        let line = running
            .wait(30, async move { thread.export_message(None, path).await })
            .unwrap();
        assert_eq!(line, format!("Saved {eml}"), "{mode:?}");
        assert!(
            std::fs::read_to_string(&to).unwrap().contains("Subject:"),
            "{mode:?}"
        );
    }
}

#[test]
fn closing_the_conversation_still_hands_back_what_save_all_wrote() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "save_all",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the files", |o| {
            o.log
                .iter()
                .any(|s| matches!(s, Seen::Attachments(items) if !items.is_empty()))
        });
        let folder = tempfile::tempdir().unwrap();
        let (thread, message) = (Arc::clone(&open.thread), lake.messages[0].clone());
        let to = folder.path().to_string_lossy().into_owned();
        let answer = running.call(async move { thread.save_all(message, to).await });
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        // The files are on disk, so Swift is told where, to mark them; it
        // is not told anything to say.
        let saved = running.wait(30, answer.recv()).unwrap().expect("the paths");
        assert_eq!(saved.paths.len(), 2, "{mode:?}");
        assert!(saved.line.is_empty(), "{mode:?}: {}", saved.line);
        assert!(folder.path().join("ridge.jpg").exists(), "{mode:?}");
    }
}

#[test]
fn zooming_the_text_is_kept_in_the_settings() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(running.wait(30, mail.text_zoom()).unwrap(), 1.0, "{mode:?}");
        assert_eq!(
            running.wait(30, mail.step_text_size(1)).unwrap(),
            1.15,
            "{mode:?}"
        );
        assert_eq!(
            running.wait(30, mail.step_text_size(1)).unwrap(),
            1.3,
            "{mode:?}"
        );
        // The largest size is the end of the steps.
        assert_eq!(
            running.wait(30, mail.step_text_size(1)).unwrap(),
            1.3,
            "{mode:?}"
        );
        assert_eq!(running.wait(30, mail.text_zoom()).unwrap(), 1.3, "{mode:?}");
        assert_eq!(
            running.wait(30, mail.step_text_size(-3)).unwrap(),
            0.9,
            "{mode:?}"
        );
        assert_eq!(
            running.wait(30, mail.step_text_size(0)).unwrap(),
            1.0,
            "{mode:?}"
        );
    }
}

/// Reads the Privacy counts until they are `want`: nothing waits for the
/// writes behind them.
fn wait_counts(running: &mut Running, settings: &Arc<SettingsHandle>, want: [&str; 3]) {
    for _ in 0..100 {
        let s = Arc::clone(settings);
        let read = running.wait(30, async move { s.privacy_counts().await });
        if read.unwrap().rows.iter().map(|r| r.count.as_str()).eq(want) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the counts never read {want:?}");
}

const TRACKED_LINK: &str = "https://example.com/offer?utm_source=mail&id=7";

#[test]
fn opening_and_copying_a_tracked_link_each_count() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| s.remove_trackers = true);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let mail = Arc::clone(&running.mail);
        let opened = running
            .wait(30, async move { mail.open_link(TRACKED_LINK.into()).await })
            .unwrap();
        assert_eq!(opened, "https://example.com/offer?id=7", "{mode:?}");
        wait_counts(&mut running, &settings, ["0", "1", "0"]);
        running.mail.link_copied_without_trackers();
        wait_counts(&mut running, &settings, ["0", "2", "0"]);
        running.mail.close();
    }
}

#[test]
fn a_link_with_nothing_to_remove_counts_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| s.remove_trackers = true);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        for link in ["https://example.com/offer?id=7", TRACKED_LINK] {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, async move { mail.open_link(link.into()).await })
                .unwrap();
        }
        // The tracked one counts; a count for the other would make two.
        wait_counts(&mut running, &settings, ["0", "1", "0"]);
        std::thread::sleep(std::time::Duration::from_millis(500));
        wait_counts(&mut running, &settings, ["0", "1", "0"]);
        running.mail.close();
    }
}

#[test]
fn what_was_kept_from_a_sender_is_counted() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| {
            s.read_receipts = mailrs_client::settings::ReadReceipts::Ask;
        });
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer to load pictures", |o| {
            o.offer().is_some()
        });
        wait_counts(&mut running, &settings, ["1", "0", "0"]);
        let thread = Arc::clone(&open.thread);
        running
            .wait(30, async move {
                thread
                    .always_load_images("statements@juniper.example".into(), true)
                    .await
            })
            .expect("remembered");
        wait_counts(&mut running, &settings, ["0", "0", "0"]);

        let seeds = demo_thread(&mut running, "Seed order");
        open.thread.show(seeds.key.clone());
        open.until(&mut running, "the receipt card in the page", |o| {
            o.log.iter().any(|s| match s {
                Seen::Whole { html, .. } => html.contains("mailrs:receipt/send/"),
                Seen::Patch(articles) => articles
                    .iter()
                    .any(|a| a.html.contains("mailrs:receipt/send/")),
                _ => false,
            })
        });
        open.thread.answer_receipt(seeds.messages[0].clone(), false);
        wait_counts(&mut running, &settings, ["0", "0", "1"]);
        running.mail.close();
    }
}

#[test]
fn always_loading_images_keeps_the_sender_the_offer_named() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bank = demo_thread(&mut running, BANK);
        let mut open = Shown::open(&running);
        open.thread.show(bank.key.clone());
        open.until(&mut running, "the offer to load pictures", |o| {
            o.offer().is_some()
        });
        // Somebody else wrote since the offer was made: what is kept is
        // what the person saw, and the bank's pictures stay blocked.
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(30, async move {
                thread
                    .always_load_images("someone@elsewhere.example".into(), false)
                    .await
            })
            .expect("remembered");
        assert_eq!(
            said, "Images from someone@elsewhere.example will load from now on",
            "{mode:?}"
        );
        open.settle(&mut running, 1);
        assert!(
            open.log.iter().all(|s| !matches!(
                s,
                Seen::Whole {
                    images_allowed: true,
                    ..
                }
            )),
            "{mode:?}: the thread's own sender was not allowed"
        );
    }
}

fn last_card(open: &Shown) -> Option<mailrs_ffi::TranslationCardData> {
    open.log.iter().rev().find_map(|seen| match seen {
        Seen::Card(card) => Some(card.clone()),
        _ => None,
    })?
}

/// The person reads Portuguese, and translations go to a server nobody
/// listens on, so a press ends in an error and not in a translation.
fn reads_portuguese(running: &mut Running) {
    crate::common::change_settings(running, |s| {
        s.ai.language = "pt".into();
        s.ai.provider = mailrs_client::settings::AiProvider::Local;
        s.ai.base_url = "http://127.0.0.1:9/v1".into();
        s.ai.local_model = "demo".into();
    });
    running.mail.accounts_changed();
}

#[test]
fn a_message_in_another_language_offers_translation() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        reads_portuguese(&mut running);
        let (mut open, _, _) = lake(&mut running);
        open.until(&mut running, "the translation card", |o| {
            last_card(o).is_some()
        });
        let card = last_card(&open).unwrap();
        assert_eq!(card.title, "This message is in English", "{mode:?}");
        assert!(
            card.line.contains("127.0.0.1") || card.line.contains("this computer"),
            "{mode:?}: {}",
            card.line
        );
        assert_eq!(card.button, "Translate", "{mode:?}");
        assert!(card.enabled && !card.problem, "{mode:?}");
        let never = card.never.expect("Never Translate");
        assert_eq!(never.title, "Never Translate English", "{mode:?}");
        // Never Translate says so, and keeps English off the card.
        let thread = Arc::clone(&open.thread);
        let said = running
            .wait(
                30,
                async move { thread.never_translate(never.language).await },
            )
            .unwrap();
        assert_eq!(
            said.line, "Messages in English will no longer offer a translation",
            "{mode:?}"
        );
        let (thread, language) = (Arc::clone(&open.thread), said.language.clone());
        running
            .wait(
                30,
                async move { thread.undo_never_translate(language).await },
            )
            .unwrap();
        // A reader with no model is told why, on the card.
    }
}

#[test]
fn a_reader_with_no_model_is_told_so_on_the_card() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| s.ai.language = "pt".into());
        running.mail.accounts_changed();
        let (mut open, _, _) = lake(&mut running);
        open.until(&mut running, "the translation card", |o| {
            last_card(o).is_some()
        });
        let card = last_card(&open).unwrap();
        assert!(card.problem, "{mode:?}");
        assert!(card.line.contains("no model"), "{mode:?}: {}", card.line);
    }
}

#[test]
fn closing_the_conversation_drops_the_translation() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        reads_portuguese(&mut running);
        let lake = demo_thread(&mut running, "Photos from the lake");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "translate",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(lake.key.clone());
        open.until(&mut running, "the translation card", |o| {
            last_card(o).is_some()
        });
        open.thread.translate();
        // The model's answer is in and waits to be handed over.
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        let since = open.log.len();
        release.send(()).unwrap();
        open.settle(&mut running, 2);
        for seen in &open.log[since..] {
            assert!(
                !matches!(
                    seen,
                    Seen::Card(Some(_)) | Seen::Whole { .. } | Seen::Patch(_)
                ),
                "{mode:?}: {seen:?} for a conversation that left"
            );
        }
    }
}

#[test]
fn answering_a_receipt_sends_it_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        crate::common::change_settings(&mut running, |s| {
            s.read_receipts = mailrs_client::settings::ReadReceipts::Ask;
        });
        running.mail.accounts_changed();
        let seeds = demo_thread(&mut running, "Seed order");
        let mut open = Shown::open(&running);
        open.thread.show(seeds.key.clone());
        open.until(&mut running, "the receipt card in the page", |o| {
            o.log.iter().any(|s| match s {
                Seen::Whole { html, .. } => html.contains("mailrs:receipt/send/"),
                Seen::Patch(articles) => articles
                    .iter()
                    .any(|a| a.html.contains("mailrs:receipt/send/")),
                _ => false,
            })
        });
        let message = seeds.messages[0].clone();
        open.thread.answer_receipt(message.clone(), true);
        // The card goes, and a second press has nothing to answer.
        open.until(&mut running, "the card to go", |o| {
            let latest = o
                .log
                .iter()
                .rev()
                .find_map(|s| match s {
                    Seen::Whole { html, .. } => Some(html.clone()),
                    Seen::Patch(articles) => articles
                        .iter()
                        .find(|a| a.message_id == message)
                        .map(|a| a.html.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            !latest.contains("mailrs:receipt/send/")
        });
        open.thread.answer_receipt(message.clone(), true);
        open.settle(&mut running, 1);
        let (account, id) = (seeds.key.account, message.clone());
        let mail = Arc::clone(&running.mail);
        let kept = running
            .wait(
                30,
                mail.on_owner(move |core: Rc<Core>| -> LocalBoxFuture<'static, _> {
                    Box::pin(async move {
                        core.read(move |c| mailrs_store::receipts::answered(c, account, &id))
                            .await
                            .ok()
                    })
                }),
            )
            .unwrap();
        assert_eq!(
            format!("{kept:?}"),
            format!("{:?}", Some(Some(mailrs_store::receipts::Answered::Sent))),
            "{mode:?}: the receipt was sent and kept"
        );
    }
}

/// A notice for mail in the conversation on screen would only repeat what
/// the person is reading, so it is not posted; mail in another thread is.
#[test]
fn a_notice_for_the_thread_on_screen_is_not_posted() {
    let _demo = demo_lock();
    let mut running = Running::open(crate::common::Mode::Thread);
    // Opening reads the mail at once, and read mail gets no notice whoever
    // is looking.
    crate::common::change_settings(&mut running, |s| s.mark_read = MarkRead::Manually);
    running.mail.accounts_changed();
    let center = Arc::new(crate::notify::Center::default());
    let mail = Arc::clone(&running.mail);
    let notifier: Arc<dyn mailrs_ffi::Notifier> = Arc::clone(&center) as _;
    running
        .wait(30, async move { mail.set_notifier(notifier).await })
        .unwrap();
    let mut open = Shown::open(&running);
    open.thread.show(ThreadKey {
        account: 1,
        thread_id: "t-stay".into(),
        message_id: None,
    });
    open.until(&mut running, "the page", |o| !o.wholes().is_empty());
    open.thread.set_viewed(true);
    // Mail in the thread on screen.
    let (mail, event) = (
        Arc::clone(&running.mail),
        crate::notify::new_mail(1, "stay-1"),
    );
    running
        .wait(30, async move { mail.hear_for_tests(event).await })
        .unwrap();
    // Mail in another thread follows it, so the first one has had its turn.
    let (mail, event) = (
        Arc::clone(&running.mail),
        crate::notify::new_mail(1, "flight-1"),
    );
    running
        .wait(30, async move { mail.hear_for_tests(event).await })
        .unwrap();
    crate::notify::until(&mut running, "the other thread's notice", &center, |c| {
        !c.posted.lock().unwrap().is_empty()
    });
    let posted = center.posted.lock().unwrap();
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert!(
        posted[0].title.contains("Lusa Air")
            || posted[0].body.contains("London")
            || posted[0]
                .subtitle
                .as_deref()
                .is_some_and(|s| s.contains("London")),
        "{posted:?}"
    );
}

/// An open conversation nobody is looking at, as while another app has the
/// screen, gets its notice.
#[test]
fn a_reply_to_an_open_thread_out_of_view_is_announced() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let center = Arc::new(crate::notify::Center::default());
        let mail = Arc::clone(&running.mail);
        let notifier: Arc<dyn mailrs_ffi::Notifier> = Arc::clone(&center) as _;
        running
            .wait(30, async move { mail.set_notifier(notifier).await })
            .unwrap();
        let mut open = Shown::open(&running);
        // Another app came to the front before the page was up.
        open.thread.set_viewed(false);
        let key = ThreadKey {
            account: 1,
            thread_id: "t-stay".into(),
            message_id: None,
        };
        open.thread.show(key.clone());
        open.until(&mut running, "the page", |o| !o.wholes().is_empty());
        let (mail, event) = (
            Arc::clone(&running.mail),
            crate::notify::new_mail(1, "stay-1"),
        );
        running
            .wait(30, async move { mail.hear_for_tests(event).await })
            .unwrap();
        crate::notify::until(&mut running, "the notice", &center, |c| {
            !c.posted.lock().unwrap().is_empty()
        });
        // Coming back to it is what reads it.
        let mail = Arc::clone(&running.mail);
        let waiting = running.wait(30, mail.on_owner(unread(key.clone())));
        assert!(waiting.unwrap(), "{mode:?}");
        open.thread.set_viewed(true);
        crate::notify::until(&mut running, "the notice to go", &center, |c| {
            !c.withdrawn.lock().unwrap().is_empty()
        });
    }
}

/// A sender's band hidden in one window goes from every window that shows
/// the same list mail, as the GTK app's `Effect::ListNotices` does.
#[test]
fn hiding_a_band_in_one_conversation_hides_it_in_another() {
    let _demo = demo_lock();
    let mut running = Running::open(crate::common::Mode::Thread);
    let list = demo_thread(&mut running, NEWSLETTER);
    let mut first = Shown::open(&running);
    let mut second = Shown::open(&running);
    first.thread.show(list.key.clone());
    second.thread.show(list.key.clone());
    first.until(&mut running, "the first band", |o| band(o) == Some(true));
    second.until(&mut running, "the second band", |o| band(o) == Some(true));
    let thread = Arc::clone(&first.thread);
    running
        .wait(30, async move { thread.hide_list_notice().await })
        .expect("hidden");
    second.until(&mut running, "the other band to go", |o| {
        band(o) == Some(false)
    });
}

// ---- The cards reach the calendar (Phase F) --------------------------------

/// Puts the stay's booking on the demo's first calendar and waits for the
/// card to offer Show and Remove.
fn file_the_stay(running: &mut Running, open: &mut Shown) {
    open.until(running, "the booking card", |o| {
        card_link(o, "calendar").is_some()
    });
    let link = card_link(open, "calendar").unwrap();
    let thread = Arc::clone(&open.thread);
    let mut answer = running
        .wait(30, async move { thread.card(link).await })
        .expect("the card answers");
    if let mailrs_ffi::CardAnswer::ChooseCalendar { booking, targets } = &answer {
        let first = targets.first().expect("a calendar").clone();
        let (thread, booking) = (Arc::clone(&open.thread), *booking);
        answer = running
            .wait(30, async move {
                thread
                    .add_booking(booking, first.account, first.calendar)
                    .await
            })
            .expect("the booking goes on the calendar");
    }
    assert!(
        matches!(answer, mailrs_ffi::CardAnswer::Said { .. }),
        "{answer:?}"
    );
    open.until(running, "the card to show the filed events", |o| {
        card_link(o, "show").is_some()
    });
}

fn card(running: &mut Running, open: &Shown, link: String) -> mailrs_ffi::CardAnswer {
    let thread = Arc::clone(&open.thread);
    running
        .wait(30, async move { thread.card(link).await })
        .expect("the card answers")
}

/// Phase D review M10: a guest's name and answer come as one sentence from
/// Rust.
#[test]
fn a_guests_line_names_them_and_what_they_said() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the invitation card", |o| {
            last_invitation(o).is_some_and(|c| c.guests.is_some())
        });
        let rows = last_invitation(&open).unwrap().guests.unwrap().rows;
        assert!(!rows.is_empty(), "{mode:?}");
        for row in rows {
            assert_eq!(row.line, format!("{}: {}", row.name, row.said), "{mode:?}");
        }
    }
}

#[test]
fn show_in_calendar_shows_the_space_on_the_event() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let mut open = Shown::open(&running);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the card to offer Show in Calendar", |o| {
            last_invitation(o).is_some_and(|c| c.calendar == mailrs_ffi::CalendarButtonKind::Show)
        });
        let thread = Arc::clone(&open.thread);
        let shown = running
            .wait(30, async move { thread.show_in_calendar().await })
            .expect("the call goes");
        assert!(shown, "{mode:?}: the event is on the calendar");
        let mail = Arc::clone(&running.mail);
        let switch = running
            .wait(30, async move { mail.spaces().await })
            .unwrap();
        assert_eq!(switch.shown, mailrs_ffi::SpaceKind::Calendar, "{mode:?}");
        // Put the demo back on mail for the tests after this one.
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.show_space(mailrs_ffi::SpaceKind::Mail).await
            })
            .unwrap();
    }
}

#[test]
fn show_on_a_booking_whose_event_was_deleted_offers_add_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        file_the_stay(&mut running, &mut open);
        // The person deletes the event from the calendar.
        let account = stay.key.account;
        let mail = Arc::clone(&running.mail);
        let _ = running.wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    core.write(move |c| {
                        // Every event the stay filed carries its place's name.
                        c.execute(
                            "DELETE FROM events WHERE account_id = ?1 AND title LIKE '%Miradouro%'",
                            [account],
                        )?;
                        Ok(())
                    })
                    .await
                    .unwrap();
                })
            }),
        );
        let link = card_link(&open, "show").unwrap();
        let answer = card(&mut running, &open, link);
        assert_eq!(answer, mailrs_ffi::CardAnswer::Nothing, "{mode:?}");
        open.until(&mut running, "the card to offer Add again", |o| {
            page_has(o, "mailrs:card/calendar/") == Some(true)
        });
    }
}

#[test]
fn show_on_a_booking_shows_the_calendar_on_its_event() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        file_the_stay(&mut running, &mut open);
        let link = card_link(&open, "show").unwrap();
        let answer = card(&mut running, &open, link);
        assert_eq!(answer, mailrs_ffi::CardAnswer::Shown, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let switch = running
            .wait(30, async move { mail.spaces().await })
            .unwrap();
        assert_eq!(switch.shown, mailrs_ffi::SpaceKind::Calendar, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.show_space(mailrs_ffi::SpaceKind::Mail).await
            })
            .unwrap();
    }
}

#[test]
fn a_booking_says_when_its_calendar_was_turned_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        file_the_stay(&mut running, &mut open);
        let account = stay.key.account;
        let mail = Arc::clone(&running.mail);
        let _ = running.wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    core.write(move |c| mailrs_store::accounts::set_calendar_off(c, account, true))
                        .await
                        .unwrap();
                })
            }),
        );
        let link = card_link(&open, "show").unwrap();
        // Show, Update Calendar and Remove from Calendar, whichever the card has.
        for act in ["show", "calendar", "remove"] {
            let link = link.replace("card/show/", &format!("card/{act}/"));
            assert_eq!(
                card(&mut running, &open, link),
                mailrs_ffi::CardAnswer::Said {
                    line: "Calendar was turned off for this account in Online Accounts.".into(),
                    undo: None,
                },
                "{mode:?}: {act}"
            );
        }
        // The event comes back with the calendar, so the card keeps its link.
        assert!(card_link(&open, "show").is_some(), "{mode:?}");
    }
}

/// What the calendar's listener heard of Undo offers.
fn offers(listening: &super::calendar_changes::Listening) -> usize {
    listening.offers.lock().unwrap().len()
}

#[test]
fn remove_from_calendar_takes_the_events_off_with_one_undo() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let listening = Arc::new(super::calendar_changes::Listening::default());
        running
            .mail
            .on_calendar(Arc::clone(&listening) as Arc<dyn mailrs_ffi::CalendarListener>);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        file_the_stay(&mut running, &mut open);
        let before = offers(&listening);
        // The page offers Remove only for a cancelled booking; the link
        // names the booking all the same.
        let link = card_link(&open, "show")
            .unwrap()
            .replace("card/show/", "card/remove/");
        let answer = card(&mut running, &open, link);
        assert_eq!(answer, mailrs_ffi::CardAnswer::Nothing, "{mode:?}");
        super::calendar_changes::heard("the Undo offer", &listening, |l| {
            l.offers.lock().unwrap().len() > before
        });
        // One offer for every event the booking filed.
        assert_eq!(offers(&listening), before + 1, "{mode:?}");
        // The link is gone: the card offers Add again.
        open.until(&mut running, "the card to offer Add again", |o| {
            page_has(o, "mailrs:card/calendar/") == Some(true)
        });
    }
}

#[test]
fn undoing_a_removal_files_the_booking_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let listening = Arc::new(super::calendar_changes::Listening::default());
        running
            .mail
            .on_calendar(Arc::clone(&listening) as Arc<dyn mailrs_ffi::CalendarListener>);
        let stay = demo_thread(&mut running, STAY);
        let mut open = Shown::open(&running);
        open.thread.show(stay.key.clone());
        file_the_stay(&mut running, &mut open);
        let link = card_link(&open, "show")
            .unwrap()
            .replace("card/show/", "card/remove/");
        card(&mut running, &open, link);
        open.until(&mut running, "the card to offer Add again", |o| {
            page_has(o, "mailrs:card/calendar/") == Some(true)
        });
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move { mail.undo_calendar(None).await })
            .expect("the undo goes");
        open.until(&mut running, "the card to offer Show again", |o| {
            page_has(o, "mailrs:card/show/") == Some(true)
        });
    }
}

#[test]
fn remind_on_a_card_snoozes_the_conversation_until_the_day_before() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let bill = demo_thread(&mut running, "Your November invoice");
        let mut open = Shown::open(&running);
        open.thread.show(bill.key.clone());
        open.until(&mut running, "the bill's card", |o| {
            card_link(o, "remind").is_some()
        });
        let link = card_link(&open, "remind").unwrap();
        match card(&mut running, &open, link) {
            mailrs_ffi::CardAnswer::Acted { outcome } => {
                assert!(outcome.toast.is_some(), "{mode:?}: it says what it did");
                assert!(outcome.undo.is_some(), "{mode:?}: and offers Undo");
                assert!(
                    outcome.move_on,
                    "{mode:?}: the conversation leaves the inbox"
                );
            }
            other => panic!("{mode:?}: {other:?}"),
        }
    }
}

#[test]
fn an_account_that_withheld_the_calendar_gets_the_grant_access_question() {
    let _demo = demo_lock();
    let _withheld = crate::common::DemoVar::set("MAILRS_DEMO_WITHHOLD_CALENDAR", "1");
    for mode in BOTH {
        let mut running = Running::open(mode);
        // The third demo account never allowed the calendar.
        let thesis = demo_thread(&mut running, "Thesis chapter 3 feedback");
        let open = Shown::open(&running);
        open.thread.show(thesis.key.clone());
        // The account says what it withheld once its calendar was read.
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.calendar_tick_for_tests());
        let mut asked = None;
        for _ in 0..100 {
            let thread = Arc::clone(&open.thread);
            asked = running
                .wait(30, async move { thread.calendar_access().await })
                .expect("the call goes");
            if asked.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let asked = asked.expect("the question");
        assert_eq!(asked.account, thesis.key.account, "{mode:?}");
        assert!(
            !asked.heading.is_empty() && !asked.body.is_empty(),
            "{mode:?}"
        );
        // An account that allowed it has nothing to ask.
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let other = Shown::open(&running);
        other.thread.show(design.key.clone());
        let thread = Arc::clone(&other.thread);
        let none = running
            .wait(30, async move { thread.calendar_access().await })
            .expect("the call goes");
        assert!(none.is_none(), "{mode:?}: {none:?}");
    }
}

/// Holds the answer of the card's calendar read until the test lets it go.
struct HoldRead {
    held: async_channel::Sender<()>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl ThreadHold for HoldRead {
    fn bodies(&self, _message_ids: Vec<String>) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn sleep(&self, _seconds: u32) -> Option<BoxFuture<'static, ()>> {
        None
    }

    fn acted(&self, call: &str) -> Option<BoxFuture<'static, ()>> {
        if call != "calendar_read" {
            return None;
        }
        let release = self.release.lock().unwrap().take()?;
        let _ = self.held.try_send(());
        Some(Box::pin(async move {
            let _ = release.await;
        }))
    }
}

/// Phase D review M9: the card's read is held, the conversation leaves, the
/// read is let go, and no card comes back for a conversation that left.
#[test]
fn closing_the_conversation_drops_the_card_read() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldRead {
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(design.key.clone());
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the card to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        open.settle(&mut running, 2);
        // The last thing Swift heard of the card is that it went.
        let last = open.log.iter().rev().find_map(|s| match s {
            Seen::Invitation(card) => Some(card.is_none()),
            _ => None,
        });
        assert_eq!(
            last,
            Some(true),
            "{mode:?}: a card for a conversation that left"
        );
    }
}

#[test]
fn show_in_calendar_from_a_conversation_that_closed_shows_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let design = demo_thread(&mut running, "Invitation: Offline editor design review");
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldActed {
            call: "show_in_calendar",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, seen) = async_channel::unbounded();
        let thread = PenguinMail::open_thread_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            ThemeKind::Light,
            hold,
        );
        let mut open = Shown::new(thread, seen);
        open.thread.show(design.key.clone());
        open.until(&mut running, "the card to offer Show in Calendar", |o| {
            last_invitation(o).is_some_and(|c| c.calendar == mailrs_ffi::CalendarButtonKind::Show)
        });
        // The call reads the copy and waits; the conversation leaves; the
        // answer is let go.
        let thread = Arc::clone(&open.thread);
        let answered = running.call(async move { thread.show_in_calendar().await });
        running.wait(30, holding.recv()).unwrap();
        open.thread.clear();
        open.until(&mut running, "the page to go", |o| {
            o.log.iter().any(|s| matches!(s, Seen::Cleared))
        });
        release.send(()).unwrap();
        let shown = running
            .wait(30, answered.recv())
            .unwrap()
            .expect("the call answers");
        assert!(
            !shown,
            "{mode:?}: nothing to show for a conversation that left"
        );
        let mail = Arc::clone(&running.mail);
        let switch = running
            .wait(30, async move { mail.spaces().await })
            .unwrap();
        assert_eq!(switch.shown, mailrs_ffi::SpaceKind::Mail, "{mode:?}");
    }
}

#[test]
fn one_run_does_not_spoil_the_page_another_run_holds() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut first = Shown::open(&running);
        let mut second = Shown::open(&running);
        first.thread.show(sale.key.clone());
        second.thread.show(sale.key.clone());
        first.until(&mut running, "the first band", |o| band(o) == Some(true));
        second.until(&mut running, "the second band", |o| band(o) == Some(true));
        // The first run reads its page and waits for the second yes.
        for shown in [&first, &second] {
            let thread = Arc::clone(&shown.thread);
            let asked = running
                .wait(30, async move { thread.unsubscribe().await })
                .expect("the first question");
            assert!(
                matches!(asked, mailrs_ffi::UnsubscribeStep::LoadPage { .. }),
                "{mode:?}: {asked:?}"
            );
        }
        let thread = Arc::clone(&first.thread);
        let read = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the first run's second question");
        assert!(
            matches!(read, mailrs_ffi::UnsubscribeStep::Confirm { .. }),
            "{mode:?}: {read:?}"
        );
        // The second run takes the view for its own page.
        let thread = Arc::clone(&second.thread);
        let read = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second run's second question");
        assert!(
            matches!(read, mailrs_ffi::UnsubscribeStep::Confirm { .. }),
            "{mode:?}: {read:?}"
        );
        let resets = host
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| **c == "reset")
            .count();
        // The first run says no: that must not throw the second's page away.
        let thread = Arc::clone(&first.thread);
        running
            .wait(30, async move { thread.confirm_unsubscribe(false).await })
            .expect("the first run's no");
        let after = host
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| **c == "reset")
            .count();
        assert_eq!(
            after, resets,
            "{mode:?}: the first run reset the second's page"
        );
        // The second run's yes presses its own page.
        let thread = Arc::clone(&second.thread);
        let said = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the second run's answer");
        assert_eq!(
            said,
            mailrs_ffi::UnsubscribeStep::Said {
                line: "Unsubscribed from Linden Books".into()
            },
            "{mode:?}"
        );
    }
}

#[test]
fn a_run_whose_page_was_taken_opens_the_browser_instead_of_pressing_the_other_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let host = FakeHost::new(true);
        give_the_host(&mut running, &host);
        let sale = demo_thread(&mut running, SALE);
        let mut first = Shown::open(&running);
        let mut second = Shown::open(&running);
        first.thread.show(sale.key.clone());
        second.thread.show(sale.key.clone());
        first.until(&mut running, "the first band", |o| band(o) == Some(true));
        second.until(&mut running, "the second band", |o| band(o) == Some(true));
        for shown in [&first, &second] {
            let thread = Arc::clone(&shown.thread);
            running
                .wait(30, async move { thread.unsubscribe().await })
                .expect("the first question");
            let thread = Arc::clone(&shown.thread);
            running
                .wait(60, async move { thread.confirm_unsubscribe(true).await })
                .expect("the second question");
        }
        // The first run's yes finds the view on the second's page.
        let thread = Arc::clone(&first.thread);
        let said = running
            .wait(60, async move { thread.confirm_unsubscribe(true).await })
            .expect("the first run's answer");
        assert!(
            matches!(said, mailrs_ffi::UnsubscribeStep::OpenPage { .. })
                || matches!(&said, mailrs_ffi::UnsubscribeStep::Said { line } if line.is_empty()),
            "{mode:?}: {said:?}"
        );
        assert!(
            !*host.ever_pressed.lock().unwrap(),
            "{mode:?}: a button was pressed on a page another run read"
        );
    }
}

/// Swift reads none of the warning's links, so its page has the words and
/// no buttons.
#[test]
fn a_sender_warning_has_no_buttons() {
    let _demo = demo_lock();
    let _scams = crate::common::DemoVar::set("MAILRS_DEMO_SCAMS", "1");
    let mut running = Running::open(crate::common::Mode::Thread);
    let scam = demo_thread(&mut running, "Your invoice");
    let mut open = Shown::open(&running);
    open.thread.show(scam.key.clone());
    let drawn = |o: &Shown, class: &str| {
        o.log.iter().any(|seen| match seen {
            Seen::Whole { html, .. } => html.contains(class),
            Seen::Patch(articles) => articles.iter().any(|a| a.html.contains(class)),
            _ => false,
        })
    };
    open.until(&mut running, "the warning", |o| {
        drawn(o, "<aside class=\"sender-warning\"")
    });
    assert!(!drawn(&open, "mailrs:sender/"));
}
