//! The open conversation, as Swift shows it, under both owners. A
//! recording `ThreadSink` keeps every page and patch in the order Swift
//! would get them.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use futures::future::{BoxFuture, LocalBoxFuture};
use mailrs_client::core::Core;
use mailrs_client::settings::{MarkRead, RemoteImages};
use mailrs_ffi::{
    ArticlePatch, AttachmentRow, ImageOffer, PenguinMail, ThemeKind, ThreadHandle, ThreadHold,
    ThreadKey, ThreadSink,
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
        assert!(
            !main.log.iter().any(|s| matches!(s, Seen::Patch(_))),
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
        assert!(
            !main.log[main_before..]
                .iter()
                .any(|s| matches!(s, Seen::Patch(_) | Seen::Whole { .. })),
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
