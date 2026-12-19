//! Mail files and attached messages, opened through the loose door: read
//! once, held under an id, shown once by a conversation of their own.

use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use futures::future::LocalBoxFuture;
use mailrs_ffi::{
    ArticlePatch, AttachmentRow, ImageOffer, PreviewData, ThemeKind, ThreadHandle, ThreadKey,
    ThreadSink,
};

const KITES: &[u8] = b"From: Carl <carl@example.com>\r\nTo: me@example.com\r\n\
    Subject: Kite plans\r\nDate: Mon, 19 Oct 2026 08:12:00 +0000\r\n\
    Message-ID: <kites@example.com>\r\nContent-Type: text/plain\r\n\r\n\
    We fly at dawn on the ridge.\r\n";

/// What a conversation's sink heard that these tests care about.
#[derive(Default)]
struct Heard {
    pages: Vec<String>,
    attachments: Vec<AttachmentRow>,
}

struct Recorder(Arc<Mutex<Heard>>);

impl ThreadSink for Recorder {
    fn whole(&self, html: String, _: String, _: bool) {
        self.0.lock().unwrap().pages.push(html);
    }
    fn patch(&self, _: Vec<ArticlePatch>) {}
    fn attachments(&self, items: Vec<AttachmentRow>) {
        self.0.lock().unwrap().attachments = items;
    }
    fn offer_images(&self, _: Option<ImageOffer>) {}
    fn toast(&self, _: String) {}
    fn offer_remember(&self, _: Option<mailrs_ffi::RememberData>) {}
    fn invitation(&self, _: Option<mailrs_ffi::InvitationCardData>) {}
    fn seal(&self, _: Option<mailrs_ffi::SealData>) {}
    fn translation(&self, _: Option<mailrs_ffi::TranslationCardData>) {}
    fn list_band(&self, _: bool) {}
    fn cleared(&self) {}
}

fn window(running: &Running) -> (Arc<ThreadHandle>, Arc<Mutex<Heard>>) {
    let heard = Arc::new(Mutex::new(Heard::default()));
    let thread = Arc::clone(&running.mail)
        .open_thread(Arc::new(Recorder(Arc::clone(&heard))), ThemeKind::Light);
    (thread, heard)
}

fn write(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// Waits until the page holds `text`.
fn until_page_has(running: &mut Running, heard: &Arc<Mutex<Heard>>, text: &str) {
    for _ in 0..300 {
        if heard.lock().unwrap().pages.iter().any(|p| p.contains(text)) {
            return;
        }
        running.wait(30, async {});
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the page never held {text:?}");
}

#[test]
fn a_mail_file_opens_as_a_loose_message_for_the_default_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "kites.eml", KITES);
        let mail = Arc::clone(&running.mail);
        let file = running
            .wait(30, async move { mail.read_mail_file(path).await })
            .expect("the file reads");
        assert!(file.answerable, "{mode:?}: the demo has accounts");
        let (thread, heard) = window(&running);
        let shown = Arc::clone(&thread);
        running
            .wait(30, async move { shown.show_loose(file.id).await })
            .expect("shown");
        until_page_has(&mut running, &heard, "We fly at dawn on the ridge.");
        let titled = Arc::clone(&thread);
        let title = running
            .wait(30, async move { titled.title().await })
            .expect("the title answers")
            .expect("a message is open");
        assert_eq!(title.title, "Kite plans", "{mode:?}");
        assert_eq!(title.subtitle, "kites.eml", "{mode:?}");
    }
}

#[test]
fn a_file_with_no_header_is_no_message_in_ffi() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "notes.eml", b"just some notes\n");
        let mail = Arc::clone(&running.mail);
        let err = running
            .wait(30, async move { mail.read_mail_file(path).await })
            .expect_err("notes are not a message");
        assert_eq!(
            err.to_string(),
            "This file does not hold a message.",
            "{mode:?}"
        );
    }
}

#[test]
fn a_loose_id_shows_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "kites.eml", KITES);
        let mail = Arc::clone(&running.mail);
        let file = running
            .wait(30, async move { mail.read_mail_file(path).await })
            .unwrap();
        let (thread, _) = window(&running);
        let (first, second) = (Arc::clone(&thread), Arc::clone(&thread));
        let id = file.id;
        running
            .wait(30, async move { first.show_loose(id).await })
            .expect("the first show");
        let again = running.wait(30, async move { second.show_loose(id).await });
        assert!(again.is_err(), "{mode:?}: the stash is taken");
    }
}

#[test]
fn a_forgotten_file_does_not_show() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "kites.eml", KITES);
        let mail = Arc::clone(&running.mail);
        let file = running
            .wait(30, async move { mail.read_mail_file(path).await })
            .unwrap();
        running.mail.forget_loose_file(file.id);
        let (thread, _) = window(&running);
        let id = file.id;
        let shown = running.wait(30, async move { thread.show_loose(id).await });
        assert!(shown.is_err(), "{mode:?}");
    }
}

#[test]
fn view_source_and_export_read_the_bytes_the_loose_window_holds() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "kites.eml", KITES);
        let mail = Arc::clone(&running.mail);
        let file = running
            .wait(30, async move { mail.read_mail_file(path).await })
            .unwrap();
        let (thread, heard) = window(&running);
        let shown = Arc::clone(&thread);
        running
            .wait(30, async move { shown.show_loose(file.id).await })
            .unwrap();
        until_page_has(&mut running, &heard, "ridge");
        let sourced = Arc::clone(&thread);
        let source = running
            .wait(30, async move { sourced.source(None).await })
            .expect("the source");
        assert_eq!(source.raw, KITES.to_vec(), "{mode:?}");
        let out = dir.path().join("out.eml");
        let to = out.to_string_lossy().into_owned();
        let exported = Arc::clone(&thread);
        running
            .wait(30, async move { exported.export_message(None, to).await })
            .expect("the export");
        assert_eq!(std::fs::read(&out).unwrap(), KITES.to_vec(), "{mode:?}");
    }
}

#[test]
fn an_attached_message_opens_as_loose_for_its_threads_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let key = running
            .wait(
                30,
                mail.on_owner(move |core| -> LocalBoxFuture<'static, ThreadKey> {
                    Box::pin(async move {
                        core.read(move |c| {
                            let (account, thread_id): (i64, String) = c.query_row(
                                "SELECT account_id, id FROM threads WHERE subject = ?1",
                                ["Fwd: Cabin booking confirmed"],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )?;
                            Ok(ThreadKey {
                                account,
                                thread_id,
                                message_id: None,
                            })
                        })
                        .await
                        .expect("the demo thread")
                    })
                }),
            )
            .unwrap();
        let (thread, heard) = window(&running);
        thread.show(key);
        for _ in 0..300 {
            if !heard.lock().unwrap().attachments.is_empty() {
                break;
            }
            running.wait(30, async {});
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let row = heard.lock().unwrap().attachments[0].clone();
        assert_eq!(row.filename, "Cabin booking confirmed.eml", "{mode:?}");
        let previewing = Arc::clone(&thread);
        let id = row.id.clone();
        let shown = running
            .wait(30, async move { previewing.preview_attachment(id).await })
            .expect("previewed");
        let PreviewData::Message { file } = shown else {
            panic!("{mode:?}: an attached message is a window, not a file: {shown:?}");
        };
        assert!(file.answerable, "{mode:?}");
        let (second, seen) = window(&running);
        let showing = Arc::clone(&second);
        running
            .wait(30, async move { showing.show_loose(file.id).await })
            .expect("the attached message shows");
        until_page_has(&mut running, &seen, "Cabin");
        let titled = Arc::clone(&second);
        let title = running
            .wait(30, async move { titled.title().await })
            .unwrap()
            .unwrap();
        assert_eq!(
            title.subtitle, "Attached to Fwd: Cabin booking confirmed",
            "{mode:?}"
        );
    }
}
