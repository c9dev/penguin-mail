//! HTML read without a browser: the text a reader would see, and the tags
//! around it.
//!
//! Scanning for `<` and `>` by hand stops at the first attribute whose
//! value holds a `>`, such as `title="a > b"`, and reads the rest of the
//! tag as words. [`walk`] runs html5ever's tokenizer instead, which knows
//! attribute quoting, comments, character references, and the raw text
//! inside `<script>` and `<style>`.

use std::cell::RefCell;

use html5ever::Attribute;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

/// One tag, as the tokenizer read it.
pub struct Tag<'a> {
    /// The name in lower case.
    pub name: &'a str,
    /// An end tag, such as `</p>`.
    pub closing: bool,
    attributes: &'a [Attribute],
}

impl Tag<'_> {
    /// The value of the attribute `name`, with its character references
    /// decoded. An attribute written with no value has an empty one.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| &*a.name.local == name)
            .map(|a| &*a.value)
    }

    /// Every attribute value on the tag.
    pub fn values(&self) -> impl Iterator<Item = &str> {
        self.attributes.iter().map(|a| &*a.value)
    }

    /// Every attribute on the tag as its name in lower case and its decoded
    /// value, in the order written. A name written twice comes once, as a
    /// browser reads it.
    pub fn attributes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attributes.iter().map(|a| (&*a.name.local, &*a.value))
    }
}

/// A piece of an HTML document, in the order it comes.
pub enum Piece<'a> {
    /// A run of text between two tags, character references decoded.
    Text(&'a str),
    Tag(Tag<'a>),
}

/// Hands every run of text and every tag in `html` to `visit`, in order.
/// Comments and the doctype are left out, and so is nothing else: the
/// text inside `<script>` and `<style>` arrives as text, for the caller
/// to drop.
///
/// Text with a tag no one writes by hand or by program, of a thousand
/// attributes, comes as its words alone (see [`crowded`]).
pub fn walk(html: &str, mut visit: impl FnMut(Piece<'_>)) {
    if crowded(html) {
        let mut rest = html;
        while !rest.is_empty() {
            let (text, tag) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
            if !text.is_empty() {
                visit(Piece::Text(text));
            }
            rest = tag.split_once('>').map_or("", |(_, after)| after);
        }
        return;
    }
    let sink = Sink {
        visit: RefCell::new(visit),
        text: RefCell::new(String::new()),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.flush();
}

/// How many attributes a tag may have. html5ever holds each new name
/// against all before it, so two hundred thousand on one tag took it half a
/// minute. The most a mail program writes is some tens.
const MOST_ATTRIBUTES: i32 = 1_000;

/// Whether a tag in `html` has more attributes than any real one.
///
/// Where a tag starts depends on what is a comment, a style or a script,
/// which only the parser knows. So this follows a tag from every `<` that
/// could start one, all in one pass: it keeps, for each state the tokenizer
/// could be in, the most attributes any of them has by now. It never counts
/// fewer than the parser.
pub(crate) fn crowded(html: &str) -> bool {
    has_more_attributes_than(MOST_ATTRIBUTES, html)
}

fn has_more_attributes_than(limit: i32, html: &str) -> bool {
    const NONE: i32 = -1;
    // In a tag's name; before an attribute; in its name; after it; before
    // its value; in a value in double quotes, single quotes or none.
    const TAG: usize = 0;
    const BEFORE: usize = 1;
    const NAME: usize = 2;
    const AFTER: usize = 3;
    const EQUALS: usize = 4;
    const DOUBLE: usize = 5;
    const SINGLE: usize = 6;
    const BARE: usize = 7;
    // Where a byte takes a tag from one state, and whether it starts an
    // attribute; `None` when it ends the tag.
    let step = |state: usize, byte: u8| {
        Some(match (state, byte) {
            (DOUBLE, b'"') | (SINGLE, b'\'') => (BEFORE, 0),
            (DOUBLE | SINGLE, _) => (state, 0),
            (_, b'>') => return None,
            (EQUALS, b'"') => (DOUBLE, 0),
            (EQUALS, b'\'') => (SINGLE, 0),
            (EQUALS, b) if b.is_ascii_whitespace() => (EQUALS, 0),
            (EQUALS, _) => (BARE, 0),
            (NAME | AFTER, b'=') => (EQUALS, 0),
            (NAME | AFTER, b) if b.is_ascii_whitespace() => (AFTER, 0),
            (BARE, b'/') => (BARE, 0),
            (_, b) if b == b'/' || b.is_ascii_whitespace() => (BEFORE, 0),
            (BEFORE | AFTER, _) => (NAME, 1),
            _ => (state, 0),
        })
    };
    let bytes = html.as_bytes();
    let mut most = [NONE; 8];
    let mut at = 0;
    while at < bytes.len() {
        // Text, and a picture written into its own address, are most of a
        // long message, and a tag is most often the only one it could be.
        let mut live = (0..most.len()).filter(|state| most[*state] != NONE);
        match (live.next(), live.next()) {
            (None, _) => match html[at..].find('<') {
                Some(next) => at += next,
                None => return false,
            },
            (Some(mut state), None) => {
                let mut count = std::mem::replace(&mut most[state], NONE);
                let mut ended = false;
                while at < bytes.len()
                    && bytes[at] != b'<'
                    && !(bytes[at] == b'/' && bytes[at - 1] == b'<')
                {
                    let Some((to, more)) = step(state, bytes[at]) else {
                        ended = true;
                        break;
                    };
                    (state, count) = (to, count + more);
                    at += 1;
                }
                if count > limit {
                    return true;
                }
                if ended {
                    at += 1;
                    continue;
                }
                if at == bytes.len() {
                    return false;
                }
                most[state] = count;
            }
            _ => {}
        }
        let byte = bytes[at];
        let mut next = [NONE; 8];
        for (state, &count) in most.iter().enumerate().filter(|(_, count)| **count != NONE) {
            if let Some((to, more)) = step(state, byte) {
                next[to] = next[to].max(count + more);
            }
        }
        // The slash of an end tag stands before its name, not after it.
        let name = at + 1 + usize::from(bytes.get(at + 1) == Some(&b'/'));
        let starts = byte == b'<' && bytes.get(name).is_some_and(u8::is_ascii_alphabetic);
        if starts || (byte == b'/' && at > 0 && bytes[at - 1] == b'<') {
            next[TAG] = next[TAG].max(0);
        }
        if next.iter().any(|count| *count > limit) {
            return true;
        }
        most = next;
        at += 1;
    }
    false
}

struct Sink<F> {
    visit: RefCell<F>,
    /// Text gathered since the last tag. The tokenizer hands text over in
    /// pieces, split at references and line breaks, and a caller wants the
    /// run whole.
    text: RefCell<String>,
}

impl<F: FnMut(Piece<'_>)> Sink<F> {
    fn flush(&self) {
        let text = std::mem::take(&mut *self.text.borrow_mut());
        if !text.is_empty() {
            (self.visit.borrow_mut())(Piece::Text(&text));
        }
    }
}

impl<F: FnMut(Piece<'_>)> TokenSink for Sink<F> {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::CharacterTokens(text) => self.text.borrow_mut().push_str(&text),
            Token::TagToken(tag) => {
                self.flush();
                let opening = tag.kind == TagKind::StartTag;
                (self.visit.borrow_mut())(Piece::Tag(Tag {
                    name: &tag.name,
                    closing: !opening,
                    attributes: &tag.attrs,
                }));
                // Without a tree builder the tokenizer has nobody to tell it
                // that a script's text is not markup, so the sink does.
                if opening && let Some(raw) = raw_kind(&tag.name) {
                    return TokenSinkResult::RawData(raw);
                }
            }
            Token::EOFToken => self.flush(),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// How the tokenizer reads what follows the start tag `name`, when that is
/// text up to the matching end tag rather than markup.
fn raw_kind(name: &str) -> Option<RawKind> {
    match name {
        "script" => Some(RawKind::ScriptData),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(RawKind::Rawtext),
        "title" | "textarea" => Some(RawKind::Rcdata),
        _ => None,
    }
}

/// Whether [`walk`] reads what follows the start tag `name`, given in lower
/// case, as text up to its end tag, so that a tag written inside it is not
/// a tag. Code that finds tags by their offsets has to skip the same.
pub fn holds_text(name: &str) -> bool {
    raw_kind(name).is_some()
}

/// Whether `html` names an inline image at all: a quick look before
/// anyone goes through the attachments. A scheme reads the same in any
/// case, so `CID:` counts as `cid:` does.
pub fn names_a_cid(html: &str) -> bool {
    html.as_bytes()
        .windows(SCHEME.len())
        .any(|at| at.eq_ignore_ascii_case(SCHEME))
}

/// The scheme an HTML body names an inline image by.
const SCHEME: &[u8] = b"cid:";

/// Whether `html` points at the inline image `cid` from one of its tags,
/// such as an image's `src` or a cell's `background`. The whole id has to
/// match, because `cid:logo` and `cid:logo2` name two different images.
/// Text that mentions the id, and a comment, point at nothing. The scheme
/// may come in any case; the id is the sender's and keeps its own.
pub fn refers_to_cid(html: &str, cid: &str) -> bool {
    refers_to_cids(html, &[cid])[0]
}

/// [`refers_to_cid`] for several ids at once, in one pass over the HTML:
/// whether it points at each of them, in the order given. A message with
/// many inline pictures asks about all of them together, since reading
/// the HTML once for each took a megabyte of mail seconds.
pub fn refers_to_cids(html: &str, cids: &[&str]) -> Vec<bool> {
    let mut found = vec![false; cids.len()];
    walk(html, |piece| {
        let Piece::Tag(tag) = piece else {
            return;
        };
        for value in tag.values() {
            let bytes = value.as_bytes();
            for at in 0..bytes.len() {
                let Some(rest) = bytes[at..]
                    .get(..SCHEME.len())
                    .filter(|scheme| scheme.eq_ignore_ascii_case(SCHEME))
                    // The scheme is ASCII, so the id starts on a character.
                    .map(|_| &value[at + SCHEME.len()..])
                else {
                    continue;
                };
                for (seen, cid) in found.iter_mut().zip(cids) {
                    *seen = *seen
                        || rest.strip_prefix(cid).is_some_and(|after| {
                            after.chars().next().is_none_or(|c| {
                                !c.is_ascii_alphanumeric()
                                    && !matches!(c, '-' | '_' | '.' | '@' | '+')
                            })
                        });
                }
            }
        }
    });
    found
}

/// Whether `name`, given in lower case, is an element that has no content
/// and no end tag, such as `img`.
pub fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Tags whose content a reader never sees.
pub(crate) fn hidden(name: &str) -> bool {
    matches!(
        name,
        "head" | "title" | "style" | "script" | "noscript" | "template"
    )
}

/// Tags that start and end a line of their own.
pub(crate) fn block(name: &str) -> bool {
    matches!(
        name,
        "div"
            | "li"
            | "tr"
            | "ul"
            | "ol"
            | "table"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "hr"
            | "dt"
            | "dd"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

/// Plain text from HTML, the way a reader would take it in: what a browser
/// hides is dropped, a block or a `<br>` ends a line, a paragraph has a
/// blank line on either side, and runs of spaces and line breaks in the source
/// are one space, except inside `<pre>`.
pub fn html_to_text(html: &str) -> String {
    let mut text = Text::default();
    walk(html, |piece| match piece {
        Piece::Text(words) => text.words(words),
        Piece::Tag(tag) => text.tag(&tag),
    });
    text.finish()
}

#[derive(Default)]
struct Text {
    out: String,
    /// How deep inside tags whose content is hidden.
    hidden: usize,
    /// How deep inside `<pre>`.
    pre: usize,
    /// Whitespace came since the last word, and a space is owed before the
    /// next one.
    space: bool,
}

impl Text {
    fn words(&mut self, words: &str) {
        if self.hidden > 0 {
            return;
        }
        if self.pre > 0 {
            self.out.push_str(&words.replace('\u{a0}', " "));
            return;
        }
        for character in words.chars() {
            // A non-breaking space reads as a space.
            if character.is_whitespace() {
                self.space = true;
                continue;
            }
            if self.space && !self.out.is_empty() && !self.out.ends_with('\n') {
                self.out.push(' ');
            }
            self.space = false;
            self.out.push(character);
        }
    }

    fn tag(&mut self, tag: &Tag<'_>) {
        // A browser ends the head at the body, with or without `</head>`.
        if tag.name == "body" && !tag.closing {
            self.hidden = 0;
        }
        if hidden(tag.name) {
            self.hidden = match tag.closing {
                true => self.hidden.saturating_sub(1),
                false => self.hidden + 1,
            };
            return;
        }
        if self.hidden > 0 {
            return;
        }
        match tag.name {
            "br" => self.push_break(),
            // A paragraph stands apart from what comes before and after
            // it, the way its margins set it apart in a browser.
            "p" => self.end_line(2),
            // The cells of a row share its line, and only their borders or
            // padding set them apart in a browser.
            "td" | "th" => self.space = true,
            "pre" => {
                self.end_line(1);
                self.pre = match tag.closing {
                    true => self.pre.saturating_sub(1),
                    false => self.pre + 1,
                };
            }
            name if block(name) => self.end_line(1),
            _ => {}
        }
    }

    fn push_break(&mut self) {
        self.out.push('\n');
        self.space = false;
    }

    /// Ends the current line so the text finishes with `breaks` line
    /// breaks. The start of the text needs none.
    fn end_line(&mut self, breaks: usize) {
        self.space = false;
        if self.out.is_empty() {
            return;
        }
        let have = self.out.len() - self.out.trim_end_matches('\n').len();
        for _ in have..breaks {
            self.out.push('\n');
        }
    }

    fn finish(self) -> String {
        let mut text = String::with_capacity(self.out.len());
        let mut blank = 0;
        for line in self.out.lines().map(str::trim_end) {
            if line.is_empty() {
                blank += 1;
                // One blank line is a paragraph break; more say nothing.
                if blank > 1 || text.is_empty() {
                    continue;
                }
            } else {
                blank = 0;
            }
            text.push_str(line);
            text.push('\n');
        }
        text.trim_end().to_string()
    }
}

/// Largest inline image a message shows: as much as mail services let a
/// whole message carry, so a phone's full-size photo is under it.
pub const INLINE_LIMIT: i64 = 25 * 1024 * 1024;

/// Whether the message already shows each attachment where the reader is
/// looking, so a row for it would be a second copy. Only an image the HTML
/// points at by `cid:` counts. A `Content-ID` on its own does not: Apple
/// Mail and Outlook put one on files they mean you to save, and treating
/// that as shown is what made an attached photo vanish from the message it
/// arrived in. Nor does one past [`INLINE_LIMIT`], which the page leaves out.
///
/// Answers for every attachment of `body` at once, in the order of its list,
/// by reading the HTML once however many pictures it holds.
pub fn shown_images(body: &mailrs_domain::MessageBody) -> Vec<bool> {
    let mut shown = vec![false; body.attachments.len()];
    let Some(html) = body.html.as_deref() else {
        return shown;
    };
    let candidates: Vec<(usize, &str)> = body
        .attachments
        .iter()
        .enumerate()
        .filter(|(_, a)| a.mime_type.starts_with("image/") && a.size <= INLINE_LIMIT)
        .filter_map(|(i, a)| Some((i, a.content_id.as_deref()?)))
        .collect();
    let cids: Vec<&str> = candidates.iter().map(|(_, cid)| *cid).collect();
    for ((i, _), named) in candidates.iter().zip(refers_to_cids(html, &cids)) {
        shown[*i] = named;
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inline_image_too_large_to_show_keeps_its_row() {
        let photo = |size| mailrs_domain::Attachment {
            part_id: "2".into(),
            filename: "IMG_1841.jpeg".into(),
            mime_type: "image/jpeg".into(),
            size,
            attachment_id: Some("2".into()),
            content_id: Some("8C755C23@phone".into()),
        };
        let body = mailrs_domain::MessageBody {
            text: Some("\r\n".into()),
            html: Some(r#"<div><img src="cid:8C755C23@phone"></div>"#.into()),
            attachments: vec![photo(INLINE_LIMIT), photo(INLINE_LIMIT + 1)],
            ..Default::default()
        };
        assert_eq!(shown_images(&body), [true, false]);
    }

    #[test]
    fn a_tag_of_a_hundred_thousand_attributes_gives_its_words_at_once() {
        let names =
            |n: usize, with: &str| (0..n).map(|i| format!(" a{i}{with}")).collect::<String>();
        for html in [
            format!("<p{}>hello", names(100_000, "")),
            format!("<p{}>hello", names(100_000, "=\">\"")),
            format!("<p{}>hello", names(100_000, "='x'").replace(' ', "/")),
            format!("</p{}>hello", names(100_000, "=x")),
            format!("</p=\"{}>hello", names(100_000, "")),
            format!("</p ='{}>hello", names(100_000, "")),
            format!(
                "<p x=\"\"{}>hello",
                names(100_000, "=\"\"").replace(' ', "")
            ),
            // What looks like a tag before it takes a quote along.
            format!("<!-- <p a=\" --><p{}>hello", names(100_000, "")),
            format!("<style><p a='</style><p{}>hello", names(100_000, "")),
        ] {
            assert!(crowded(&html), "{}", &html[..40]);
            assert!(crate::effort::too_much(&html));
            assert!(html_to_text(&html).ends_with("hello"), "{}", &html[..40]);
        }
    }

    /// The limit holds only if no tag is counted short, whatever stands
    /// before it, so the parser itself is asked.
    #[test]
    fn no_tag_is_counted_shorter_than_the_parser_reads_it() {
        const BITS: &[&str] = &[
            "<",
            ">",
            "/",
            "=",
            "\"",
            "'",
            " ",
            "\t",
            "\n",
            "\u{c}",
            "\0",
            "a",
            "b ",
            "c=",
            " d",
            "<p",
            "</p",
            "<!--",
            "-->",
            "<style>",
            "</style>",
            "<script>",
            "</script>",
            "<title>",
            "</title>",
            "&amp;",
            "<![CDATA[",
            "é",
            "?",
            "!",
        ];
        let mut dice = 88_172_645_463_325_252u64;
        let mut roll = |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % n as u64) as usize
        };
        let mut over = 0;
        for _ in 0..60_000 {
            let html: String = (0..4 + roll(28)).map(|_| BITS[roll(BITS.len())]).collect();
            let mut most = 0;
            walk(&html, |piece| {
                if let Piece::Tag(tag) = piece {
                    most = most.max(tag.attributes.len());
                }
            });
            if most > 2 {
                over += 1;
                assert!(
                    has_more_attributes_than(2, &html),
                    "{most} attributes: {html:?}"
                );
            }
        }
        assert!(over > 1_000, "{over} inputs had a tag to count");
    }

    #[test]
    fn long_real_mail_is_not_crowded() {
        let row = "<td class=a style='x: y' width=\"10\" title=\"a > b, 5 < 6 and <so on> or c\">1 < 2</td>";
        for html in [
            row.repeat(20_000),
            format!(
                "<img src=\"data:image/png;base64,{}\">",
                "iVB/w0K=".repeat(200_000)
            ),
            format!(
                "<p>{}",
                "words with 'quotes' and \"more\" in them ".repeat(20_000)
            ),
            format!("<style>{}</style>", "a>b{c:\"d\"}\n".repeat(20_000)),
            format!("<!-- {} -->", "<if mso> a b c d e f ".repeat(20_000)),
        ] {
            assert!(!crowded(&html), "{}", &html[..40]);
        }
    }

    #[test]
    fn a_head_that_is_never_closed_ends_at_the_body() {
        assert_eq!(html_to_text("<head><title>x</title><body>Hello"), "Hello");
        assert_eq!(
            html_to_text("<html><head><title>x</title></head><body>Hello"),
            "Hello"
        );
    }

    #[test]
    fn many_ids_are_checked_in_one_pass() {
        let html = r#"<img src="cid:a"><td background="CID:b2"><p>cid:c</p><img src="cid:b">"#;
        assert_eq!(
            refers_to_cids(html, &["a", "b", "b2", "c", "zz"]),
            [true, true, true, false, false]
        );
    }

    #[test]
    fn only_a_tag_refers_to_an_inline_image() {
        assert!(refers_to_cid(r#"<img alt="a > b" src="cid:logo">"#, "logo"));
        assert!(!refers_to_cid(r#"<img src="cid:logo2">"#, "logo"));
        // Words about the image, and markup nobody will render, are not it.
        assert!(!refers_to_cid("<p>see cid:logo above</p>", "logo"));
        assert!(!refers_to_cid(r#"<!-- <img src="cid:logo"> -->"#, "logo"));
    }

    #[test]
    fn the_scheme_of_an_inline_image_reads_in_any_case() {
        assert!(refers_to_cid(r#"<img src="CID:logo">"#, "logo"));
        assert!(refers_to_cid(r#"<td background="Cid:logo">"#, "logo"));
        assert!(!refers_to_cid(r#"<img src="CID:logo2">"#, "logo"));
        // The id itself is the sender's, and keeps its case.
        assert!(!refers_to_cid(r#"<img src="cid:LOGO">"#, "logo"));
    }

    #[test]
    fn gmail_html_turns_into_lines() {
        assert_eq!(
            html_to_text(
                r#"<div dir="ltr">Ann Lee<div>Maple &amp; Finch</div><div><br></div></div>"#
            ),
            "Ann Lee\nMaple & Finch"
        );
        assert_eq!(html_to_text("<p>One</p><p>Two</p>"), "One\n\nTwo");
        assert_eq!(html_to_text("plain"), "plain");
    }

    #[test]
    fn the_cells_of_a_row_stay_apart() {
        assert_eq!(
            html_to_text(
                "<p>Plan</p><table><tr><td>Mon</td><td>12</td><td><b>soup</b></td></tr>\
                 <tr><th>Tue<th>7<th></th><td>fish</td></tr></table><p>Rui</p>"
            ),
            "Plan\n\nMon 12 soup\nTue 7 fish\n\nRui"
        );
        // A cell that holds blocks still has its lines to itself.
        assert_eq!(
            html_to_text("<table><tr><td><div>Ann</div></td><td><p>Lee</p></td></tr></table>"),
            "Ann\n\nLee"
        );
    }

    #[test]
    fn what_a_browser_hides_stays_out_of_the_text() {
        let text = html_to_text(
            "<html><head><title>T</title><style>p{color:red}</style></head><body>\
             <p>Hello&nbsp;there</p><div>Line <b>two</b><br>three</div>\
             <script>if (a<b) x()</script><!-- <p>note</p> --><p>&amp; four</p></body></html>",
        );
        assert_eq!(text, "Hello there\n\nLine two\nthree\n\n& four");
    }

    #[test]
    fn a_greater_than_sign_inside_an_attribute_ends_no_tag() {
        let text = html_to_text(
            r#"<div title="a > b" data-x='c > d'>Hello</div><img alt=">"><p>there</p>"#,
        );
        assert_eq!(text, "Hello\n\nthere");
    }

    #[test]
    fn line_breaks_in_the_source_are_spaces_except_in_pre() {
        assert_eq!(
            html_to_text("<p>one\n   two</p><pre>a\n  b</pre>"),
            "one two\n\na\n  b"
        );
    }

    #[test]
    fn a_tag_gives_its_attributes_decoded() {
        let mut found = Vec::new();
        walk(
            r#"<a href="https://e.com/?a=1&amp;b=2" title='x > y'>go</a>"#,
            |piece| {
                if let Piece::Tag(tag) = piece
                    && !tag.closing
                {
                    found.push(tag.attribute("href").map(String::from));
                    found.push(tag.attribute("title").map(String::from));
                    found.push(tag.attribute("rel").map(String::from));
                }
            },
        );
        assert_eq!(
            found,
            [
                Some("https://e.com/?a=1&b=2".to_string()),
                Some("x > y".to_string()),
                None
            ]
        );
    }
}
