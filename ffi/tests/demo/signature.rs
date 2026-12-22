//! The signature box's Bold, Italic, Link and Preview through the ffi, as
//! the Mac's Settings call them.

use mailrs_ffi::{SignatureMark, mark_signature, signature_preview_page};

#[test]
fn bold_goes_around_the_selection_in_markdown() {
    let marked = mark_signature("Jürgen Smith".into(), 7, 12, SignatureMark::Bold);
    assert_eq!(marked.text, "Jürgen **Smith**");
    assert_eq!((marked.start, marked.end), (9, 14));
}

#[test]
fn bold_comes_off_a_bold_selection() {
    let marked = mark_signature("**Jane**".into(), 0, 8, SignatureMark::Bold);
    assert_eq!(marked.text, "Jane");
    assert_eq!((marked.start, marked.end), (0, 4));
}

#[test]
fn an_html_signature_gets_tags_and_a_link_selects_its_address() {
    let marked = mark_signature("<p>site</p>".into(), 3, 7, SignatureMark::Link);
    assert_eq!(marked.text, "<p><a href=\"https://\">site</a></p>");
    assert_eq!((marked.start, marked.end), (12, 20));
    let italic = mark_signature("<p>site</p>".into(), 3, 7, SignatureMark::Italic);
    assert_eq!(italic.text, "<p><i>site</i></p>");
}

#[test]
fn the_preview_fills_in_the_address_and_runs_no_script() {
    let page = signature_preview_page(
        "**Jane Doe**\n<email>".into(),
        "jane@example.com".into(),
        false,
    );
    assert!(page.contains("<strong>Jane Doe</strong>"), "{page}");
    assert!(page.contains("jane@example.com"), "{page}");
    assert!(page.contains("script-src 'none'"), "{page}");
}
