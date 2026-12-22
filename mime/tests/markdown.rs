use mailrs_mime::{read, summary};

fn alternative(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut raw =
        String::from("Subject: Notes\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n");
    for (kind, text) in parts {
        raw.push_str(&format!("--b\r\nContent-Type: {kind}\r\n\r\n{text}\r\n"));
    }
    raw.push_str("--b--\r\n");
    raw.into_bytes()
}

const SOURCE: &str = "# Plan\n\n- one\n- [two](https://example.com/)\n\n```\nlet x = 1;\n```";

#[test]
fn markdown_alone_is_shown_formatted_and_kept_as_text() {
    let body = read(
        b"Content-Type: text/markdown; charset=utf-8; variant=GFM\r\n\r\n# Plan\r\n\r\n- one\r\n",
    );
    let html = body.html.unwrap();
    assert!(
        html.contains("<h1>Plan</h1>") && html.contains("<li>one</li>"),
        "{html}"
    );
    assert!(body.text.unwrap().starts_with("# Plan"));
}

#[test]
fn markdown_beats_plain_text() {
    let body = read(&alternative(&[
        ("text/plain", "Plan plain"),
        ("text/markdown", SOURCE),
    ]));
    let html = body.html.unwrap();
    assert!(html.contains("<h1>Plan</h1>"));
    assert!(html.contains(r#"<a href="https://example.com/">two</a>"#));
    assert!(html.contains("<pre><code>let x = 1;"));
    assert_eq!(body.text.as_deref(), Some(SOURCE));
}

#[test]
fn markdown_before_plain_text_still_wins() {
    let body = read(&alternative(&[
        ("text/markdown", SOURCE),
        ("text/plain", "Plan plain"),
    ]));
    assert_eq!(body.text.as_deref(), Some(SOURCE));
    assert!(body.html.unwrap().contains("<h1>Plan</h1>"));
}

#[test]
fn an_html_alternative_wins_over_markdown() {
    let body = read(&alternative(&[
        ("text/markdown", SOURCE),
        ("text/html", "<p>Sent as HTML</p>"),
    ]));
    assert_eq!(body.html.as_deref(), Some("<p>Sent as HTML</p>"));
}

#[test]
fn markdown_beside_an_attachment_is_the_body() {
    let raw = "Content-Type: multipart/mixed; boundary=m\r\n\r\n\
--m\r\nContent-Type: text/markdown\r\n\r\n# Plan\r\n\
--m\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nSGk=\r\n\
--m--\r\n";
    let body = read(raw.as_bytes());
    assert!(body.html.unwrap().contains("<h1>Plan</h1>"));
    assert_eq!(body.attachments.len(), 1);
}

#[test]
fn a_markdown_file_attachment_is_not_the_body() {
    let raw = "Content-Type: multipart/mixed; boundary=m\r\n\r\n\
--m\r\nContent-Type: text/plain\r\n\r\nSee notes\r\n\
--m\r\nContent-Type: text/markdown; name=notes.md\r\nContent-Disposition: attachment; filename=notes.md\r\n\r\n# Notes\r\n\
--m--\r\n";
    let body = read(raw.as_bytes());
    assert_eq!(body.html, None);
    assert_eq!(body.text.as_deref(), Some("See notes"));
}

#[test]
fn raw_html_in_markdown_is_left_for_the_sanitiser_and_not_run_here() {
    // The renderer passes raw HTML through; the pane's sanitiser strips it.
    // This pins that the source text stays the Markdown, tags and all.
    let body = read(b"Content-Type: text/markdown\r\n\r\n<script>alert(1)</script>\r\n\r\n<img src=x onerror=alert(1)>\r\n");
    assert!(body.text.unwrap().contains("<script>"));
}

#[test]
fn the_snippet_is_the_drawn_text_and_search_keeps_the_source() {
    let raw = alternative(&[("text/markdown", "# Heading\n\nSome **bold** words")]);
    assert_eq!(summary(&raw).snippet, "Heading Some bold words");
    assert!(read(&raw).text.unwrap().contains("**bold**"));
}

#[test]
fn a_markdown_table_arrives_as_a_table_inside_the_markdown_wrapper() {
    let body = read(b"Content-Type: text/markdown\r\n\r\n| a | b |\n|---|---|\n| 1 | 2 |\n");
    let html = body.html.unwrap();
    assert!(html.starts_with("<div class=\"markdown\">"), "{html}");
    assert!(
        html.contains("<table>") && html.contains("<td>1</td>"),
        "{html}"
    );
}

#[test]
fn a_senders_html_gets_no_markdown_wrapper() {
    let body = read(b"Content-Type: text/html\r\n\r\n<table><tr><td>1</td></tr></table>");
    assert!(!body.html.unwrap().contains("markdown"));
}
