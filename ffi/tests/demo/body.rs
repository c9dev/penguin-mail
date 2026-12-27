//! What the composer's body asks of Rust: the other way of writing,
//! Markdown typed into styled lines, pasted Markdown and the preview.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use crate::compose::{account, blank};
use mailrs_ffi::WritingFormat;

fn switch(
    running: &mut Running,
    draft: mailrs_ffi::DraftData,
    to: WritingFormat,
) -> mailrs_ffi::DraftData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.switch_format(draft, to))
        .expect("the format switches")
}

#[test]
fn switching_to_markdown_keeps_the_words_and_the_pictures() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let mut draft = blank(&mut running, id);
        draft.html =
            "<p>Look <img src=\"cid:a\" alt=\"beach\"> and <strong>read</strong></p>".into();
        let markdown = switch(&mut running, draft, WritingFormat::Markdown);
        assert!(
            markdown.markdown.contains("![beach](cid:a)"),
            "{mode:?}: {:?}",
            markdown.markdown
        );
        assert!(markdown.markdown.contains("**read**"), "{mode:?}");
        let back = switch(&mut running, markdown, WritingFormat::Rich);
        assert!(back.html.contains("cid:a"), "{mode:?}: {:?}", back.html);
        assert!(back.html.contains("<strong>read</strong>"), "{mode:?}");
    }
}

#[test]
fn format_turns_markdown_back_into_styles_and_keeps_picture_order() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let mut draft = blank(&mut running, id);
        // Rich lines that hold Markdown, with a picture on each of two lines.
        draft.html = "<p># Plan<img src=\"cid:a\" alt=\"a\"></p><p>- soup</p>\
                      <p>- <img src=\"cid:b\" alt=\"b\">salad</p>"
            .into();
        let formatted = switch(&mut running, draft, WritingFormat::Rich);
        assert!(
            formatted.html.contains("<h1"),
            "{mode:?}: {:?}",
            formatted.html
        );
        assert!(
            formatted.html.contains("<li"),
            "{mode:?}: {:?}",
            formatted.html
        );
        let (a, b) = (
            formatted
                .html
                .find("cid:a")
                .expect("the first picture stays"),
            formatted
                .html
                .find("cid:b")
                .expect("the second picture stays"),
        );
        assert!(
            a < b,
            "{mode:?}: the pictures keep their order: {:?}",
            formatted.html
        );
    }
}

#[test]
fn typed_markdown_in_a_rich_body_is_found() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let mut draft = blank(&mut running, id);
        draft.html = "<p>## Agenda</p><p>- first</p><p>- second</p>".into();
        assert!(running.mail.markdown_left(draft.html.clone()), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let formatted = running
            .wait(30, mail.format_stray_markdown(draft.clone()))
            .expect("formats")
            .unwrap_or_else(|| panic!("{mode:?}: there was Markdown to format"));
        assert!(
            formatted.html.contains("<h2"),
            "{mode:?}: {:?}",
            formatted.html
        );
        assert!(
            !running.mail.markdown_left(formatted.html.clone()),
            "{mode:?}"
        );
        // Prose has nothing to format, and a draft already formatted none.
        let mail = Arc::clone(&running.mail);
        let again = running
            .wait(30, mail.format_stray_markdown(formatted))
            .expect("asks");
        assert!(again.is_none(), "{mode:?}");
        draft.html = "<p>See you on Monday, all being well.</p>".into();
        assert!(!running.mail.markdown_left(draft.html), "{mode:?}");
    }
}

#[test]
fn plain_text_that_reads_as_markdown_pastes_as_rich_and_prose_does_not() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let plain = vec!["text/plain".to_string()];
    let html = running
        .mail
        .paste_as_rich("# Notes\n\n- one\n- two".into(), plain.clone())
        .expect("Markdown pastes styled");
    assert!(html.contains("<h1") && html.contains("<li"), "{html}");
    assert_eq!(
        running
            .mail
            .paste_as_rich("Thanks, see you soon.".into(), plain),
        None
    );
}

#[test]
fn a_copy_from_another_app_with_styles_is_left_alone() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let styled = vec!["text/html".to_string(), "text/plain".to_string()];
    assert_eq!(
        running
            .mail
            .paste_as_rich("# Notes\n\n- one".into(), styled),
        None
    );
}

#[test]
fn the_preview_matches_what_goes_out() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let mut draft = blank(&mut running, id);
        draft.html = "<p>Hello <strong>Ann</strong><script>alert(1)</script></p>".into();
        let page = running.mail.preview_page(draft.clone(), false);
        assert!(page.contains("<strong>Ann</strong>"), "{mode:?}: {page}");
        assert!(
            !page.contains("<script>alert"),
            "{mode:?}: scripts never run in a preview"
        );
        assert!(page.contains("script-src 'none'"), "{mode:?}");
        assert!(
            running
                .mail
                .preview_page(draft.clone(), true)
                .contains("invert"),
            "{mode:?}"
        );
        // A Markdown draft is shown as the message it becomes.
        let markdown = switch(&mut running, draft, WritingFormat::Markdown);
        let page = running.mail.preview_page(markdown, false);
        assert!(page.contains("<strong>Ann</strong>"), "{mode:?}: {page}");
    }
}

/// Serves `body` once on a port of this computer, with `content_type`, and
/// says where.
fn serve_once(content_type: &'static str, body: Vec<u8>, claimed: Option<usize>) -> String {
    // This computer is where the test's picture lives.
    mailrs_client::compose::web_picture::ALLOW_PRIVATE
        .store(true, std::sync::atomic::Ordering::SeqCst);
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                claimed.unwrap_or(body.len())
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{address}/logo.png")
}

#[test]
fn a_picture_from_a_file_is_described_by_its_name() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let made = running
        .mail
        .inline_picture("Beach at dusk.png".into(), png.clone())
        .expect("a picture");
    assert_eq!(made.alt, "Beach at dusk");
    assert_eq!(made.mime_type, "image/png");
    assert_eq!(made.filename, "Beach at dusk.png");
    assert!(made.cid.ends_with("@mailrs"), "{}", made.cid);
    // The bytes decide over the name.
    let renamed = running.mail.inline_picture("scan.dat".into(), png).unwrap();
    assert_eq!(renamed.mime_type, "image/png");
    // A name with no picture bytes still counts by its extension, and a
    // document is no picture.
    assert!(
        running
            .mail
            .inline_picture("a.jpg".into(), vec![1, 2, 3])
            .is_some()
    );
    assert!(
        running
            .mail
            .inline_picture("plan.pdf".into(), b"%PDF-1.7".to_vec())
            .is_none()
    );
}

/// The header of a PNG 8 pixels a side.
const SMALL_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08";

#[test]
fn a_quoted_picture_is_never_fetched() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let url = serve_once("image/png", SMALL_PNG.to_vec(), None);
    let mail = Arc::clone(&running.mail);
    let asked = running
        .wait(30, mail.web_picture(url.clone(), true))
        .unwrap();
    assert_eq!(asked, None, "a quote came in with someone else's mail");
    // The writer's own line is asked, which shows the server was never touched.
    let mail = Arc::clone(&running.mail);
    let own = running.wait(30, mail.web_picture(url, false)).unwrap();
    assert!(own.is_some_and(|bytes| bytes.starts_with(b"\x89PNG")));
}

#[test]
fn a_picture_on_the_writers_own_network_is_never_asked_for() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let url = serve_once("image/png", SMALL_PNG.to_vec(), None);
    // A mail link can put any address in a body, so the composer asks no
    // machine of the writer's own for it.
    mailrs_client::compose::web_picture::ALLOW_PRIVATE
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let mail = Arc::clone(&running.mail);
    assert_eq!(
        running.wait(30, mail.web_picture(url, false)).unwrap(),
        None
    );
}

#[test]
fn only_http_addresses_are_asked_for() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    for src in [
        "cid:logo@mailrs",
        "file:///etc/hosts",
        "data:image/png;base64,AAAA",
        "",
    ] {
        let mail = Arc::clone(&running.mail);
        let asked = running
            .wait(30, mail.web_picture(src.into(), false))
            .unwrap();
        assert_eq!(asked, None, "{src}");
    }
}

#[test]
fn a_big_picture_is_left_out() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    // The host says how big it is before it sends.
    let url = serve_once("image/png", vec![0; 16], Some(9 << 20));
    let mail = Arc::clone(&running.mail);
    assert_eq!(
        running.wait(30, mail.web_picture(url, false)).unwrap(),
        None
    );
    // And a host that is not a picture is never drawn.
    let url = serve_once("text/html", b"<html></html>".to_vec(), None);
    let mail = Arc::clone(&running.mail);
    assert_eq!(
        running.wait(30, mail.web_picture(url, false)).unwrap(),
        None
    );
}

#[test]
fn a_cid_with_no_part_goes_out_as_nothing() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let mut draft = blank(&mut running, id);
        draft.html = "<p>Look <img src=\"cid:kept@mailrs\" alt=\"kept\"> and \
                      <img src=\"cid:gone@mailrs\" alt=\"gone\"> and \
                      <img src=\"https://example.com/logo.png\" alt=\"web\"></p>"
            .into();
        draft.attachments = vec![mailrs_ffi::AttachmentFile {
            filename: "kept.png".into(),
            mime_type: "image/png".into(),
            data: b"\x89PNG\r\n\x1a\nrest".to_vec(),
            content_id: Some("kept@mailrs".into()),
        }];
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Pictures".into();
        let mail = Arc::clone(&running.mail);
        // The saved copy is what goes out: read it back from the draft.
        let saved = running
            .wait(30, mail.save(draft))
            .expect("the draft saves")
            .draft_id;
        let html = crate::compose::reopen(&mut running, id, saved)
            .rich
            .map(|rich| rich.to_html())
            .unwrap_or_default();
        assert!(html.contains("kept@mailrs"), "{mode:?}: {html}");
        assert!(!html.contains("gone@mailrs"), "{mode:?}: {html}");
        assert!(html.contains("example.com/logo.png"), "{mode:?}: {html}");
    }
}

#[test]
fn add_link_fills_in_the_scheme_and_the_words() {
    let link = mailrs_ffi::new_body_link("".into(), "ann@example.com".into()).expect("a link");
    assert_eq!(link.address, "mailto:ann@example.com");
    assert_eq!(link.words, "mailto:ann@example.com");
    let web = mailrs_ffi::new_body_link("Our site".into(), "example.com".into()).expect("a link");
    assert_eq!(web.address, "https://example.com");
    assert_eq!(web.words, "Our site");
    assert_eq!(mailrs_ffi::new_body_link("x".into(), " ".into()), None);
}
