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
        assert!(formatted.html.contains("<h1"), "{mode:?}: {:?}", formatted.html);
        assert!(formatted.html.contains("<li"), "{mode:?}: {:?}", formatted.html);
        let (a, b) = (
            formatted.html.find("cid:a").expect("the first picture stays"),
            formatted.html.find("cid:b").expect("the second picture stays"),
        );
        assert!(a < b, "{mode:?}: the pictures keep their order: {:?}", formatted.html);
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
        assert!(formatted.html.contains("<h2"), "{mode:?}: {:?}", formatted.html);
        assert!(!running.mail.markdown_left(formatted.html.clone()), "{mode:?}");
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
        running.mail.paste_as_rich("Thanks, see you soon.".into(), plain),
        None
    );
}

#[test]
fn a_copy_from_another_app_with_styles_is_left_alone() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let styled = vec!["text/html".to_string(), "text/plain".to_string()];
    assert_eq!(
        running.mail.paste_as_rich("# Notes\n\n- one".into(), styled),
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
        assert!(!page.contains("<script>alert"), "{mode:?}: scripts never run in a preview");
        assert!(page.contains("script-src 'none'"), "{mode:?}");
        assert!(running.mail.preview_page(draft.clone(), true).contains("invert"), "{mode:?}");
        // A Markdown draft is shown as the message it becomes.
        let markdown = switch(&mut running, draft, WritingFormat::Markdown);
        let page = running.mail.preview_page(markdown, false);
        assert!(page.contains("<strong>Ann</strong>"), "{mode:?}: {page}");
    }
}
