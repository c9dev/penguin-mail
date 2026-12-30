//! What the composer sends: reply and forward drafts, Markdown rendering,
//! and MIME assembly.
//!
//! A draft carries its body twice over. `markdown` is the source every
//! caller writes, from a reply's quote to the assistant's `draft_email`,
//! and it is the `text/plain` part of a message written as Markdown, which
//! is how such a draft reopens. `rich` is set when the writer used rich
//! text: it then decides both parts, HTML from the styled blocks and plain
//! text stripped from the same blocks.

pub mod autosave;
pub mod forwarding;
mod html_signature;
pub mod links;
pub mod outgoing;
pub mod pictures;
pub mod saving;
mod senders;
pub mod signature_marks;
pub mod web_picture;
pub mod writing;

pub use html_signature::{
    HtmlSignature, expand as expand_html_signature, is_html as is_html_signature,
    names_local_file as signature_names_local_file,
};
pub use senders::{Suffixes, reply_addresses, sender_address, sender_for};

use std::sync::Arc;

use mail_builder::MessageBuilder;
use mail_builder::headers::address::Address as MimeAddress;
use mail_builder::headers::content_type::ContentType;
use mail_builder::headers::raw::Raw;
use mail_builder::mime::MimePart;
use mailrs_domain::{AccountId, Address, EpochMillis, MessageBody, MessageMeta};
use mailrs_mime::address::parse_address_list_keeping_invalid;
use mailrs_mime::html::{Piece as HtmlPiece, refers_to_cid, walk as walk_html};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use serde::{Deserialize, Serialize};

use crate::attachcheck::{self, Promise};
use crate::format::full_date;
use crate::protection::Standard;
use crate::richtext::{self, Block, BlockKind, PADDED_CELLS, RichBody};
use mailrs_domain::translate::{fill, gettext};

/// An address reported by Gmail or configured for an SMTP account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendAsAddress {
    pub suffixes: Suffixes,
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Gmail's signature for this address as plain text, empty when it has none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub signature: String,
    /// The address used for a new message in this account.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

/// An address the From row offers: an account's own address, or one of its
/// send-as addresses. The display name and the signature come with it, so
/// picking a row in the composer picks all three.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub suffixes: Suffixes,
    pub account_id: AccountId,
    /// The account this address belongs to, which groups the From row.
    pub account_email: String,
    pub address: Address,
    /// What goes below the message, as Markdown. Empty when there is none.
    pub signature: String,
    /// The account's default, used when nothing else points at an address.
    pub default: bool,
    /// The account makes masked addresses, so the composer offers one.
    pub masks: bool,
}

/// The identity a message goes out as: `identity`, from the masked
/// address made for this message when there is one.
pub fn sender_with_mask(identity: &Identity, masked: Option<&Address>) -> Identity {
    match masked {
        Some(address) => Identity {
            address: address.clone(),
            ..identity.clone()
        },
        None => identity.clone(),
    }
}

/// The address a reply to `original` comes from: whichever of `mine` the
/// message was written to. Someone who wrote to `sales@` expects the answer
/// to come back from `sales@`. `None` when the message reached none of the
/// account's addresses, as happens through a mailing list.
pub fn reply_from<'a>(mine: &'a [Address], original: &MessageMeta) -> Option<&'a Address> {
    original
        .to
        .iter()
        .chain(&original.cc)
        .find_map(|wrote_to| mine.iter().find(|a| same_address(a, wrote_to)))
        .or_else(|| {
            original
                .from
                .as_ref()
                .and_then(|from| mine.iter().find(|a| same_address(a, from)))
        })
}

/// The site a masked address is made for: the first recipient's domain,
/// since a person writes to the site they sign up with. Empty when no
/// recipient is a whole address yet.
pub fn masked_site(to: &[Address]) -> String {
    to.iter()
        .filter(|a| is_address(&a.email))
        .find_map(|a| a.email.rsplit_once('@'))
        .map(|(_, domain)| domain.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The masked address a saved draft or a reply goes out from, so opening
/// it does not put the account's own address back in its place: the
/// draft's sender, when the chosen identity's account makes masked
/// addresses, the sender is none of the addresses the From row lists, and
/// `masked`, the account's own list, does not say it is someone else's.
/// `masked` is `None` before the account has listed its masked addresses.
pub fn kept_mask(
    identities: &[Identity],
    chosen: &Identity,
    from: &Address,
    masked: Option<bool>,
) -> Option<Address> {
    let listed = identities.iter().any(|i| {
        i.address.email.eq_ignore_ascii_case(&from.email)
            || i.suffixes.suffix(&i.address.email, &from.email).is_some()
    });
    (chosen.masks && is_address(&from.email) && !listed && masked != Some(false))
        .then(|| from.clone())
}

/// Which row the From dropdown starts on. The draft's own address wins,
/// since a reply already carries the address it was written to; then the
/// address this account last sent from; then Gmail's default.
pub fn opening_identity(
    identities: &[Identity],
    account_id: AccountId,
    from: &Address,
    last_used: Option<&str>,
) -> Option<usize> {
    let find = |email: &str| {
        identities
            .iter()
            .position(|i| i.account_id == account_id && i.address.email.eq_ignore_ascii_case(email))
    };
    find(&from.email)
        .or_else(|| {
            identities
                .iter()
                .enumerate()
                .filter(|(_, i)| {
                    i.account_id == account_id
                        && i.suffixes.suffix(&i.address.email, &from.email).is_some()
                })
                .max_by_key(|(_, i)| i.address.email.len())
                .map(|(at, _)| at)
        })
        .or_else(|| last_used.and_then(find))
        .or_else(|| {
            identities
                .iter()
                .position(|i| i.account_id == account_id && i.default)
        })
        .or_else(|| identities.iter().position(|i| i.account_id == account_id))
}

/// An attachment's bytes as base64 while a draft waits in the outbox.
/// JSON has no bytes of its own, and a list of numbers runs to four times
/// the size.
mod attachment_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::FileBytes;

    pub fn serialize<S: Serializer>(data: &FileBytes, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&STANDARD.encode(&data[..]))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<FileBytes, D::Error> {
        let text = String::deserialize(input)?;
        STANDARD
            .decode(text)
            .map(FileBytes::from)
            .map_err(serde::de::Error::custom)
    }
}

/// A file's bytes, shared rather than copied as the draft goes from the
/// composer to the builder, Undo Send and the outbox. A 25 MB file was
/// held three times over while it was sent.
///
/// Whatever read the file keeps holding it: a `Vec`, or the buffer the
/// toolkit's file reader gave, which [`FileBytes::holding`] takes without
/// a copy.
#[derive(Clone)]
pub struct FileBytes(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl FileBytes {
    /// The bytes `held` gives, kept alive as long as a draft names them.
    pub fn holding(held: impl AsRef<[u8]> + Send + Sync + 'static) -> FileBytes {
        FileBytes(Arc::new(held))
    }
}

impl std::ops::Deref for FileBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

impl PartialEq for FileBytes {
    fn eq(&self, other: &FileBytes) -> bool {
        **self == **other
    }
}

impl Eq for FileBytes {}

impl From<Vec<u8>> for FileBytes {
    fn from(data: Vec<u8>) -> Self {
        FileBytes::holding(data)
    }
}

impl std::fmt::Debug for FileBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub mime_type: String,
    #[serde(with = "attachment_bytes")]
    pub data: FileBytes,
    /// Set for images shown in the text, which refers to them as `cid:`.
    pub content_id: Option<String>,
}

/// A Markdown prefix the toolbar adds to or removes from whole lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinePrefix {
    Bullet,
    Numbered,
    Quote,
}

impl LinePrefix {
    /// The prefix on this line, if it has one of this kind.
    fn strip(self, line: &str) -> Option<&str> {
        match self {
            LinePrefix::Bullet => line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")),
            LinePrefix::Quote => line.strip_prefix("> ").or_else(|| line.strip_prefix('>')),
            LinePrefix::Numbered => {
                let digits = line.chars().take_while(char::is_ascii_digit).count();
                (digits > 0)
                    .then(|| line[digits..].strip_prefix(". "))
                    .flatten()
            }
        }
    }
}

/// Adds `prefix` to every non-blank line of `text`, or removes it when all
/// of them already have it. Numbered lists count from 1. A quote mark comes
/// off one level at a time, and a line already quoted keeps its depth when
/// the others are quoted.
pub fn toggle_prefix(text: &str, prefix: LinePrefix) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let filled = || lines.iter().filter(|l| !l.trim().is_empty());
    let all_have = filled().count() > 0 && filled().all(|l| prefix.strip(l).is_some());
    let mut number = 0;
    lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_string();
            }
            if all_have {
                return prefix.strip(line).unwrap_or(line).to_string();
            }
            if prefix == LinePrefix::Quote && prefix.strip(line).is_some() {
                return line.to_string();
            }
            let bare = [LinePrefix::Bullet, LinePrefix::Numbered]
                .iter()
                .find_map(|p| p.strip(line))
                .filter(|_| prefix != LinePrefix::Quote)
                .unwrap_or(line);
            number += 1;
            match prefix {
                LinePrefix::Bullet => format!("- {bare}"),
                LinePrefix::Numbered => format!("{number}. {bare}"),
                LinePrefix::Quote => format!("> {bare}"),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The message a forward carries, kept as it arrived.
///
/// A forwarded newsletter read as plain text and written back out as
/// Markdown is no longer the message anyone sent: its tables collapse, its
/// links come apart, and every line runs into the next. So the original
/// travels beside the writer's own words rather than through them, and
/// `build_mime` puts it back whole under the header block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forwarded {
    pub from: String,
    pub date: String,
    pub subject: String,
    pub to: String,
    pub cc: String,
    /// The original's HTML as it arrived, or None when it had only text.
    pub html: Option<String>,
    /// The original as plain text, for the `text/plain` part.
    pub text: String,
    /// Set when `html` and `text` already carry the header block, because
    /// they came back out of a draft this composer saved.
    pub whole: bool,
}

/// The marker around a forwarded message in a saved draft, so reopening
/// one lifts the original back out instead of reading it as prose.
const FORWARD_MARK: &str = "mailrs-forwarded";

impl Forwarded {
    /// The header block above the original, as the writer reads it.
    fn header_lines(&self) -> Vec<(&'static str, &str)> {
        let mut lines = vec![("From", self.from.as_str())];
        // A message with no Date header gets no Date line.
        if !self.date.is_empty() {
            lines.push(("Date", self.date.as_str()));
        }
        lines.push(("Subject", self.subject.as_str()));
        lines.push(("To", self.to.as_str()));
        if !self.cc.is_empty() {
            lines.push(("Cc", self.cc.as_str()));
        }
        lines
    }

    /// The whole forwarded part as plain text.
    pub fn to_plain(&self) -> String {
        if self.whole {
            return self.text.clone();
        }
        let mut out = String::from("\n\n---------- Forwarded message ----------\n");
        for (name, value) in self.header_lines() {
            out.push_str(&format!("{name}: {value}\n"));
        }
        out.push('\n');
        out.push_str(self.text.trim_end());
        out
    }

    /// The whole forwarded part as HTML, with the original untouched
    /// inside it.
    pub fn to_html(&self) -> String {
        if self.whole {
            return self.html.clone().unwrap_or_default();
        }
        let mut out = format!(
            "<div class=\"{FORWARD_MARK}\"><br><div style=\"border-top:1px solid #d4d4d4;padding-top:12px\">\
             <div style=\"color:#5f6368;font-size:13px;margin-bottom:12px\">---------- Forwarded message ----------<br>"
        );
        for (name, value) in self.header_lines() {
            out.push_str(&format!(
                "<b>{}:</b> {}<br>",
                richtext::escape(name),
                richtext::escape(value)
            ));
        }
        out.push_str("</div>");
        match self.html.as_deref().filter(|h| !h.trim().is_empty()) {
            Some(html) => out.push_str(html),
            None => out.push_str(&markdown_to_html(&plain_as_markdown(&self.text))),
        }
        out.push_str("</div></div>");
        out
    }
}

/// The forwarded original as the composer shows it under the editor:
/// read-only and as it will go out, its pictures drawn from the draft's
/// `parts`.
pub fn forwarded_page(forwarded: &Forwarded, parts: &[OutgoingAttachment], dark: bool) -> String {
    preview_page(
        &gettext("Forwarded Message"),
        &forwarded_body(forwarded, parts),
        dark,
    )
}

/// What [`forwarded_page`] shows, for a page that draws it itself.
pub fn forwarded_body(forwarded: &Forwarded, parts: &[OutgoingAttachment]) -> String {
    with_parts_as_data(forwarded.to_html(), parts)
}

/// The line over the files a message carries: how many and how big
/// together, "2 attachments  ·  1.4 MB". None for no files.
pub fn files_line(sizes: &[i64]) -> Option<String> {
    if sizes.is_empty() {
        return None;
    }
    let count = sizes.len();
    let files = mailrs_domain::translate::fill_plural(
        "{count} attachment",
        "{count} attachments",
        count,
        &[("count", &count.to_string())],
    );
    let total = sizes
        .iter()
        .fold(0_i64, |sum, size| sum.saturating_add(*size));
    let size = crate::format::human_size(total);
    Some(fill(
        &gettext("{files}  ·  {size}"),
        &[("files", &files), ("size", &size)],
    ))
}

/// What the composer says once the writer took the quote out.
pub fn quote_removed_line() -> String {
    gettext("Quoted text removed")
}

/// The lines of a reply's quote that Remove Quoted Text takes out: the
/// last run of quoted lines, the line that introduces it when it ends in a
/// colon ("On 21 Dec, Ana wrote:", in any language), and the blank lines
/// around them that would be left over. `lines` gives each line's quote
/// depth and its words. None when no line is quoted.
pub fn quoted_part(lines: &[(u8, &str)]) -> Option<std::ops::Range<usize>> {
    let blank = |i: usize| lines[i].0 == 0 && lines[i].1.trim().is_empty();
    let last = lines.iter().rposition(|(depth, _)| *depth > 0)?;
    // A quote's paragraphs may stand apart by blank lines of their own.
    let mut first = last;
    loop {
        let mut above = first;
        while above > 0 && blank(above - 1) {
            above -= 1;
        }
        match above > 0 && lines[above - 1].0 > 0 {
            true => first = above - 1,
            false => break,
        }
    }
    let mut above = first;
    while above > 0 && blank(above - 1) {
        above -= 1;
    }
    if above > 0 && lines[above - 1].0 == 0 && lines[above - 1].1.trim_end().ends_with(':') {
        first = above - 1;
        while first > 0 && blank(first - 1) {
            first -= 1;
        }
    }
    let mut end = last + 1;
    // Blank lines after the quote go too, when nothing follows them.
    if (end..lines.len()).all(blank) {
        end = lines.len();
    }
    Some(first..end)
}

/// [`quoted_part`] for a body written as Markdown, by its lines split at
/// each newline: a line's depth is how many `>` start it.
pub fn quoted_markdown_part(markdown: &str) -> Option<std::ops::Range<usize>> {
    let lines: Vec<(u8, &str)> = markdown
        .split('\n')
        .map(|line| {
            let depth = line
                .trim_start()
                .chars()
                .take_while(|c| *c == '>' || *c == ' ')
                .filter(|c| *c == '>')
                .count();
            (u8::try_from(depth).unwrap_or(u8::MAX), line)
        })
        .collect();
    quoted_part(&lines)
}

/// What the composer says once the writer took the forwarded original out.
pub fn forward_removed_line() -> String {
    gettext("Forwarded message removed")
}

/// `body` as the page the composer's Preview and its forwarded message
/// show, drawn dark when `dark`. A forwarded message is mail from outside,
/// so the body goes through the reader's cleaner and the page refuses
/// every remote load, as the conversation view does before the reader
/// allows remote images. Inline pictures must already be `data:` images.
/// `title` is the name a screen reader gives the page.
pub fn preview_page(title: &str, body: &str, dark: bool) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'none'; form-action 'none'; \
         style-src 'unsafe-inline'; img-src data:; font-src data:\">\
         <title>{}</title><style>body{{margin:24px;{}}}</style></head><body>{}</body></html>",
        richtext::escape(title),
        if dark {
            "background:#1e1e1e;filter:invert(0.92) hue-rotate(180deg)"
        } else {
            "background:#fff"
        },
        crate::sanitize::sanitize_html(body, None)
    )
}

/// Splits a saved draft's HTML at the forwarded message, if it holds one.
/// Returns what the writer wrote and the forwarded block as it stands.
fn split_forwarded_html(html: &str) -> (String, Option<String>) {
    match forward_starts_at(html) {
        Some(at) => (html[..at].to_string(), Some(html[at..].to_string())),
        None => (html.to_string(), None),
    }
}

/// Where the tag that opens the forwarded block starts: the first start
/// tag whose class names [`FORWARD_MARK`]. The forwarded block has to come
/// back byte for byte, so this goes by [`start_tags`].
fn forward_starts_at(html: &str) -> Option<usize> {
    start_tags(html)
        .find(|tag| {
            let tag = &html[tag.clone()];
            tag.contains(FORWARD_MARK) && has_class(tag, FORWARD_MARK)
        })
        .map(|tag| tag.start)
}

/// Where each start tag in `html` sits, in order.
///
/// The tokenizer gives no offsets in `html`, so this reads the tags itself,
/// stepping over quoted attribute values, comments and the text inside
/// scripts, styles, text areas and the other elements the tokenizer reads
/// as text. A `<` or `>` inside any of them cannot move a tag, and a tag's
/// name in the text is not taken for the tag. It follows the tokenizer in
/// the common cases only, so read what a tag says with the tokenizer, from
/// the slice this gives.
fn start_tags(html: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = next_start_tag(html, at)?;
        let end = start + tag_length(&html[start..]);
        at = end;
        let name = html[start + 1..end]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if mailrs_mime::html::holds_text(&name) {
            let close = format!("</{name}");
            at = html[at..]
                .to_ascii_lowercase()
                .find(&close)
                .map_or(html.len(), |found| at + found);
        }
        Some(start..end)
    })
}

/// Where the next start tag from `at` on begins, past any comment.
fn next_start_tag(html: &str, mut at: usize) -> Option<usize> {
    while let Some(offset) = html[at..].find('<') {
        let start = at + offset;
        let rest = &html[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            at = start + 4 + comment.find("-->").map_or(comment.len(), |end| end + 3);
            continue;
        }
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            at = start + 1;
            continue;
        }
        return Some(start);
    }
    None
}

/// How long the tag at the start of `rest` is, up to and including the
/// `>` that closes it outside any quotes.
fn tag_length(rest: &str) -> usize {
    let mut quote: Option<char> = None;
    for (index, character) in rest.char_indices().skip(1) {
        match (quote, character) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(character),
            (None, '>') => return index + 1,
            (None, _) => {}
        }
    }
    rest.len()
}

/// Whether the one tag in `tag` has `class` among its classes.
fn has_class(tag: &str, class: &str) -> bool {
    let mut found = false;
    mailrs_mime::html::walk(tag, |piece| {
        if let mailrs_mime::html::Piece::Tag(tag) = piece
            && let Some(classes) = tag.attribute("class")
        {
            found |= classes.split_whitespace().any(|c| c == class);
        }
    });
    found
}

/// The same for the text part, which marks the forward with the line
/// every mail client writes there. The line counts only as a line of its
/// own: a reply to a forwarded message quotes it behind a `> `.
fn split_forwarded_text(text: &str) -> (String, Option<String>) {
    const MARK: &str = "---------- Forwarded message ----------";
    let at = text
        .match_indices(MARK)
        .map(|(at, _)| at)
        .find(|&at| at == 0 || text[..at].ends_with('\n'));
    match at {
        Some(at) => (
            text[..at].trim_end().to_string(),
            Some(text[at..].to_string()),
        ),
        None => (text.to_string(), None),
    }
}

/// One field out of a forwarded message's header block: the lines between
/// the marker and the first blank line.
fn header_of(text: &str, name: &str) -> String {
    let prefix = format!("{name}: ");
    text.lines()
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or("")
        .trim()
        .to_string()
}

/// A file of the message a forward carries, with the bytes fetched for it.
/// An image the forwarded HTML shows keeps its id, so the `cid:` in that
/// HTML still finds it. One the HTML never names travels as a file, which
/// is how it arrived.
pub fn forwarded_file(
    found: mailrs_domain::Attachment,
    data: Vec<u8>,
    forwarded_html: Option<&str>,
) -> OutgoingAttachment {
    OutgoingAttachment {
        content_id: found
            .content_id
            .filter(|cid| forwarded_html.is_some_and(|html| refers_to_cid(html, cid))),
        filename: found.filename,
        mime_type: found.mime_type,
        data: data.into(),
    }
}

/// Plain text ready to render as Markdown: every character that Markdown
/// reads as syntax is escaped, so a line of dashes stays a line of dashes
/// and `*` keeps its asterisks.
fn plain_as_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for line in text.replace("\r\n", "\n").lines() {
        for ch in line.chars() {
            if matches!(
                ch,
                '\\' | '`'
                    | '*'
                    | '_'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | '('
                    | ')'
                    | '#'
                    | '+'
                    | '-'
                    | '.'
                    | '!'
                    | '>'
                    | '|'
                    | '~'
                    | '='
            ) {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub account_id: AccountId,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// Recipients the others cannot see.
    pub bcc: Vec<Address>,
    pub subject: String,
    pub markdown: String,
    /// The body as the writer styled it, when the composer is in rich text.
    /// It decides what goes out; `markdown` is then the same body written
    /// as Markdown.
    pub rich: Option<RichBody>,
    /// `Message-ID` of the message this replies to, with angle brackets.
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub thread_id: Option<String>,
    pub attachments: Vec<OutgoingAttachment>,
    /// The message this draft forwards, when it forwards one.
    pub forwarded: Option<Box<Forwarded>>,
    /// The attribution line and the quote a reply carries, as Markdown,
    /// while they stay folded out of the editor. They go out under the
    /// writer's words all the same. `None` once the writer unfolds them,
    /// which puts them in `markdown`, or drops them.
    #[serde(default)]
    pub quoted: Option<String>,
    /// The address and the sender's name when a reply goes to a `Reply-To`
    /// address on another domain than the sender's, so the composer can
    /// say so under the recipients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirected: Option<(String, String)>,
    /// The Gmail draft this composer saves into.
    pub draft_id: Option<String>,
    /// When a scheduled draft is due to go out.
    pub send_at: Option<EpochMillis>,
    /// Sign the message with the sender's key on the way out.
    pub sign: bool,
    /// Encrypt it to every recipient. With `sign`, the signature goes
    /// inside the encryption, which is the only place it means anything.
    pub encrypt: bool,
    /// Which standard signs or encrypts it. The composer chooses, since it
    /// is the one that asked both engines what they hold; a draft that is
    /// neither signed nor encrypted never uses this.
    pub standard: Standard,
    /// Ask the recipients' mail programs for a read receipt. Off unless
    /// the writer turns it on for this message.
    #[serde(default)]
    pub receipt: bool,
    /// The HTML signature that goes out in place of its text, while the
    /// writer leaves that text as the composer put it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_signature: Option<HtmlSignature>,
    /// Send the body as plain text only, with no HTML part.
    #[serde(default)]
    pub plain_only: bool,
    /// Keep the `-- ` line above the signature. It tells the composer how
    /// to find the signature again, and is set when the draft is made.
    #[serde(default = "yes")]
    pub signature_separator: bool,
}

fn yes() -> bool {
    true
}

/// The line under the recipients of a reply that goes to the address the
/// sender asked for, [`Draft::redirected`], while that address is still
/// among them.
pub fn redirect_line<'a>(
    redirected: Option<&(String, String)>,
    recipients: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let (address, sender) = redirected?;
    recipients
        .into_iter()
        .any(|to| to.eq_ignore_ascii_case(address))
        .then(|| {
            fill(
                &gettext("Replies to this message go to {address}, not to {sender}."),
                &[("address", address), ("sender", sender)],
            )
        })
}

/// When the composer hands a message over for sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendWhen {
    /// After the undo delay.
    Now,
    /// At this time, from a Gmail draft.
    At(EpochMillis),
}

impl Draft {
    pub fn new(account_id: AccountId, from: Address) -> Self {
        Draft {
            account_id,
            from,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: String::new(),
            markdown: String::new(),
            rich: None,
            in_reply_to: None,
            references: vec![],
            thread_id: None,
            attachments: vec![],
            forwarded: None,
            quoted: None,
            redirected: None,
            draft_id: None,
            send_at: None,
            sign: false,
            encrypt: false,
            standard: Standard::default(),
            receipt: false,
            html_signature: None,
            plain_only: false,
            signature_separator: true,
        }
    }

    /// Changes the outgoing account without moving the source conversation.
    pub fn use_account(&mut self, account_id: AccountId, from: Address) {
        if self.account_id != account_id {
            self.thread_id = None;
            self.draft_id = None;
        }
        self.account_id = account_id;
        self.from = from;
    }

    /// Why this draft cannot be sent yet, if anything stops it.
    pub fn problem(&self) -> Option<String> {
        if self.to.is_empty() && self.cc.is_empty() && self.bcc.is_empty() {
            return Some(gettext("Add at least one recipient."));
        }
        self.to
            .iter()
            .chain(&self.cc)
            .chain(&self.bcc)
            .find(|a| !is_address(&a.email))
            .map(|a| {
                fill(
                    &gettext("“{address}” is not an email address."),
                    &[("address", &a.email)],
                )
            })
    }

    /// Takes the body of a message this composer reopens: the Markdown
    /// source from the text part, and the styled blocks from the HTML
    /// part, so a draft written in rich text comes back as it was
    /// written, wherever it was written.
    ///
    /// A forwarded message comes back whole. Reading it as prose and
    /// writing it out again is what breaks a forwarded newsletter, and a
    /// saved draft is a round trip like any other.
    ///
    /// A quote saved folded comes back folded: the HTML says where it
    /// starts with [`QUOTE_MARK`], and the text part gives it back as the
    /// Markdown it was.
    pub fn take_body(&mut self, body: &MessageBody) {
        let (html, forwarded_html) = match body.html.as_deref() {
            Some(html) => {
                let (mine, theirs) = split_forwarded_html(html);
                (Some(mine), theirs)
            }
            None => (None, None),
        };
        // A body with HTML and no element of the forward's class holds no
        // forward, whatever its text says: the text part of a reply carries
        // the forwarded message's marker inside its quote.
        let (text, forwarded_text) = match (body.html.is_some(), &forwarded_html) {
            (true, None) => (body_text(body), None),
            _ => split_forwarded_text(&body_text(body)),
        };
        let folded = html.as_deref().and_then(|html| html.find(QUOTE_MARK));
        let quote_at = folded.and_then(|_| trailing_quote_at(&text));
        let (text, html) = match (quote_at, folded, html) {
            (Some(at), Some(mark), Some(html)) => {
                self.quoted = Some(requote(text[at..].trim_end()));
                (
                    text[..at].trim_end_matches('\n').to_string(),
                    Some(html[..mark].to_string()),
                )
            }
            (_, _, html) => {
                self.quoted = None;
                (text, html)
            }
        };
        self.markdown = text;
        self.rich = html
            .filter(|html| !html.trim().is_empty())
            .map(|html| RichBody::from_html(html.as_str()))
            .filter(|rich| !rich.is_empty());
        self.forwarded = match (forwarded_html, forwarded_text) {
            (None, None) => None,
            (html, text) => {
                let text = text.unwrap_or_default();
                Some(Box::new(Forwarded {
                    from: header_of(&text, "From"),
                    date: header_of(&text, "Date"),
                    subject: header_of(&text, "Subject"),
                    to: header_of(&text, "To"),
                    cc: header_of(&text, "Cc"),
                    html,
                    text,
                    whole: true,
                }))
            }
        };
    }

    /// Whether the message still shows the inline image `cid`, in what the
    /// writer wrote or in the message being forwarded.
    pub fn shows_image(&self, cid: &str) -> bool {
        let needle = format!("cid:{cid}");
        let written = match &self.rich {
            Some(rich) => rich
                .blocks
                .iter()
                .flat_map(|b| &b.spans)
                .any(|s| s.image.as_deref() == Some(needle.as_str())),
            None => self.markdown.contains(&needle),
        };
        written
            || self
                .forwarded
                .as_ref()
                .and_then(|f| f.html.as_deref())
                .is_some_and(|html| refers_to_cid(html, cid))
    }
}

/// The history a folded draft puts in the editor when the writer unfolds
/// it, in both of the editor's forms.
#[derive(Debug, Clone, PartialEq)]
pub struct Unfolding {
    pub markdown: String,
    pub rich: RichBody,
}

impl Draft {
    /// Fills in what a `mailto:` link names.
    pub fn take_mailto(&mut self, mailto: Mailto) {
        self.to = parse_recipients(&mailto.to);
        self.cc = parse_recipients(&mailto.cc);
        self.bcc = parse_recipients(&mailto.bcc);
        self.markdown = mailto.markdown();
        self.subject = mailto.subject;
    }

    /// Starts the body with `words`, which a message action's program
    /// wrote, and leaves the cursor's line under them.
    pub fn begin_with(&mut self, words: &str) {
        self.markdown = format!("{words}\n\n");
    }

    /// Puts the folded quote into the body under the writer's words, and
    /// gives back what went in. From here on
    /// the history is part of the body and the writer can trim it. `None`
    /// when nothing was folded.
    ///
    /// The composer does this in two halves, since its editor holds the
    /// body: [`Draft::take_history`], then `Editor::append_history`, which
    /// its own check holds to the same result.
    #[cfg(test)]
    pub fn unfold(&mut self) -> Option<Unfolding> {
        let history = self.take_history()?;
        self.markdown = unfolded_markdown(&self.markdown, &history.markdown);
        self.rich = self
            .rich
            .as_ref()
            .map(|rich| unfolded_rich(rich, &history.rich));
        Some(history)
    }

    /// Takes the folded quote out of the draft in the form the editor adds
    /// under the writer's words. The composer calls this when the writer
    /// unfolds it, since its editor holds the body rather than the draft.
    ///
    /// A forwarded message stays where it is. Written into the editor it
    /// would come back out as prose, which is what breaks a forwarded
    /// newsletter, so the composer shows it beside the editor instead.
    pub fn take_history(&mut self) -> Option<Unfolding> {
        let quoted = self.quoted.take()?;
        Some(Unfolding {
            rich: RichBody::from_markdown(&quoted),
            markdown: quoted,
        })
    }
}

/// The writer's words with `history` under them after a blank line, the
/// way a reply opened before its quote folded. Words that are only blank
/// lines leave two above the history, to write on.
pub fn unfolded_markdown(typed: &str, history: &str) -> String {
    format!("{}\n\n{history}", typed.trim_end())
}

/// The same for a styled body: the writer's blocks without the blank ones
/// that end them, one blank block, and the history's blocks.
pub fn unfolded_rich(typed: &RichBody, history: &RichBody) -> RichBody {
    let mut blocks = typed.blocks.clone();
    while blocks.last().is_some_and(Block::is_blank) {
        blocks.pop();
    }
    if blocks.is_empty() {
        blocks.push(Block::default());
    }
    blocks.push(Block::default());
    blocks.extend(history.blocks.iter().cloned());
    RichBody { blocks }
}

/// Where a folded quote starts in a saved draft's HTML. A comment shows
/// nothing in any mail client, so a draft Gmail sends at a Send Later hour
/// reads the same as one sent from here, and Gmail's Drafts shows the
/// whole reply. Only [`build_saved_draft`] writes it.
const QUOTE_MARK: &str = "<!-- mailrs-quoted -->";

/// Where the quote that ends `text` starts, counting its "On Monday, Ann
/// wrote:" line: the quoted lines at the very end and the attribution line
/// above them. A quote the writer put higher up is not it. `None` when
/// the text does not end in one.
fn trailing_quote_at(text: &str) -> Option<usize> {
    let tail = attribution_tail();
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line.trim()));
        at += line.len();
    }
    let mut quoted = false;
    for (at, line) in lines.into_iter().rev() {
        if line.is_empty() {
            continue;
        }
        if line.starts_with('>') {
            quoted = true;
            continue;
        }
        return (quoted && line.ends_with(&tail)).then_some(at);
    }
    None
}

/// What the composer does next with a message the writer asked to send.
/// [`gate`] decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// It cannot go, and this says why.
    Refuse(String),
    /// The writer meant it to go out encrypted and it cannot be: ask
    /// before it goes out readable.
    ConfirmReadable,
    /// It promises a file it does not carry: ask before it goes without.
    ConfirmNoFile(Promise),
    /// Nothing stands in the way.
    Send,
}

/// What the gate needs to know beyond the draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asking {
    /// The writer means the message to go out encrypted, whether or not
    /// Encrypt is still on. Send Readable clears it.
    pub secret: bool,
    /// A promised file is worth asking about: the preference is on, and
    /// Send Anyway has not already answered for this message.
    pub attachments: bool,
}

/// The next thing between `draft` and sending it.
///
/// The order is the one a person wants to hear it in. What stops the
/// message outright comes first, since no answer to a question fixes a
/// missing recipient. Encryption comes before the attachment, because a
/// message about to go out readable matters more than a forgotten file,
/// and the file question only makes sense about a message that will go.
/// The composer asks, records the answer in `asking`, and calls this
/// again until it says [`Gate::Send`] or the writer stops.
pub fn gate(draft: &Draft, when: SendWhen, now: EpochMillis, asking: Asking) -> Gate {
    if let Some(problem) = draft.problem() {
        return Gate::Refuse(problem);
    }
    if let SendWhen::At(at) = when
        && at <= now
    {
        return Gate::Refuse(gettext("Choose a time in the future"));
    }
    if asking.secret && !draft.encrypt {
        return Gate::ConfirmReadable;
    }
    if asking.attachments
        && let Some(promise) = unkept_promise(draft)
    {
        return Gate::ConfirmNoFile(promise);
    }
    Gate::Send
}

/// The file `draft` promises and does not carry. An image pasted into the
/// text keeps a promise of something to look at, since it arrives with
/// the message either way, but not a promise of a file: only an
/// attachment comes out of the reader's mail as one.
fn unkept_promise(draft: &Draft) -> Option<Promise> {
    let promise = attachcheck::promised(&draft.subject, &draft.markdown)?;
    let files = draft.attachments.iter().any(|a| a.content_id.is_none());
    let images = draft.attachments.iter().any(|a| a.content_id.is_some());
    let kept = files || (images && !promise.names_a_file);
    (!kept).then_some(promise)
}

/// A question the send gate puts to the writer, in words: the title, the
/// line under it, the answer that keeps the message here and the one that
/// lets it go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub detail: String,
    /// What to press to stay and fix it.
    pub safe: String,
    /// What to press to send all the same.
    pub go: String,
}

/// The question about a message that promises a file and carries none.
pub fn missing_file_question(promise: &Promise) -> Question {
    Question {
        title: gettext("Attachment Missing?"),
        detail: fill(
            &gettext("The message says “{sentence}” and carries no file."),
            &[("sentence", &promise.sentence)],
        ),
        safe: gettext("Add Attachment"),
        go: gettext("Send Anyway"),
    }
}

/// The question about a message the writer meant to encrypt that cannot
/// be: `reason` is what is in the way.
pub fn readable_question(reason: &str) -> Question {
    Question {
        title: gettext("Send Without Encryption?"),
        detail: fill(
            &gettext("This message was to go out encrypted, and it cannot be. {reason}"),
            &[("reason", reason)],
        ),
        safe: gettext("Cancel"),
        go: gettext("Send Readable"),
    }
}

/// Whether this reads as an address the message can go to.
pub fn is_address(email: &str) -> bool {
    let mut parts = email.splitn(2, '@');
    let (local, domain) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !email.contains(char::is_whitespace)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyKind {
    Reply,
    ReplyAll,
    Forward,
}

/// A draft that answers or forwards `original`. `mine` lists every address
/// the account sends as, preferred first: the reply comes from whichever one
/// the original was written to, and none of them lands in To or Cc.
/// `thread` is the whole conversation, oldest first. `original_text` and
/// `original_html` are the original's body; a forward carries the HTML
/// through unchanged, so what goes out is the message that arrived.
/// `reply_to` is the original's `Reply-To` header: a reply goes to the
/// addresses in it that are usable and not the person's own, and to the
/// sender when none is.
#[allow(clippy::too_many_arguments)]
pub fn respond(
    kind: ReplyKind,
    account_id: AccountId,
    mine: &[Address],
    original: &MessageMeta,
    original_text: &str,
    original_html: Option<&str>,
    thread: &[MessageMeta],
    reply_to: &[Address],
) -> Draft {
    let blank = Address {
        name: None,
        email: String::new(),
    };
    let me = reply_from(mine, original)
        .or_else(|| mine.first())
        .unwrap_or(&blank);
    let mut draft = Draft::new(account_id, me.clone());
    let sender = original.from.clone().unwrap_or_else(|| Address {
        name: None,
        email: String::new(),
    });
    match kind {
        ReplyKind::Reply | ReplyKind::ReplyAll => {
            let from_me = mine.iter().any(|a| same_address(&sender, a));
            let asked: Vec<Address> = reply_to
                .iter()
                .filter(|a| is_address(&a.email) && !mine.iter().any(|m| same_address(a, m)))
                .cloned()
                .collect();
            let mut to: Vec<Address> = if from_me {
                original.to.clone()
            } else if asked.is_empty() {
                vec![sender.clone()]
            } else {
                draft.redirected = asked
                    .iter()
                    .find(|a| domain_of(&a.email) != domain_of(&sender.email))
                    .map(|a| (a.email.clone(), sender.display().to_string()));
                asked
            };
            let mut cc = Vec::new();
            if kind == ReplyKind::ReplyAll {
                to.extend(original.to.iter().cloned());
                cc.extend(original.cc.iter().cloned());
            }
            let ours: Vec<&Address> = mine.iter().collect();
            draft.to = dedupe(to, &ours);
            let taken: Vec<&Address> = draft.to.iter().chain(ours.iter().copied()).collect();
            draft.cc = dedupe(cc, &taken);
            draft.subject = prefixed("Re: ", &original.subject, &["re:"]);
            // Two blank lines to write on, and the quote folded under them.
            draft.markdown = "\n\n".into();
            let date = full_date(original.date);
            let attributed = match date.is_empty() {
                // A message with no Date header is quoted without one.
                true => fill(&undated_attribution(), &[("sender", sender.display())]),
                false => fill(
                    &attribution(),
                    &[("date", &date), ("sender", sender.display())],
                ),
            };
            draft.quoted = Some(format!("{attributed}\n{}", quote(original_text)));
            draft.in_reply_to = original.rfc822_msgid.clone();
            draft.references = references(original, thread);
            // A loose message's thread id is the app's own, which no server
            // accepts; the reply starts a thread of its own and still
            // answers the original by its Message-ID.
            draft.thread_id = (crate::loose::loose_id(&original.thread_id).is_none())
                .then(|| original.thread_id.clone());
        }
        ReplyKind::Forward => {
            draft.subject = prefixed("Fwd: ", &original.subject, &["fwd:", "fw:"]);
            draft.forwarded = Some(Box::new(Forwarded {
                from: format_recipients(std::slice::from_ref(&sender)),
                date: full_date(original.date),
                subject: original.subject.clone(),
                to: format_recipients(&original.to),
                cc: format_recipients(&original.cc),
                html: original_html
                    .filter(|h| !h.trim().is_empty())
                    .map(str::to_string),
                text: original_text.trim_end().to_string(),
                whole: false,
            }));
        }
    }
    draft
}

/// The part of an address after its last `@`, in lower case.
fn domain_of(email: &str) -> String {
    email
        .rsplit_once('@')
        .map_or(String::new(), |(_, domain)| domain.to_ascii_lowercase())
}

fn same_address(a: &Address, b: &Address) -> bool {
    a.email.eq_ignore_ascii_case(&b.email)
}

/// Keeps the first occurrence of each address and drops any in `exclude`.
fn dedupe(list: Vec<Address>, exclude: &[&Address]) -> Vec<Address> {
    let mut out: Vec<Address> = Vec::new();
    for address in list {
        if address.email.is_empty()
            || exclude.iter().any(|e| same_address(e, &address))
            || out.iter().any(|o| same_address(o, &address))
        {
            continue;
        }
        out.push(address);
    }
    out
}

fn prefixed(prefix: &str, subject: &str, existing: &[&str]) -> String {
    let lower = subject.trim_start().to_lowercase();
    if existing.iter().any(|p| lower.starts_with(p)) {
        subject.trim().to_string()
    } else {
        format!("{prefix}{}", subject.trim())
    }
}

/// What the app reads beyond plain CommonMark.
const MARKDOWN: Options = Options::ENABLE_TABLES.union(Options::ENABLE_STRIKETHROUGH);

/// `text` as a Markdown quote that reads back as the same words. What a
/// line says is escaped, so `5*3` and `2. Mahnung` stay as written; the
/// marks it opens with stay Markdown, so an earlier quote's `>` lines are
/// quoted again as a level deeper and a `- ` item stays an item.
fn quote(text: &str) -> String {
    let lines = text.trim_end().lines().map(|line| {
        let (escaped, raw) = marked_up(line);
        (
            format!("> {escaped}").trim_end_matches(' ').to_string(),
            format!("> {raw}"),
        )
    });
    code_as_written(lines.collect())
}

/// One line of a quote as Markdown: its leading `>` marks, its indent and a
/// `- ` item mark as they are, the words after them escaped. Beside it, the
/// same line with the words as they arrived.
fn marked_up(line: &str) -> (String, String) {
    let mut rest = line;
    let mut out = String::new();
    while let Some(after) = rest.strip_prefix('>') {
        out.push_str("> ");
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    let raw = format!("{out}{rest}");
    let words = rest.trim_start_matches([' ', '\t']);
    out.push_str(&rest[..rest.len() - words.len()]);
    let words = match words.strip_prefix("- ") {
        Some(item) => {
            out.push_str("- ");
            item
        }
        None => words,
    };
    escape_words(words, &mut out);
    (out.trim_end_matches(' ').to_string(), raw)
}

/// The escaped lines as one text, with the lines Markdown reads as indented
/// code put back as they arrived and table rows given back their pipes:
/// code shows its backslashes, and a table only shapes the words it already
/// carries. The parser says which those are: a guess that took a paragraph
/// for code or a table would let the sender's own markup through. For the
/// same reason the words go back only when the parser still reads the same
/// lines as code or table after.
fn code_as_written(lines: Vec<(String, String)>) -> String {
    let (escaped, raw): (Vec<String>, Vec<String>) = lines.into_iter().unzip();
    // Markdown ends a line at a bare carriage return, so one of ours could
    // be words and code at once.
    if escaped.iter().any(|line| line.contains('\r')) {
        return escaped.join("\n");
    }
    let code = indented_code(&escaped);
    // The parser pads short rows as it goes, up to a limit for each table,
    // so a mail made to grow is not parsed for tables at all.
    let (mut tables, delimiters) = if padding_of(&raw) > PADDED_CELLS {
        (vec![false; raw.len()], vec![false; raw.len()])
    } else {
        (
            pipeless_rows_as_prose(&raw, table_lines(&raw)),
            table_delimiter_lines(&raw),
        )
    };
    // A line trusted because it was already quoted is the only line a table
    // may shape. In particular an unquoted line read back out of a draft is
    // the writer's Markdown source, not quote text to reinterpret.
    for (line, table) in raw.iter().zip(&mut tables) {
        *table &= line.starts_with('>');
    }
    unshapeable_tables_as_prose(&raw, &delimiters, &mut tables);
    let written: Vec<String> = escaped
        .iter()
        .zip(&raw)
        .zip(code.iter().zip(&tables))
        .enumerate()
        .map(|(row, ((escaped, raw), (code, table)))| {
            if *code {
                raw.clone()
            } else if *table {
                escape_table_row(raw, delimiters[row]).unwrap_or_else(|| escaped.clone())
            } else {
                escaped.clone()
            }
        })
        .collect();
    let (written, code, tables) = space_around_tables(&written, &code, &tables);
    match indented_code(&written) == code && table_lines(&written) == tables {
        true => written.join("\n"),
        false => escaped.join("\n"),
    }
}

/// At most how many empty cells Markdown would add to `lines` to square
/// their tables: a table ends at a blank line, so each run of lines counts
/// as one, whether or not it is a table.
fn padding_of(lines: &[String]) -> usize {
    let blank = |line: &String| line.chars().all(|ch| ch == '>' || ch == ' ');
    lines
        .split(blank)
        .map(|run| {
            let cells = |line: &String| line.matches('|').count() + 1;
            let widest = run.iter().map(cells).max().unwrap_or(0);
            run.len() * widest - run.iter().map(cells).sum::<usize>()
        })
        .sum()
}

/// The table bitmap with every line the table only absorbed cut back to
/// prose. A row keeps its cells apart with pipes, so a line without one is
/// a row in the parser's eyes alone: serialising would pad it into one and
/// the sender's sentence would come back inside the table. As prose the
/// words stay as they arrived, and the blank the table gains around it
/// keeps the parser from absorbing it again. A table whose rows do not all
/// keep the header's shape goes with them: Markdown drops the cells past
/// the header's width when it parses, and what the words arrived as is
/// worth more than the shape.
fn pipeless_rows_as_prose(raw: &[String], mut tables: Vec<bool>) -> Vec<bool> {
    let mut row = 0;
    while row < raw.len() {
        if !tables[row] {
            row += 1;
            continue;
        }
        let mut end = row;
        while end + 1 < raw.len() && tables[end + 1] {
            end += 1;
        }
        let width = cells_in(&raw[row]);
        let mut even = true;
        for line in row..=end {
            if !raw[line].contains('|') {
                tables[line..=end].fill(false);
                even = false;
                break;
            }
            if cells_in(&raw[line]) != width {
                even = false;
            }
        }
        if !even {
            tables[row..=end].fill(false);
        }
        row = end + 1;
    }
    tables
}

/// Tables whose rows cannot keep their shape without guessing at an
/// escape stay prose as a whole. Escaping only the uncertain row would
/// still leave it inside the table the rows before it open.
fn unshapeable_tables_as_prose(raw: &[String], delimiters: &[bool], tables: &mut [bool]) {
    let mut row = 0;
    while row < raw.len() {
        if !tables[row] {
            row += 1;
            continue;
        }
        let mut end = row;
        while end + 1 < raw.len() && tables[end + 1] {
            end += 1;
        }
        if (row..=end).any(|line| escape_table_row(&raw[line], delimiters[line]).is_none()) {
            tables[row..=end].fill(false);
        }
        row = end + 1;
    }
}

/// How many cells a row parts into, edge pipes aside: `| a |` is one
/// cell, and so is `a`. Two rows can agree on their pipe count while a
/// leading or trailing pipe parts differently, and the cells are what the
/// parser keeps or drops, so the cells are what the shape check compares.
/// `None` when an escaped pipe carries more than one backslash, which the
/// row escape refuses too.
pub(crate) fn cells_in(row: &str) -> Option<usize> {
    // The quote marks come off first: they are not the row's own edges, and
    // a leading pipe parts an empty first piece only once they are gone.
    let (_, row) = quote_prefix(row);
    let pieces = split_unescaped_pipes(row)?;
    // Only spaces and tabs: the parser counts a no-break space as a cell.
    let blank = |p: &&str| p.trim_matches([' ', '\t']).is_empty();
    let first = usize::from(pieces.first().is_some_and(blank));
    let last = usize::from(pieces.len() > 1 && pieces.last().is_some_and(blank));
    Some(pieces.len() - first - last)
}

/// The lines with a blank quoted line around every table whose neighbour
/// is not blank already. A table that touches prose parses as one block
/// with it, and what the trip back reads then depends on lines that were
/// never the sender's table. The blank keeps the same reading on every
/// pass, at the table's own depth. The bitmaps grow with the lines, since
/// a blank is neither code nor table.
fn space_around_tables(
    written: &[String],
    code: &[bool],
    tables: &[bool],
) -> (Vec<String>, Vec<bool>, Vec<bool>) {
    let blank = |line: &str| line.chars().all(|ch| ch == '>' || ch == ' ');
    let mut lines = Vec::with_capacity(written.len() + 4);
    let mut codes = Vec::with_capacity(code.len() + 4);
    let mut tables_out = Vec::with_capacity(tables.len() + 4);
    let push = |line: &str,
                code: bool,
                table: bool,
                lines: &mut Vec<String>,
                codes: &mut Vec<bool>,
                tables_out: &mut Vec<bool>| {
        lines.push(line.to_string());
        codes.push(code);
        tables_out.push(table);
    };
    // A table that opens the quote still has the attribution line above
    // it once both meet. The blank there goes unquoted: it is not the
    // sender's words but the seam between the two, and an empty line is
    // what the trip through plain text keeps.
    if tables.first() == Some(&true) {
        push("", false, false, &mut lines, &mut codes, &mut tables_out);
    }
    for (row, line) in written.iter().enumerate() {
        let starts = tables[row] && (row == 0 || !tables[row - 1]);
        if starts && row > 0 && !blank(&written[row - 1]) {
            let depth: String = line
                .chars()
                .take_while(|ch| *ch == '>' || *ch == ' ')
                .collect();
            push(
                depth.trim_end(),
                false,
                false,
                &mut lines,
                &mut codes,
                &mut tables_out,
            );
        }
        push(
            line,
            code[row],
            tables[row],
            &mut lines,
            &mut codes,
            &mut tables_out,
        );
        let ends = tables[row] && (row + 1 == written.len() || !tables[row + 1]);
        if ends && row + 1 < written.len() && !blank(&written[row + 1]) {
            let depth: String = line
                .chars()
                .take_while(|ch| *ch == '>' || *ch == ' ')
                .collect();
            push(
                depth.trim_end(),
                false,
                false,
                &mut lines,
                &mut codes,
                &mut tables_out,
            );
        }
    }
    (lines, codes, tables_out)
}

/// The pieces of `row` cut at unescaped pipes. `None` when an escaped pipe
/// carries more than one backslash, whose exact meaning is not worth
/// guessing at a trust boundary.
fn split_unescaped_pipes(row: &str) -> Option<Vec<&str>> {
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut backslashes = 0;
    for (at, ch) in row.char_indices() {
        match ch {
            '\\' => backslashes += 1,
            '|' => {
                if backslashes % 2 == 0 {
                    pieces.push(&row[start..at]);
                    start = at + 1;
                } else if backslashes > 1 {
                    return None;
                }
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
    }
    pieces.push(&row[start..]);
    Some(pieces)
}

/// The leading quote marks of `line`, normalised the way [`marked_up`]
/// writes them, and the row after them.
fn quote_prefix(line: &str) -> (String, &str) {
    let mut rest = line;
    let mut prefix = String::new();
    while let Some(after) = rest.strip_prefix('>') {
        prefix.push_str("> ");
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    (prefix, rest)
}

/// Whether `row` is only a Markdown table delimiter: optional colons,
/// hyphens, whitespace and structural pipes. Anything else is cell text.
fn table_delimiter(row: &str) -> bool {
    if !row.contains('-')
        || !row
            .chars()
            .all(|ch| matches!(ch, '|' | ':' | '-') || ch.is_whitespace())
    {
        return false;
    }
    let parts: Vec<&str> = row.split('|').collect();
    let last = parts.len() - 1;
    let mut cells = 0;
    for (index, part) in parts.iter().enumerate() {
        let cell = part.trim();
        if cell.is_empty() && (index == 0 || index == last) {
            continue;
        }
        let inner = cell.strip_prefix(':').unwrap_or(cell);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        if inner.is_empty() || !inner.chars().all(|ch| ch == '-') {
            return false;
        }
        cells += 1;
    }
    cells > 0
}

/// One cell escaped by the same rule as ordinary quoted prose, except an
/// already escaped literal pipe stays exactly one escaped pipe.
fn escape_table_cell(cell: &str) -> Option<String> {
    let leading = cell.len() - cell.trim_start().len();
    let trailing = cell.len() - cell.trim_end().len();
    let end = cell.len().saturating_sub(trailing).max(leading);
    let core = &cell[leading..end];
    let bytes = core.as_bytes();
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at + 1 < bytes.len() {
        if bytes[at] == b'\\' && bytes[at + 1] == b'|' {
            // More consecutive backslashes before the pipe make it impossible
            // to tell a literal backslash from an escape without guessing.
            if core[start..at].ends_with('\\') {
                return None;
            }
            pieces.push(&core[start..at]);
            at += 2;
            start = at;
        } else {
            at += 1;
        }
    }
    pieces.push(&core[start..]);
    let mut escaped = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            escaped.push_str("\\|");
        }
        escape_words(piece, &mut escaped);
    }
    Some(format!("{}{}{}", &cell[..leading], escaped, &cell[end..]))
}

/// A table row with only its shape kept: quote marks and unescaped pipes
/// stay structural, while every cell is escaped as prose. The delimiter
/// row may pass only when it is nothing but delimiter grammar. `None`
/// asks the caller to fall back to the fully escaped prose line.
fn escape_table_row(line: &str, delimiter: bool) -> Option<String> {
    let (prefix, row) = quote_prefix(line);
    if prefix.is_empty() {
        return None;
    }
    if delimiter && table_delimiter(row) {
        return Some(format!("{prefix}{row}"));
    }
    let pieces = split_unescaped_pipes(row)?;
    if pieces.len() < 2 {
        return None;
    }
    let mut out = prefix;
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            out.push('|');
        }
        out.push_str(&escape_table_cell(piece)?);
    }
    Some(out)
}

/// Which of `lines` Markdown reads as indented code.
fn indented_code(lines: &[String]) -> Vec<bool> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut whole = String::new();
    for line in lines {
        starts.push(whole.len());
        whole.push_str(line);
        whole.push('\n');
    }
    let line_at = |at: usize| starts.partition_point(|start| *start <= at) - 1;
    let mut code = vec![false; lines.len()];
    let mut inside = false;
    for (event, range) in Parser::new_ext(&whole, MARKDOWN).into_offset_iter() {
        match event {
            Event::Start(pulldown_cmark::Tag::CodeBlock(kind)) => {
                inside = matches!(kind, pulldown_cmark::CodeBlockKind::Indented);
            }
            Event::End(pulldown_cmark::TagEnd::CodeBlock) => inside = false,
            Event::Text(_) if inside && !range.is_empty() => {
                code[line_at(range.start)..=line_at(range.end - 1)].fill(true);
            }
            _ => {}
        }
    }
    code
}

/// Which lines a parser-recognized table delimiter sits on. The delimiter
/// itself has no event: it is the line immediately after the table head,
/// whose range ends at that line's start.
fn table_delimiter_lines(lines: &[String]) -> Vec<bool> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut whole = String::new();
    for line in lines {
        starts.push(whole.len());
        whole.push_str(line);
        whole.push('\n');
    }
    let line_at = |at: usize| starts.partition_point(|start| *start <= at) - 1;
    let mut delimiters = vec![false; lines.len()];
    for (event, range) in Parser::new_ext(&whole, MARKDOWN).into_offset_iter() {
        if matches!(event, Event::End(pulldown_cmark::TagEnd::TableHead)) && range.end < whole.len()
        {
            delimiters[line_at(range.end)] = true;
        }
    }
    delimiters
}

/// Which of `lines` Markdown reads as part of a table. These lines are
/// parsed as they arrived, since escaping takes the table syntax away and
/// there would be nothing left to find.
fn table_lines(lines: &[String]) -> Vec<bool> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut whole = String::new();
    for line in lines {
        starts.push(whole.len());
        whole.push_str(line);
        whole.push('\n');
    }
    let line_at = |at: usize| starts.partition_point(|start| *start <= at) - 1;
    let mut table = vec![false; lines.len()];
    for (event, range) in Parser::new_ext(&whole, MARKDOWN).into_offset_iter() {
        // A table end carries the span of the whole table, header row and
        // separator included.
        if matches!(event, Event::End(pulldown_cmark::TagEnd::Table)) && !range.is_empty() {
            table[line_at(range.start)..=line_at(range.end - 1)].fill(true);
        }
    }
    table
}

/// `words` with what Markdown would read as syntax escaped, and little
/// else: an unfolded quote shows in the editor, so its sentences keep their
/// full stops. Inside a line that is what opens emphasis, code, a link,
/// markup or a table; at its start also a heading, a list marker or a rule.
pub(crate) fn escape_words(words: &str, out: &mut String) {
    let digits = words.chars().take_while(char::is_ascii_digit).count();
    let (start, rest) = words.split_at(digits);
    out.push_str(start);
    let mut chars = rest.chars().peekable();
    match chars.peek().copied() {
        Some(mark @ ('.' | ')')) if digits > 0 => {
            out.push('\\');
            out.push(mark);
            chars.next();
        }
        Some(first @ ('#' | '+' | '-' | '=')) if digits == 0 => {
            out.push('\\');
            out.push(first);
            chars.next();
        }
        _ => {}
    }
    for ch in chars {
        if matches!(
            ch,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '&' | '~' | '|'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
}

/// A folded quote as the plain text it goes out as: the words as they
/// arrived, without the escapes the Markdown carries.
fn plain_quote(markdown: &str) -> String {
    match markdown.split_once('\n') {
        // The first line says who wrote it and holds no Markdown of ours.
        Some((attribution, quoted)) => {
            // The blank that keeps a table at the quote's head apart from
            // the attribution is spacing, not a quoted empty line. Markdown
            // does not carry it into the blocks, so keep it beside them.
            let blank = usize::from(quoted.starts_with('\n'));
            format!(
                "{attribution}\n{}{}",
                "\n".repeat(blank),
                RichBody::from_markdown(quoted).to_plain()
            )
        }
        None => markdown.to_string(),
    }
}

/// The Markdown for a quote read back from the plain text of a saved
/// draft: the lines that begin with `>` marked up again, the rest as is.
fn requote(plain: &str) -> String {
    let lines = plain.lines().map(|line| match line.starts_with('>') {
        true => marked_up(line),
        false => (line.to_string(), line.to_string()),
    });
    code_as_written(lines.collect())
}

/// Message ids of the thread up to and including `original`.
fn references(original: &MessageMeta, thread: &[MessageMeta]) -> Vec<String> {
    let mut ids: Vec<String> = thread
        .iter()
        .take_while(|m| m.id != original.id)
        .filter_map(|m| m.rfc822_msgid.clone())
        .collect();
    ids.extend(original.rfc822_msgid.clone());
    ids.dedup();
    ids
}

/// Expands the sender tokens before Markdown reads the signature.
pub fn expand_signature(template: &str, email: &str) -> String {
    if let Some(signature) = html_signature::expand(template, email) {
        return signature.shown;
    }
    let domain = email.rsplit_once('@').map_or("", |(_, domain)| domain);
    let literal = |text: &str| text.replace("<email>", email).replace("<domain>", domain);
    let mut replacements = Vec::new();
    let mut code_block = false;
    for (event, range) in Parser::new(template).into_offset_iter() {
        match event {
            Event::Start(pulldown_cmark::Tag::CodeBlock(_)) => code_block = true,
            Event::End(pulldown_cmark::TagEnd::CodeBlock) => code_block = false,
            Event::Code(text) if text.contains("<email>") || text.contains("<domain>") => {
                let text = literal(&text);
                let ticks =
                    "`".repeat(text.split(|c| c != '`').map(str::len).max().unwrap_or(0) + 1);
                replacements.push((range, format!("{ticks} {text} {ticks}")));
            }
            Event::Text(text) if code_block => replacements.push((range, literal(&text))),
            _ => {}
        }
    }
    for (token, value) in [("<email>", email), ("<domain>", domain)] {
        for (at, _) in template.match_indices(token) {
            if replacements.iter().any(|(range, _)| range.contains(&at)) {
                continue;
            }
            let mailto = template[..at]
                .get(at.saturating_sub(7)..)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("mailto:"));
            let value = if mailto {
                url::form_urlencoded::byte_serialize(value.as_bytes())
                    .collect::<String>()
                    .replace("%40", "@")
            } else {
                plain_as_markdown(value).trim_end().to_string()
            };
            replacements.push((at..at + token.len(), value));
        }
    }
    replacements.sort_by_key(|(range, _)| range.start);
    let mut result = String::new();
    let mut at = 0;
    for (range, value) in replacements {
        result.push_str(&template[at..range.start]);
        result.push_str(&value);
        at = range.end;
    }
    result.push_str(&template[at..]);
    result
}

/// Where the signature `old` sits in a rich body: its first block, the end
/// of the writer's part it closes (before a quoted original), and how many
/// blocks the body has. With no signature, `first` is that end. `None`
/// when a signature is given and not found right above the quote or at the
/// end.
pub(crate) fn rich_signature_span(
    blocks: impl IntoIterator<Item = Block>,
    old: &str,
    separator: bool,
) -> Option<SignatureSpan> {
    let expected = if old.trim().is_empty() {
        RichBody::default()
    } else {
        RichBody::from_markdown(&signature_block(old, separator))
    };
    let tail = attribution_tail();
    let mut candidate = None;
    let mut matched = None;
    let mut attribution = None;
    let mut end = 0;
    let mut count = 0;
    for (index, block) in blocks.into_iter().enumerate() {
        count = index + 1;
        if candidate.is_some_and(|start| expected.blocks.get(index - start) != Some(&block)) {
            candidate = None;
        }
        if candidate.is_none() && expected.blocks.first() == Some(&block) {
            candidate = Some(index);
        }
        let in_signature = candidate.is_some();
        if block.is_quote() && !in_signature {
            end = attribution.unwrap_or(end);
            break;
        }
        if in_signature || !block.is_blank() {
            attribution = if !in_signature && block.text().trim_end().ends_with(&tail) {
                Some(end)
            } else {
                None
            };
            end = index + 1;
        }
        if let Some(start) = candidate
            && index + 1 - start == expected.blocks.len()
        {
            matched = Some((start, index + 1));
            candidate = None;
        }
    }
    let first = if old.trim().is_empty() {
        end
    } else {
        matched.filter(|(_, past)| *past == end)?.0
    };
    Some(SignatureSpan { first, end, count })
}

/// What [`rich_signature_span`] found.
pub(crate) struct SignatureSpan {
    pub first: usize,
    pub end: usize,
    pub count: usize,
}

/// Changes only an untouched rich signature, reading no further than the first
/// history block. Quotes that belong to the generated signature are matched first.
pub fn rich_signature_change(
    blocks: impl IntoIterator<Item = Block>,
    old: &str,
    new: &str,
    separator: bool,
) -> Option<(usize, usize, RichBody)> {
    let SignatureSpan { first, end, count } = rich_signature_span(blocks, old, separator)?;
    let mut replacement = if new.trim().is_empty() {
        RichBody::default()
    } else {
        RichBody::from_markdown(&signature_block(new, separator))
    };
    if old.trim().is_empty() && !replacement.blocks.is_empty() && first > 0 {
        replacement.blocks.insert(0, Block::default());
        if first == count {
            replacement.blocks.insert(0, Block::default());
        }
    }
    if first == end && replacement.blocks.is_empty() {
        return None;
    }
    Some((first, end - first, replacement))
}

/// `body` with its signature swapped from `old` to `new`, by the rule
/// [`rich_signature_change`] gives, for a frontend that holds the body as
/// blocks rather than in an editor. `None` when nothing changes.
pub fn swap_rich_signature(
    body: &RichBody,
    old: &str,
    new: &str,
    separator: bool,
) -> Option<RichBody> {
    let (first, removed, replacement) =
        rich_signature_change(body.blocks.iter().cloned(), old, new, separator)?;
    let mut blocks = body.blocks.clone();
    blocks.splice(first..first + removed, replacement.blocks);
    Some(RichBody { blocks })
}

/// Puts `signature` below what is written and above the quote: at the top
/// of an empty new message, under the words in a message that already has
/// them, and before the quoted original in a reply. `separator` puts the
/// `-- ` line above it.
pub fn with_signature(markdown: &str, signature: &str, separator: bool) -> String {
    let signature = signature.trim_end();
    if signature.trim().is_empty() {
        return markdown.to_string();
    }
    let at = quote_starts_at(markdown).unwrap_or(markdown.len());
    let (written, quoted) = markdown.split_at(at);
    let written = written.trim_end();
    let block = signature_block(signature, separator);
    match quoted.is_empty() {
        true => format!("{written}{block}"),
        false => format!("{written}{block}\n\n{quoted}"),
    }
}

/// The block [`with_signature`] adds, so it can be found again.
fn signature_block(signature: &str, separator: bool) -> String {
    let line = if separator { "-- \n" } else { "" };
    format!("\n\n{line}{}", signature.trim_end())
}

/// The line that introduces a quoted original, in the writer's language.
/// Both values are named, so a translator may put the date and the sender
/// wherever the sentence wants them.
fn attribution() -> String {
    gettext("On {date}, {sender} wrote:")
}

/// The line over a quote of a message that carries no date. It ends the
/// way [`attribution`] does, so [`attribution_tail`] recognizes both.
fn undated_attribution() -> String {
    gettext("{sender} wrote:")
}

/// The words the attribution ends with, which is how one is recognized
/// again: "wrote:" in English, "escreveu:" in Portuguese. A language that
/// ends the line on a value leaves nothing to match, and the colon every
/// such line carries stands in.
fn attribution_tail() -> String {
    let pattern = attribution();
    let tail = match pattern.rfind('}') {
        Some(at) => pattern[at + 1..].trim().to_string(),
        None => pattern,
    };
    match tail.is_empty() {
        true => ":".to_string(),
        false => tail,
    }
}

/// Where the quoted original starts, counting the "On Monday, Ann wrote:"
/// line that introduces it. `None` when nothing is quoted.
pub(crate) fn quote_starts_at(markdown: &str) -> Option<usize> {
    quote_after_signature(markdown, "", true)
}

fn quote_after_signature(markdown: &str, signature: &str, separator: bool) -> Option<usize> {
    let expected: Vec<_> = signature.trim_end().lines().map(str::trim_end).collect();
    let mut candidate = None;
    let tail = attribution_tail();
    let mut at = 0;
    let mut attribution = None;
    for line in markdown.split_inclusive('\n') {
        let text = line.trim_end();
        let continues = candidate.filter(|&next| expected.get(next) == Some(&text));
        // With no separator the signature's first line starts it.
        let begins = match separator {
            true => text == "--" && !expected.is_empty(),
            false => expected.first() == Some(&text),
        };
        let in_signature = continues.is_some() || (!separator && begins);
        candidate = match (continues, begins) {
            (Some(next), _) => Some(next + 1),
            (None, true) => Some(usize::from(!separator)),
            _ => None,
        };
        if line.trim_start().starts_with('>') && !in_signature {
            return Some(attribution.unwrap_or(at));
        }
        // A blank line between the attribution and the quote belongs to the
        // quote, so it does not clear what was found.
        if !line.trim().is_empty() {
            attribution = (!in_signature && line.trim_end().ends_with(&tail)).then_some(at);
        }
        at += line.len();
    }
    None
}

/// Where the signature block starts in `head`, when the text below the
/// separator, or with no separator the last lines, is still `signature`.
///
/// The separator goes out as `-- `, the way every mail client writes it,
/// but a trip through the rich body and back trims the trailing space, so
/// both spellings count, and the lines below are compared without their
/// trailing whitespace.
fn signature_starts_at(head: &str, signature: &str, separator: bool) -> Option<usize> {
    let bare = |text: &str| {
        text.lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    };
    if !separator {
        let head = head.trim_end();
        let lines: Vec<&str> = head.split_inclusive('\n').collect();
        let first = lines.len().checked_sub(bare(signature).lines().count())?;
        let start = head.len() - lines[first..].iter().map(|l| l.len()).sum::<usize>();
        let spaced = first == 0 || lines[first - 1].trim().is_empty();
        return (spaced && bare(&head[start..]) == bare(signature)).then_some(start);
    }
    let mut at = 0;
    let mut found = None;
    for line in head.split_inclusive('\n') {
        if line.trim_end() == "--" {
            found = Some(at);
        }
        at += line.len();
    }
    let start = found?;
    let below = start + head[start..].find('\n')? + 1;
    (bare(&head[below..]) == bare(signature)).then_some(start)
}

/// Swaps the signature when the writer picks another send-as address.
/// Gmail keeps one signature per address, so the message has to follow.
///
/// Only a block [`with_signature`] left untouched is swapped. Once someone
/// has edited their sign-off, the text stays as they typed it, because
/// losing a rewritten one to a dropdown would be worse than showing the
/// wrong one.
pub fn restyle_signature(markdown: &str, old: &str, new: &str, separator: bool) -> String {
    let quote = quote_after_signature(markdown, old, separator).unwrap_or(markdown.len());
    // Where the writer's own words end: above the old signature while it is
    // still where it was left, else right above the quote.
    let ends = match old.trim().is_empty() {
        true => Some(quote),
        false => signature_starts_at(&markdown[..quote], old, separator),
    };
    let Some(ends) = ends else {
        return markdown.to_string();
    };
    let typed = markdown[..ends].trim_end_matches('\n');
    let tail = &markdown[quote..];
    let gap = if tail.is_empty() { "" } else { "\n\n" };
    let block = match new.trim().is_empty() {
        true => String::new(),
        false => signature_block(new, separator),
    };
    format!("{typed}{block}{gap}{tail}")
}

/// Lines to put in place of others: `removed` lines from `first` on go,
/// and `lines` take their place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineChange {
    pub first: usize,
    pub removed: usize,
    pub lines: Vec<String>,
}

/// The lines [`restyle_signature`] would change in a body read as
/// `lines`, when it would change any.
///
/// The composer's buffer holds the body line by line, and writing the
/// whole of it again to swap a signature would move the cursor and cost
/// the writer their Undo. `lines` only needs to reach the first quoted
/// line, since the signature sits above the quote.
pub fn signature_change(
    lines: &[String],
    old: &str,
    new: &str,
    separator: bool,
) -> Option<LineChange> {
    let text = lines.join("\n");
    let swapped = restyle_signature(&text, old, new, separator);
    if swapped == text {
        return None;
    }
    let after: Vec<&str> = swapped.split('\n').collect();
    let first = lines
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == *b)
        .count();
    // The lines kept at the end, counted without reaching back into the
    // ones kept at the start.
    let room = lines.len().min(after.len()) - first;
    let kept = lines
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == *b)
        .count();
    Some(LineChange {
        first,
        removed: lines.len() - first - kept,
        lines: after[first..after.len() - kept]
            .iter()
            .map(|line| line.to_string())
            .collect(),
    })
}

/// Whether `html` holds a real table, rather than the word in text or an
/// attribute.
fn html_has_table(html: &str) -> bool {
    let mut found = false;
    walk_html(html, |piece| {
        if let HtmlPiece::Tag(tag) = piece
            && tag.name == "table"
            && !tag.closing
        {
            found = true;
        }
    });
    found
}

/// The HTML's plain text when it holds a data table: several rows with
/// several columns, or a header row. One-cell layout tables are how HTML
/// mail is often arranged, not a reason to replace a plain alternative.
fn html_table_text(html: &str) -> Option<String> {
    if !html_has_table(html) {
        return None;
    }
    let rich = RichBody::from_html(html);
    looks_like_data_table(&rich.blocks).then(|| rich.to_plain())
}

fn looks_like_data_table(blocks: &[Block]) -> bool {
    let mut rows = 0;
    let mut columns = 0;
    let mut header = false;
    let data_table = |rows, columns, header| header || (rows >= 2 && columns >= 2);
    for block in blocks {
        if block.kind != BlockKind::TableRow {
            if data_table(rows, columns, header) {
                return true;
            }
            rows = 0;
            columns = 0;
            header = false;
            continue;
        }
        rows += 1;
        columns = columns.max(block.table_cells().len());
        header |= block.table.as_ref().is_some_and(|row| row.header);
    }
    data_table(rows, columns, header)
}

/// A message body as plain text, for reopening drafts and for reading.
pub fn body_text(body: &MessageBody) -> String {
    match (&body.text, &body.html) {
        (Some(text), _) if !text.trim().is_empty() => text.replace("\r\n", "\n"),
        (_, Some(html)) => html_to_text(html),
        _ => String::new(),
    }
}

/// A message body as plain text for quoting. A plain alternative often
/// flattens a data table's cells together, so the HTML shape wins here.
pub(crate) fn quoted_body_text(body: &MessageBody) -> String {
    body.html
        .as_deref()
        .and_then(html_table_text)
        .unwrap_or_else(|| body_text(body))
}

/// HTML as the plain text a reader takes in. `mailrs_mime` holds the one
/// implementation, which the signatures and automatic replies use too.
pub use mailrs_mime::html::html_to_text;

/// Markdown to email HTML. A single line break stays a line break, as it
/// would in any other mail client, and styles are inline because many mail
/// clients drop `<style>` blocks.
pub fn markdown_to_html(markdown: &str) -> String {
    let markdown = richtext::widen_tables(markdown);
    let events = Parser::new_ext(&markdown, MARKDOWN).map(|event| match event {
        Event::SoftBreak => Event::HardBreak,
        other => other,
    });
    let mut body = String::new();
    html::push_html(&mut body, styled_tables(events).into_iter());
    let body = body
        .replace(
            "<blockquote>",
            &format!("<blockquote dir=\"auto\" style=\"{}\">", richtext::QUOTE),
        )
        .replace("<pre>", &format!("<pre style=\"{}\">", richtext::PRE))
        .replace(
            "<p>",
            &format!("<p dir=\"auto\" style=\"{}\">", richtext::PARAGRAPH),
        )
        .replace("<li>", "<li dir=\"auto\">")
        .replace("<img ", &format!("<img style=\"{}\" ", richtext::IMAGE));
    richtext::document(&body)
}

/// The parser's table events as raw HTML events carrying the mail's table
/// styles, the same structure pulldown-cmark renders. Styling the rendered
/// string instead would restyle table markup the writer typed by hand,
/// which passes through as raw HTML and should stay as they wrote it.
fn styled_tables<'a>(events: impl Iterator<Item = Event<'a>>) -> Vec<Event<'a>> {
    let mut out = Vec::new();
    let mut alignments: Vec<pulldown_cmark::Alignment> = Vec::new();
    let mut cell = 0;
    let mut head = false;
    let raw = |html: String| Event::Html(html.into());
    for event in events {
        match event {
            Event::Start(Tag::Table(aligns)) => {
                alignments = aligns;
                out.push(raw(format!("<table style=\"{}\">", richtext::TABLE)));
            }
            Event::Start(Tag::TableHead) => {
                head = true;
                cell = 0;
                out.push(raw("<thead><tr>".into()));
            }
            Event::Start(Tag::TableRow) => {
                cell = 0;
                out.push(raw("<tr>".into()));
            }
            Event::Start(Tag::TableCell) => {
                let tag = if head { "th" } else { "td" };
                let align = match alignments.get(cell) {
                    Some(pulldown_cmark::Alignment::Left) => "text-align:left",
                    Some(pulldown_cmark::Alignment::Center) => "text-align:center",
                    Some(pulldown_cmark::Alignment::Right) => "text-align:right",
                    // Browsers centre th text; mail reads flush left.
                    _ if head => "text-align:left",
                    _ => "",
                };
                let style = match align.is_empty() {
                    true => richtext::CELL.to_string(),
                    false => format!("{};{align}", richtext::CELL),
                };
                out.push(raw(format!("<{tag} style=\"{style}\">")));
            }
            Event::End(TagEnd::Table) => out.push(raw("</tbody></table>".into())),
            Event::End(TagEnd::TableHead) => {
                head = false;
                out.push(raw("</tr></thead><tbody>".into()));
            }
            Event::End(TagEnd::TableRow) => out.push(raw("</tr>".into())),
            Event::End(TagEnd::TableCell) => {
                out.push(raw(if head { "</th>".into() } else { "</td>".into() }));
                cell += 1;
            }
            other => out.push(other),
        }
    }
    out
}

/// Recipients as the composer shows them: `Name <email>`, comma separated,
/// with names that contain commas quoted.
pub fn format_recipients(list: &[Address]) -> String {
    list.iter()
        .map(|a| match a.name.as_deref().filter(|n| !n.is_empty()) {
            Some(name) if name.contains([',', '"', '<', '>', ';', '\\']) => {
                format!(
                    "\"{}\" <{}>",
                    name.replace('\\', "\\\\").replace('"', "\\\""),
                    a.email
                )
            }
            Some(name) => format!("{name} <{}>", a.email),
            None => a.email.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses what the user typed into a recipient field. Semicolons work as
/// separators too.
pub fn parse_recipients(text: &str) -> Vec<Address> {
    parse_address_list_keeping_invalid(&text.replace(';', ","))
}

/// What a `mailto:` link fills in: the recipients and, when it has them,
/// the subject and the body, percent-decoded (RFC 6068).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Mailto {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
}

impl Mailto {
    /// The body as Markdown that shows exactly the words the link holds. A
    /// link's body is plain text, and anybody can write the link: read as
    /// Markdown, it could name a picture, which the composer would fetch.
    fn markdown(&self) -> String {
        code_as_written(self.body.lines().map(marked_up).collect())
    }
}

/// Reads what follows `mailto:`. A `to` field joins the address before the
/// `?`; a repeated subject or body keeps its last value.
pub fn parse_mailto(rest: &str) -> Mailto {
    fn decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && let Some(hex) = text.get(i + 1..i + 3)
                && let Ok(byte) = u8::from_str_radix(hex, 16)
            {
                out.push(byte);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut mailto = Mailto {
        to: decode(address),
        ..Mailto::default()
    };
    for field in query.split('&') {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        let value = decode(value);
        let join = |into: &mut String| {
            if !into.is_empty() && !value.is_empty() {
                into.push_str(", ");
            }
            into.push_str(&value);
        };
        match name.to_ascii_lowercase().as_str() {
            "to" => join(&mut mailto.to),
            "cc" => join(&mut mailto.cc),
            "bcc" => join(&mut mailto.bcc),
            "subject" => mailto.subject = value,
            "body" => mailto.body = value.replace("\r\n", "\n"),
            _ => {}
        }
    }
    mailto
}

/// `mailto` as a `mailto:` link that [`parse_mailto`] reads back the same.
/// Every byte outside RFC 3986's unreserved set is percent-encoded, so a
/// comma, `?` or `&` in a field stays inside it.
pub fn mailto_link(mailto: &Mailto) -> String {
    fn encode(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'@' => {
                    out.push(byte as char);
                }
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
        out
    }
    let mut link = format!("mailto:{}", encode(&mailto.to));
    let fields = [
        ("cc", &mailto.cc),
        ("bcc", &mailto.bcc),
        ("subject", &mailto.subject),
        ("body", &mailto.body),
    ];
    let mut joiner = '?';
    for (name, value) in fields {
        if value.is_empty() {
            continue;
        }
        link.push(joiner);
        link.push_str(name);
        link.push('=');
        link.push_str(&encode(value));
        joiner = '&';
    }
    link
}

/// A fresh `Message-ID`, without angle brackets, in the sender's domain.
pub fn new_message_id(from_email: &str) -> String {
    let domain = from_email
        .rsplit_once('@')
        .map_or("penguin-mail.local", |(_, d)| d);
    format!(
        "{}.{}@{domain}",
        mailrs_gmail::random_token(12),
        std::process::id()
    )
}

/// The address with its domain in the ASCII form every server takes, so a
/// server without SMTPUTF8 still accepts `info@bücher.example`. Only the
/// part before the `@` needs SMTPUTF8. The composer keeps what was typed.
fn ascii_email(email: &str) -> String {
    match email.rsplit_once('@') {
        Some((local, domain)) if !domain.is_ascii() => {
            match mailrs_discover::ascii_domain(domain) {
                Some(ascii) => format!("{local}@{ascii}"),
                None => email.to_string(),
            }
        }
        _ => email.to_string(),
    }
}

fn mime_address(address: &Address) -> MimeAddress<'static> {
    let email = ascii_email(&address.email);
    match address.name.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(name) => MimeAddress::from((name.to_string(), email)),
        None => MimeAddress::from(email),
    }
}

fn bare_id(id: &str) -> String {
    id.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_string()
}

/// A message the composer built on its way out. The app sends these
/// bytes rather than building the message a second time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Built {
    /// The whole message, for one that is neither signed nor encrypted.
    Message(Vec<u8>),
    /// The body an engine signs or encrypts, for one that is. The engine
    /// may ask for a passphrase, so its work waits for the app.
    Body(Vec<u8>),
}

/// Builds as much of `draft` as can be built before it leaves the
/// composer: all of it, or the body an engine will sign or encrypt.
pub fn build(draft: &Draft, date_secs: i64, message_id: &str) -> Result<Built, String> {
    match draft.sign || draft.encrypt {
        true => build_body_part(draft).map(Built::Body),
        false => build_mime(draft, date_secs, message_id).map(Built::Message),
    }
}

/// What `work` gives, run on a thread of its own. Building a message
/// base64-encodes every file, which held the window still for seconds
/// over a large one, so every build the GTK thread waits for goes here.
/// `gio::spawn_blocking` would answer only through a running GLib main
/// loop, which the tests and the tokio runtime do not have.
///
/// A panic in `work` comes back as an error rather than going on: raised
/// again on the GTK thread it would take the app down, and the composer
/// and its unsent draft with it.
pub async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (done, answer) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = done.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
    });
    match answer.await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) | Err(_) => Err(gettext("Penguin Mail could not put the message together.")),
    }
}

/// The RFC 822 bytes for `draft`.
pub fn build_mime(draft: &Draft, date_secs: i64, message_id: &str) -> Result<Vec<u8>, String> {
    let (text, html, pictures) = written(draft, Purpose::Send);
    envelope(draft, date_secs, message_id)
        .body(body_tree(draft, text, html, &pictures))
        .write_to_vec()
        .map_err(|e| e.to_string())
}

/// `draft` made into the request that leaves a mailing list: to `to`
/// alone, with the subject and body the list asked for. The address came
/// from a sender's header, so anything that reads as more than one
/// recipient, or as none, is refused rather than trimmed.
pub fn request_draft(
    mut draft: Draft,
    to: &str,
    subject: String,
    body: String,
) -> Result<Draft, String> {
    let recipients = parse_recipients(to);
    let refused = || gettext("The list did not give one address to write to.");
    let [one] = recipients.as_slice() else {
        return Err(refused());
    };
    if !one.email.contains('@') {
        return Err(refused());
    }
    draft.to = vec![Address {
        name: None,
        email: one.email.clone(),
    }];
    draft.subject = subject;
    draft.markdown = body;
    Ok(draft)
}

/// The RFC 822 bytes of a list request: one `text/plain` part holding
/// `draft.markdown` as written. The words are the sender's, so they are
/// never read as Markdown and no HTML part goes out with them.
pub fn build_request(draft: &Draft, date_secs: i64, message_id: &str) -> Result<Vec<u8>, String> {
    envelope(draft, date_secs, message_id)
        .body(MimePart::new("text/plain", draft.markdown.clone()))
        .write_to_vec()
        .map_err(|e| e.to_string())
}

/// The RFC 822 bytes Gmail keeps for `draft` in Drafts: the message
/// [`build_mime`] writes, with [`QUOTE_MARK`] where a folded quote starts,
/// so the draft reopens folded.
pub fn build_saved_draft(
    draft: &Draft,
    date_secs: i64,
    message_id: &str,
) -> Result<Vec<u8>, String> {
    let (text, html, pictures) = written(draft, Purpose::Keep);
    envelope(draft, date_secs, message_id)
        .body(body_tree(draft, text, html, &pictures))
        .write_to_vec()
        .map_err(|e| e.to_string())
}

/// The body of `draft` as one MIME entity: the headers that describe the
/// body, a blank line, and the body. This is what the engine signs or
/// encrypts, which is why it carries no `From`, `To` or `Subject`.
pub fn build_body_part(draft: &Draft) -> Result<Vec<u8>, String> {
    body_part(draft, Purpose::Send)
}

/// The same for a draft Gmail keeps encrypted, marked as
/// [`build_saved_draft`] marks it.
pub fn build_saved_body_part(draft: &Draft) -> Result<Vec<u8>, String> {
    body_part(draft, Purpose::Keep)
}

fn body_part(draft: &Draft, purpose: Purpose) -> Result<Vec<u8>, String> {
    let (text, html, pictures) = written(draft, purpose);
    let mut out = Vec::new();
    MessageBuilder::new()
        .body(body_tree(draft, text, html, &pictures))
        .write_body(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The message `draft` describes, with `entity` as its body.
///
/// `entity` is what either engine's `sign` or `encrypt` handed back: the
/// headers that describe it, a blank line, and the body under them. Those
/// headers go on the message and the rest goes in as its body, byte for
/// byte.
/// Rewrapping a line or re-encoding a part here would leave the signature
/// covering bytes that no longer exist, and the reader seeing a warning
/// instead of a message.
pub fn build_protected(
    draft: &Draft,
    date_secs: i64,
    message_id: &str,
    entity: Vec<u8>,
) -> Result<Vec<u8>, String> {
    envelope(draft, date_secs, message_id)
        .body(MimePart::raw(entity))
        .write_to_vec()
        .map_err(|e| e.to_string())
}

/// A draft for Gmail to keep while its message is meant to go out
/// encrypted: what [`build_protected`] writes, plus the header `mark`,
/// which tells the composer that reopens it what to switch back on.
pub fn build_protected_draft(
    draft: &Draft,
    date_secs: i64,
    message_id: &str,
    entity: Vec<u8>,
    mark: (&'static str, &'static str),
) -> Result<Vec<u8>, String> {
    envelope(draft, date_secs, message_id)
        .header(mark.0, Raw::new(mark.1))
        .body(MimePart::raw(entity))
        .write_to_vec()
        .map_err(|e| e.to_string())
}

/// Whether a message is built to go out or to wait in Drafts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Send,
    Keep,
}

/// The two ways of reading what the writer wrote, with the folded quote
/// or whatever the draft forwards after them.
///
/// A folded quote goes out as the same body the writer would have sent
/// with it unfolded and untouched. A draft kept in Gmail renders the words
/// and the quote apart, with [`QUOTE_MARK`] between them, so reopening it
/// can fold the quote again.
///
/// A message going out with its HTML signature untouched carries that HTML
/// where the signature's text stood, and the pictures it shows as parts.
/// The text part keeps the text. A draft kept in Gmail keeps the text too,
/// so it reopens the way the composer showed it.
fn written(draft: &Draft, purpose: Purpose) -> (String, String, Vec<OutgoingAttachment>) {
    let (mut text, mut html) = written_body(
        &draft.markdown,
        draft.rich.as_ref(),
        draft.quoted.as_deref(),
        purpose,
    );
    let mut pictures = Vec::new();
    if purpose == Purpose::Send
        && !draft.plain_only
        && let Some((signed, found)) = signed_html(
            &draft.markdown,
            draft.rich.as_ref(),
            draft.quoted.as_deref(),
            draft.html_signature.as_ref(),
            draft.signature_separator,
        )
    {
        html = signed;
        pictures = found;
    }
    if let Some(forwarded) = &draft.forwarded {
        text.push_str(&forwarded.to_plain());
        html.push_str(&forwarded.to_html());
    }
    (text, html, pictures)
}

/// The HTML these words and this folded quote go out with when the HTML
/// signature stands in them untouched: the signature's HTML in the place of
/// its text, and the pictures it shows as parts to send with it. `None`
/// when there is no such signature, or the writer changed it.
fn signed_html(
    markdown: &str,
    rich: Option<&RichBody>,
    quoted: Option<&str>,
    signature: Option<&HtmlSignature>,
    separator: bool,
) -> Option<(String, Vec<OutgoingAttachment>)> {
    let signature = signature?;
    let (markdown, rich) = html_signature::marked(markdown, rich, &signature.shown, separator)?;
    let (_, marked) = written_body(&markdown, rich.as_ref(), quoted, Purpose::Send);
    let (html, pictures) = html_signature::with_inline_pictures(&signature.html);
    Some((html_signature::put(&marked, &html), pictures))
}

/// The HTML a message goes out with for these words, this folded quote and
/// this HTML signature, without anything forwarded. The composer's preview
/// shows it, so it takes the path sending takes. The preview has no parts
/// for a `cid:` address to name, so the signature's pictures come back as
/// `data:` URIs.
pub fn html_to_send(
    markdown: &str,
    rich: Option<&RichBody>,
    quoted: Option<&str>,
    signature: Option<&HtmlSignature>,
    separator: bool,
) -> String {
    match signed_html(markdown, rich, quoted, signature, separator) {
        Some((html, pictures)) => with_parts_as_data(html, &pictures),
        None => written_body(markdown, rich, quoted, Purpose::Send).1,
    }
}

/// The signature `template` makes for `email` as HTML, alone, the way
/// [`html_to_send`] puts it under a message: Markdown rendered, an HTML
/// signature as written, its pictures carried as data.
pub fn signature_html(template: &str, email: &str) -> String {
    let markdown = with_signature("", &expand_signature(template, email), false);
    let html = expand_html_signature(template, email);
    html_to_send(&markdown, None, None, html.as_ref(), false)
}

/// The sealed page a signature box's Preview shows: what `template` makes
/// for `email`, as [`signature_html`] puts it under a message, drawn dark
/// when the app is. `title` is the name a screen reader gives the page.
pub fn signature_preview_page(title: &str, template: &str, email: &str, dark: bool) -> String {
    preview_page(title, &signature_html(template, email), dark)
}

/// `html` with every `cid:` address of `parts` swapped for the part's data
/// as a `data:` URI, for a page that shows the message without its parts.
pub fn with_parts_as_data(mut html: String, parts: &[OutgoingAttachment]) -> String {
    for part in parts {
        if let Some(cid) = &part.content_id {
            let data =
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &part.data[..]);
            html = html.replace(
                &format!("cid:{cid}"),
                &format!("data:{};base64,{data}", part.mime_type),
            );
        }
    }
    html
}

/// [`written`] without the forwarded message.
fn written_body(
    markdown: &str,
    rich: Option<&RichBody>,
    quoted: Option<&str>,
    purpose: Purpose,
) -> (String, String) {
    match (rich, quoted) {
        (Some(rich), None) => (rich.to_plain(), rich.to_html()),
        (None, None) => (markdown.to_string(), markdown_to_html(markdown)),
        (Some(rich), Some(quoted)) => {
            let history = RichBody::from_markdown(quoted);
            let whole = unfolded_rich(rich, &history);
            let html = match purpose {
                Purpose::Send => whole.to_html(),
                Purpose::Keep => format!("{}{QUOTE_MARK}{}", rich.to_html(), history.to_html()),
            };
            (whole.to_plain(), html)
        }
        (None, Some(quoted)) => {
            let html = match purpose {
                Purpose::Send => markdown_to_html(&unfolded_markdown(markdown, quoted)),
                Purpose::Keep => format!(
                    "{}{QUOTE_MARK}{}",
                    markdown_to_html(markdown),
                    markdown_to_html(quoted)
                ),
            };
            // The text part carries the quote as the words arrived, with no
            // Markdown escapes in it.
            (unfolded_markdown(markdown, &plain_quote(quoted)), html)
        }
    }
}

/// Everything about the message but its body: who it is from and to, what
/// it answers, and when it was written.
fn envelope<'a>(draft: &'a Draft, date_secs: i64, message_id: &str) -> MessageBuilder<'a> {
    let mut builder = MessageBuilder::new()
        .from(mime_address(&draft.from))
        .subject(draft.subject.trim().to_string())
        .date(date_secs)
        .message_id(bare_id(message_id));
    if !draft.to.is_empty() {
        builder = builder.to(draft.to.iter().map(mime_address).collect::<Vec<_>>());
    }
    if !draft.cc.is_empty() {
        builder = builder.cc(draft.cc.iter().map(mime_address).collect::<Vec<_>>());
    }
    if !draft.bcc.is_empty() {
        builder = builder.bcc(draft.bcc.iter().map(mime_address).collect::<Vec<_>>());
    }
    if let Some(parent) = &draft.in_reply_to {
        builder = builder.in_reply_to(bare_id(parent));
    }
    if !draft.references.is_empty() {
        builder = builder.references(
            draft
                .references
                .iter()
                .map(|r| bare_id(r))
                .collect::<Vec<_>>(),
        );
    }
    if draft.receipt {
        builder = builder.header("Disposition-Notification-To", mime_address(&draft.from));
    }
    builder
}

/// The body of the message, nested the way a reader expects to find it.
///
/// `multipart/alternative` holds the two ways of reading what the writer
/// wrote. A `multipart/related` around it holds the images the HTML shows
/// as `cid:`, which is where RFC 2387 says to look for them: an image left
/// beside the text in `multipart/mixed` resolves in Gmail's web client and
/// nowhere near everywhere else. A `multipart/mixed` around that holds the
/// files the writer attached. Each wrapper appears only when it has
/// something to hold.
fn body_tree<'a>(
    draft: &'a Draft,
    text: String,
    html: String,
    pictures: &'a [OutgoingAttachment],
) -> MimePart<'a> {
    let mut body = match draft.plain_only {
        true => MimePart::new("text/plain", text),
        false => MimePart::new(
            "multipart/alternative",
            vec![
                MimePart::new("text/plain", text),
                MimePart::new("text/html", html),
            ],
        ),
    };
    // With no HTML there is nothing for an inline image to sit in, so every
    // picture goes as a file.
    let shown: Vec<&OutgoingAttachment> = draft
        .attachments
        .iter()
        .filter(|a| {
            !draft.plain_only
                && a.content_id
                    .as_deref()
                    .is_some_and(|cid| draft.shows_image(cid))
        })
        .chain(pictures)
        .collect();
    if !shown.is_empty() {
        let mut parts = Vec::with_capacity(shown.len() + 1);
        parts.push(body);
        parts.extend(shown.into_iter().map(inline_part));
        body = MimePart::new(
            ContentType::new("multipart/related").attribute("type", "text/html"),
            parts,
        );
    }
    let files: Vec<&OutgoingAttachment> = draft
        .attachments
        .iter()
        .filter(|a| match a.content_id.as_deref() {
            None => true,
            // A picture the plain text leaves out goes as a file only while
            // the body still shows it; one the writer deleted stays home.
            Some(cid) => draft.plain_only && draft.shows_image(cid),
        })
        .collect();
    if !files.is_empty() {
        let mut parts = Vec::with_capacity(files.len() + 1);
        parts.push(body);
        parts.extend(files.into_iter().map(file_part));
        body = MimePart::new("multipart/mixed", parts);
    }
    body
}

/// An image the HTML shows. It keeps its filename beside its `Content-ID`,
/// because a reader that lists parts by filename, Gmail's API among them,
/// passes over a part that has none, and then has no handle to fetch the
/// image the `cid:` asks for.
fn inline_part(attachment: &OutgoingAttachment) -> MimePart<'_> {
    let name = attachment.filename.clone();
    MimePart::new(
        ContentType::new(attachment.mime_type.clone()).attribute("name", name.clone()),
        &attachment.data[..],
    )
    .header(
        "Content-Disposition",
        ContentType::new("inline").attribute("filename", name),
    )
    .cid(attachment.content_id.clone().unwrap_or_default())
}

/// A file the writer attached.
fn file_part(attachment: &OutgoingAttachment) -> MimePart<'_> {
    MimePart::new(
        ContentType::new(attachment.mime_type.clone())
            .attribute("name", attachment.filename.clone()),
        &attachment.data[..],
    )
    .attachment(attachment.filename.clone())
}

#[cfg(test)]
mod tests {
    use mail_parser::MessageParser;

    use super::*;

    #[test]
    fn the_files_line_counts_the_files_and_adds_their_sizes() {
        assert_eq!(files_line(&[]), None);
        assert_eq!(
            files_line(&[1024, 2048]).as_deref(),
            Some("2 attachments  ·  3.0 KB")
        );
        assert!(files_line(&[10]).unwrap().starts_with("1 attachment  ·  "));
    }

    #[test]
    fn remove_quoted_text_takes_the_quote_its_heading_and_the_blank_lines_around() {
        let lines = [
            (0, "Sounds good."),
            (0, ""),
            (0, "Dana"),
            (0, ""),
            (0, "On Mon 21 Dec, Ana wrote:"),
            (1, "Shall we meet?"),
            (0, ""),
            (1, "Bring the map."),
            (2, "Earlier words"),
            (1, ""),
            (0, ""),
        ];
        assert_eq!(quoted_part(&lines), Some(3..11));
        // A heading edited away leaves the quote alone to go.
        let bare = [(0, "Fine."), (0, "Thanks"), (1, "Shall we meet?")];
        assert_eq!(quoted_part(&bare), Some(2..3));
        // Words after the quote stay, and so does the blank line before them.
        let inline = [(0, "Ana wrote:"), (1, "Shall we?"), (0, ""), (0, "Yes.")];
        assert_eq!(quoted_part(&inline), Some(0..2));
        assert_eq!(quoted_part(&[(0, "Nothing quoted")]), None);
    }

    #[test]
    fn remove_quoted_text_reads_markdown_quotes_by_their_marks() {
        let markdown = "Sure.\n\nOn Mon, Ana wrote:\n> Lunch?\n> > Earlier\n";
        assert_eq!(quoted_markdown_part(markdown), Some(1..6));
        assert_eq!(quoted_markdown_part("Plain > not a quote"), None);
    }

    #[test]
    fn the_missing_file_question_quotes_the_sentence() {
        let promise = Promise {
            sentence: "See attached.".into(),
            names_a_file: true,
        };
        let question = missing_file_question(&promise);
        assert!(question.detail.contains("“See attached.”"), "{question:?}");
        assert_eq!(question.safe, "Add Attachment");
        assert_eq!(question.go, "Send Anyway");
    }

    #[test]
    fn the_readable_question_names_the_reason() {
        let question = readable_question("Ann has no key.");
        assert!(question.detail.ends_with("Ann has no key."), "{question:?}");
        assert_eq!(question.go, "Send Readable");
        assert_eq!(question.safe, "Cancel");
    }

    #[test]
    fn a_mailto_link_keeps_every_field_it_names() {
        assert_eq!(parse_mailto("ann@example.com").to, "ann@example.com");
        assert_eq!(
            parse_mailto("Ann%20Lee%20%3Cann@example.com%3E").to,
            "Ann Lee <ann@example.com>"
        );
        let all = parse_mailto(
            "ann@example.com?cc=bo@example.com&BCC=cy%40example.com&subject=Lunch%20%26%20plans&body=Hi%2C%0D%0ASee%20you&to=di@example.com",
        );
        assert_eq!(
            all,
            Mailto {
                to: "ann@example.com, di@example.com".into(),
                cc: "bo@example.com".into(),
                bcc: "cy@example.com".into(),
                subject: "Lunch & plans".into(),
                body: "Hi,\nSee you".into(),
            }
        );
        assert_eq!(parse_mailto("?subject=Hi").to, "");
    }

    #[test]
    fn a_mailto_body_is_plain_text_and_brings_no_picture() {
        let body = |link: &str| {
            let markdown = parse_mailto(link).markdown();
            let rich = RichBody::from_markdown(&markdown);
            let spans = rich.blocks.iter().flat_map(|block| &block.spans);
            assert!(spans.clone().all(|span| span.image.is_none()), "{markdown}");
            assert!(!markdown_to_html(&markdown).contains("<img"), "{markdown}");
            rich.to_plain()
        };
        let picture = "![x](https://news.example/seen.png)";
        for before in ["", "Hi%0A", "%3E%20", "-%20", "%20%20%20%20", "%09"] {
            let said = body(&format!("a@example.com?body={before}{picture}"));
            assert!(said.contains(picture), "{said}");
        }
        for picture in [
            "![x][1]%0A%0A[1]: https://news.example/seen.png",
            "%3Cimg src=%22https://news.example/seen.png%22%3E",
            "%3E%20%7C%20a%20%7C%0A%3E%20%7C%20-%20%7C%0A%3E%20%7C%20![x](https://news.example/seen.png)%20%7C",
        ] {
            body(&format!("a@example.com?body={picture}"));
        }
        assert_eq!(
            body("a@example.com?body=Hi%2C%0A%0A2*3*4 is a_b_c"),
            "Hi,\n\n2*3*4 is a_b_c"
        );
    }

    #[test]
    fn a_mailto_link_written_out_reads_back_the_same() {
        let written = Mailto {
            to: "Ann Lee <ann@example.com>, bo@example.com".into(),
            cc: "cy@example.com".into(),
            bcc: String::new(),
            subject: "Lunch & plans? 100% #yes".into(),
            body: "Hi,\nSee you = then\n\u{65e5}\u{672c}".into(),
        };
        let link = mailto_link(&written);
        let rest = link.strip_prefix("mailto:").expect("a mailto: link");
        assert_eq!(parse_mailto(rest), written);
        assert_eq!(mailto_link(&Mailto::default()), "mailto:");
    }

    fn addr(name: Option<&str>, email: &str) -> Address {
        Address {
            name: name.map(str::to_string),
            email: email.into(),
        }
    }

    fn me() -> Address {
        addr(Some("Dana Reyes"), "dana@example.com")
    }

    /// A build that panics comes back as an error on the waiting side, so
    /// the composer reopens with its draft instead of the app going down.
    #[test]
    fn a_worker_that_panics_answers_with_an_error() {
        let answer = futures::executor::block_on(off_thread(|| -> u8 { panic!("broken part") }));
        assert!(answer.is_err());
        let fine = futures::executor::block_on(off_thread(|| 7));
        assert_eq!(fine, Ok(7));
    }

    /// An outside client writes the subject and the names, so a line break
    /// in one must not start a header of its own.
    #[test]
    fn a_line_break_in_the_subject_or_a_name_starts_no_header() {
        let mut draft = Draft::new(1, addr(Some("Dana"), "dana@fastmail.example"));
        draft.to = vec![addr(
            Some("Ann\r\nBcc: spy@evil.example"),
            "ann@example.com",
        )];
        draft.subject = "Rota\r\nBcc: spy@evil.example".into();
        let raw = String::from_utf8(build_mime(&draft, 0, "a@fastmail.example").unwrap()).unwrap();
        let head = raw.split("\r\n\r\n").next().unwrap();
        assert!(!head.lines().any(|line| line.starts_with("Bcc:")), "{head}");
    }

    #[test]
    fn a_draft_that_asks_for_a_receipt_names_its_sender() {
        let mut draft = Draft::new(1, addr(Some("Dana"), "dana@fastmail.example"));
        draft.to = parse_recipients("ines@allotment.example");
        draft.subject = "Rota".into();
        let plain =
            String::from_utf8(build_mime(&draft, 0, "a@fastmail.example").unwrap()).unwrap();
        assert!(
            !plain.contains("Disposition-Notification-To"),
            "off unless asked"
        );
        draft.receipt = true;
        let asked =
            String::from_utf8(build_mime(&draft, 0, "a@fastmail.example").unwrap()).unwrap();
        assert!(
            asked.contains("Disposition-Notification-To: \"Dana\" <dana@fastmail.example>"),
            "{asked}"
        );
    }

    #[test]
    fn a_draft_saved_before_receipts_reads_back_without_one() {
        let mut stored = serde_json::to_value(Draft::new(1, addr(None, "a@x.example"))).unwrap();
        stored.as_object_mut().unwrap().remove("receipt");
        let draft: Draft = serde_json::from_value(stored).unwrap();
        assert!(!draft.receipt);
    }

    /// A forwarded newsletter as it might arrive: a tracking pixel, a
    /// remote stylesheet, a frame and a script.
    const HOSTILE: &str = "<p>Hello</p><img src=\"https://tracker.example/p.gif\">\
        <link rel=\"stylesheet\" href=\"https://tracker.example/s.css\">\
        <iframe src=\"https://tracker.example/f\"></iframe><script>alert(1)</script>\
        <img src=\"data:image/png;base64,AAAA\">";

    #[test]
    fn the_composer_page_refuses_every_remote_load() {
        let page = preview_page("Forwarded Message", HOSTILE, false);
        let policy = page
            .split("Content-Security-Policy\" content=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("the page carries a content policy");
        assert!(policy.contains("default-src 'none'"), "{policy}");
        assert!(policy.contains("img-src data:;"), "{policy}");
        assert!(!policy.contains("http"), "{policy}");
    }

    #[test]
    fn the_composer_page_drops_frames_scripts_and_remote_stylesheets() {
        let page = preview_page("Forwarded Message", HOSTILE, false);
        for gone in ["<iframe", "<script", "alert(1)", "<link"] {
            assert!(!page.contains(gone), "{gone} in {page}");
        }
        assert!(page.contains("Hello"), "{page}");
        assert!(page.contains("data:image/png;base64,AAAA"), "{page}");
    }

    #[test]
    fn the_composer_page_escapes_its_title() {
        let page = preview_page("R&D <b>", "", true);
        assert!(page.contains("<title>R&amp;D &lt;b&gt;</title>"), "{page}");
    }

    fn message(id: &str, from: Address, to: Vec<Address>, cc: Vec<Address>) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: id.into(),
            thread_id: "t1".into(),
            rfc822_msgid: Some(format!("<{id}@mail.example.com>")),
            from: Some(from),
            to,
            cc,
            subject: "Lunch plans".into(),
            date: 1_757_000_000_000,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: mailrs_domain::Memberships::read(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        }
    }

    /// A loose message has a thread id of the app's own, which no server
    /// accepts, so a reply to it starts a thread of its own while still
    /// answering the original by its Message-ID.
    #[test]
    fn a_reply_to_a_loose_message_names_no_thread() {
        let mut original = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        original.thread_id = "loose:3".into();
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "Hi",
            None,
            &[original.clone()],
            &[],
        );
        assert_eq!(draft.thread_id, None);
        assert_eq!(draft.in_reply_to.as_deref(), Some("<m2@mail.example.com>"));
        assert_eq!(draft.references, ["<m2@mail.example.com>"]);
    }

    /// A message with no Date header carries 0, which is no date: the
    /// attribution and the forwarded header leave it out rather than
    /// naming the start of 1970 or an empty slot.
    #[test]
    fn a_message_with_no_date_is_quoted_and_forwarded_without_one() {
        let mut original = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        original.date = 0;
        let reply = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "Hi",
            None,
            &[original.clone()],
            &[],
        );
        let quoted = reply.quoted.unwrap_or_default();
        assert!(quoted.starts_with("Ann wrote:\n"), "{quoted}");
        let forward = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            "Hi",
            None,
            &[original.clone()],
            &[],
        );
        let plain = forward.forwarded.as_ref().unwrap().to_plain();
        assert!(!plain.contains("Date:"), "{plain}");
        assert!(plain.contains("From: Ann <ann@example.com>"), "{plain}");
    }

    #[test]
    fn a_reply_to_a_reply_opens_with_each_level_quoted() {
        // The earlier reply already holds `>` lines, so quoting it again
        // makes them `> >`; the editor must keep both levels.
        let original = "Sounds good.\n\nOn Monday, Ann wrote:\n> Lunch?\n> - soup\n> - salad";
        let quoted = format!("On Tuesday, Bob wrote:\n{}", quote(original));
        let history = RichBody::from_markdown(&quoted);
        let shape: Vec<(u8, String)> = history
            .blocks
            .iter()
            .filter(|b| !b.is_blank())
            .map(|b| (b.quote, b.text()))
            .collect();
        let line = |quote, text: &str| (quote, text.to_string());
        assert_eq!(
            shape,
            [
                line(0, "On Tuesday, Bob wrote:"),
                line(1, "Sounds good."),
                line(1, "On Monday, Ann wrote:"),
                line(2, "Lunch?"),
                line(2, "soup"),
                line(2, "salad"),
            ]
        );
        assert_eq!(RichBody::from_markdown(&history.to_markdown()), history);
    }

    const AS_WRITTEN: [&str; 7] = [
        "15. März um 14 Uhr",
        "2. Mahnung",
        "5*3 and 4*2",
        r"\\server\share",
        "snake_case_name and 1) one",
        "a < b and <b>not bold</b> &amp; more",
        "~~not struck~~ and `ticks` and [x](y)",
    ];

    fn escaped_for_html(line: &str) -> String {
        line.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    #[test]
    fn a_reply_quotes_the_words_as_they_arrived_in_both_parts() {
        for line in AS_WRITTEN {
            let original = message(
                "m1",
                addr(Some("Ann"), "ann@example.com"),
                vec![me()],
                vec![],
            );
            let mut draft = respond(
                ReplyKind::Reply,
                1,
                &[me()],
                &original,
                line,
                None,
                &[],
                &[],
            );
            draft.markdown = "Thanks.".into();
            for rich in [None, Some(RichBody::from_markdown("Thanks."))] {
                draft.rich = rich;
                let (text, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
                assert!(text.contains(&format!("> {line}")), "{line}: {text}");
                assert!(html.contains(&escaped_for_html(line)), "{line}: {html}");
            }
        }
    }

    #[test]
    fn an_unfolded_quote_still_holds_the_words_as_they_arrived() {
        for line in AS_WRITTEN {
            let original = message(
                "m1",
                addr(Some("Ann"), "ann@example.com"),
                vec![me()],
                vec![],
            );
            let mut draft = respond(
                ReplyKind::Reply,
                1,
                &[me()],
                &original,
                line,
                None,
                &[],
                &[],
            );
            draft.markdown = "Thanks.".into();
            // The formatted editor takes the quote as blocks of words.
            let mut formatted = draft.clone();
            formatted.rich = Some(RichBody::from_markdown("Thanks."));
            formatted.unfold();
            let (text, html) = parts(&build_mime(&formatted, 0, "id@example.com").unwrap());
            assert!(text.contains(&format!("> {line}")), "{line}: {text}");
            assert!(html.contains(&escaped_for_html(line)), "{line}: {html}");
            // The Markdown editor shows the escapes the quote carries, and
            // draws the words as they arrived.
            let mut markdown = draft;
            markdown.unfold();
            let (_, html) = parts(&build_mime(&markdown, 0, "id@example.com").unwrap());
            assert!(html.contains(&escaped_for_html(line)), "{line}: {html}");
        }
    }

    /// Whole messages whose indented lines Markdown may read as code.
    const INDENTED: [(&str, &str); 6] = [
        (
            "Run this:\n\n    my_command --flag *.txt",
            "my_command --flag *.txt",
        ),
        ("    C:\\tools\\my_app\n    a_b[0]", "C:\\tools\\my_app"),
        ("See:\n\n\t\tsnake_case = 1", "snake_case = 1"),
        // Indented right under words, or inside an item, it is no code.
        ("Totals\n    *net* of tax", "*net* of tax"),
        ("- one\n\n    *two* of three", "*two* of three"),
        ("Hi\n # note to self", "# note to self"),
    ];

    #[test]
    fn a_reply_quotes_indented_lines_as_they_arrived() {
        for (body, words) in INDENTED {
            let quoted = quote(body);
            let (html, plain) = (
                markdown_to_html(&quoted),
                RichBody::from_markdown(&quoted).to_plain(),
            );
            assert!(html.contains(words), "{quoted}\n{html}");
            assert!(plain.contains(words), "{quoted}\n{plain}");
            assert_eq!(
                requote(&format!("> {}", body.replace('\n', "\n> "))),
                quoted
            );
        }
    }

    #[test]
    fn no_indent_lets_a_senders_markup_into_the_reply() {
        let live = "![x](http://track.example/p.png) [pay](http://bad.example) <img src=y> *b* `c`";
        for before in [
            "",
            "Steps:\n - open the app\n\n",
            "-  wide\n\n",
            "- a\n  - b\n\n",
            "- a\n\n  - b\n\n",
            "> a\n\n",
            " > a\n",
            "> - a\n>\n> ",
            "text\n",
            // Two lines to Markdown, one to Rust.
            "    a\r\r",
            // Not blank to Markdown, though Rust trims them.
            "    a\n\u{a0}\n",
            "    a\n\u{2028}\n",
            "    a\n\u{3000}\n",
            "1. one\n\n",
            "\t- a\n\n",
            "    code\n",
        ] {
            for indent in 0..14 {
                for lead in ["", "\t", ">", "> ", "- ", "\t\t"] {
                    let body = format!("{before}{}{lead}{live}", " ".repeat(indent));
                    let tail = format!("{body}\r\r    y");
                    for body in [body, tail] {
                        for quoted in [
                            quote(&body),
                            requote(&format!("> {}", body.replace('\n', "\n> "))),
                        ] {
                            for event in Parser::new_ext(&quoted, MARKDOWN) {
                                assert!(
                                    !matches!(
                                        event,
                                        Event::Html(_)
                                            | Event::InlineHtml(_)
                                            | Event::Code(_)
                                            | Event::Start(
                                                pulldown_cmark::Tag::Link { .. }
                                                    | pulldown_cmark::Tag::Image { .. }
                                                    | pulldown_cmark::Tag::Emphasis
                                            )
                                    ),
                                    "{body:?} became {quoted:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_reply_says_when_any_address_it_goes_to_is_elsewhere() {
        let original = message(
            "m1",
            addr(Some("Bank"), "a@bank.example"),
            vec![me()],
            vec![],
        );
        let asked = [
            addr(None, "help@bank.example"),
            addr(None, "x@elsewhere.example"),
        ];
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "Hi",
            None,
            &[],
            &asked,
        );
        assert_eq!(
            draft.redirected.map(|(to, _)| to).as_deref(),
            Some("x@elsewhere.example")
        );
    }

    #[test]
    fn a_quote_saved_and_reopened_keeps_the_words_as_they_arrived() {
        for line in AS_WRITTEN {
            let original = message(
                "m1",
                addr(Some("Ann"), "ann@example.com"),
                vec![me()],
                vec![],
            );
            let mut draft = respond(
                ReplyKind::Reply,
                1,
                &[me()],
                &original,
                line,
                None,
                &[],
                &[],
            );
            draft.markdown = "Thanks.".into();
            let (reopened, _) = saved_and_reopened(&draft);
            assert_eq!(reopened.quoted, draft.quoted, "{line}");
        }
    }

    #[test]
    fn a_received_table_keeps_its_shape_through_a_reply() {
        let original_html = "<table><tr><th>Day</th><th>Dish</th></tr>\
                             <tr><td>Mon</td><td>Soup</td></tr></table>";
        let original_text = quoted_body_text(&MessageBody {
            text: Some("DayDish\nMonSoup".into()),
            html: Some(original_html.into()),
            ..Default::default()
        });
        let original = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            &original_text,
            Some(original_html),
            std::slice::from_ref(&original),
            &[],
        );
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        assert!(quoted.contains("> | Day | Dish |"), "{quoted}");
        assert!(quoted.contains("> | Mon | Soup |"), "{quoted}");

        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let plain = parsed.body_text(0).unwrap_or_default();
        assert!(plain.contains("| Mon | Soup |"), "{plain}");
        let html = parsed.body_html(0).unwrap_or_default();
        assert!(html.contains("<blockquote"), "{html}");
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
    }

    /// A sentence written right after a table is not a row of it: the
    /// blank lines around the rows keep the parser from reading it as
    /// one, so the words stay prose through the save and the reopen.
    #[test]
    fn prose_touching_a_quoted_table_stays_prose_through_a_save() {
        let original = message(
            "m3",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "| H |\n| --- |\n| x |\nprose after",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        draft.markdown = "Thanks.".into();
        let (reopened, (text, _)) = saved_and_reopened(&draft);
        assert!(text.contains("> prose after"), "{text}");
        assert!(!text.contains("| prose after |"), "{text}");
        let quoted = reopened.quoted.as_deref().unwrap_or_default();
        assert!(quoted.contains("> prose after"), "{quoted}");
        assert!(!quoted.contains("| prose after |"), "{quoted}");
    }

    /// A table whose rows do not hold the header's width quotes as the
    /// words themselves, escaped: Markdown drops the cells past the width
    /// when it parses, and the words as they arrived are worth more than
    /// the shape.
    #[test]
    fn a_ragged_table_quotes_as_the_words_themselves() {
        let original = message(
            "m4",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "| H1 | H2 |\n| --- | --- |\n| a | b | c-extra |",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        assert!(quoted.contains("\\|"), "{quoted}");
        assert!(quoted.contains("c-extra"), "{quoted}");
    }

    /// Many small tables, each under the parser's own limit, must not add
    /// up to more than the machine can hold.
    #[test]
    fn a_mail_of_lopsided_tables_quotes_as_its_words() {
        let one = format!(
            "{}a\n{}-\n{}\n",
            "a|".repeat(200),
            "-|".repeat(200),
            "a\n".repeat(400)
        );
        let lines = |text: &str| {
            text.lines()
                .map(|line| format!("> {line}"))
                .collect::<Vec<_>>()
        };
        assert!(padding_of(&lines(&one)) > PADDED_CELLS);
        let small = format!(
            "{}a\n{}-\n{}\n",
            "a|".repeat(20),
            "-|".repeat(20),
            "a\n".repeat(40)
        );
        assert!(padding_of(&lines(&small)) < PADDED_CELLS);
        assert!(padding_of(&lines(&small.repeat(50))) > PADDED_CELLS);
        let quoted = quote(&small.repeat(50));
        assert!(
            !RichBody::from_markdown(&quoted)
                .to_html()
                .contains("<table")
        );
        // A real table of any length needs no padding.
        let table = format!("| a | b |\n| - | - |\n{}", "| 1 | 2 |\n".repeat(20_000));
        assert_eq!(padding_of(&lines(&table)), 0);
    }

    /// The Markdown parser counts a no-break or em space before the first
    /// pipe as a cell, so the shape check has to count it too.
    #[test]
    fn a_row_opening_with_a_unicode_space_keeps_its_last_words() {
        let original = message(
            "m-space",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        for space in ['\u{a0}', '\u{2003}'] {
            for last in [
                format!("{space}| 1 | 2 | IMPORTANT"),
                format!("| 1 | 2 | IMPORTANT |{space}"),
            ] {
                let draft = respond(
                    ReplyKind::Reply,
                    1,
                    &[me()],
                    &original,
                    &format!("| a | b | c |\n| - | - | - |\n{last}"),
                    None,
                    std::slice::from_ref(&original),
                    &[],
                );
                let quoted = draft.quoted.as_deref().unwrap_or_default();
                let plain = RichBody::from_markdown(quoted).to_plain();
                assert!(plain.contains("IMPORTANT"), "{last:?}: {plain}");
            }
        }
    }

    /// A row that parts into more cells than the header is ragged even
    /// when the pipe counts agree, since the pipes can part differently.
    /// The table quotes as the words themselves rather than dropping the
    /// cells past the header's width.
    #[test]
    fn a_row_with_extra_cells_quotes_as_the_words_themselves() {
        let original = message(
            "m-cells",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "| a | b |\n| --- | --- |\n| 1 | 2 |\nx | y | z | IMPORTANT",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        assert!(quoted.contains("IMPORTANT"), "{quoted}");
        assert!(quoted.contains('z'), "{quoted}");
        let plain = RichBody::from_markdown(quoted).to_plain();
        assert!(plain.contains("IMPORTANT"), "{plain}");
        assert!(!plain.contains("| x | y |"), "{plain}");
    }

    /// Outer pipes are optional in Markdown, so one table can mix them:
    /// a row written with them holds as many cells as one without.
    #[test]
    fn a_table_with_mixed_outer_pipes_keeps_its_shape() {
        let original = message(
            "m-mixed",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "a | b\n--- | ---\n| 1 | 2 |",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        let plain = RichBody::from_markdown(quoted).to_plain();
        assert!(plain.contains("| a | b |"), "{plain}");
        assert!(plain.contains("| 1 | 2 |"), "{plain}");
    }

    /// Table markup typed by hand in Markdown stays as written: only the
    /// parser's own tables gain the mail's borders.
    #[test]
    fn a_html_table_typed_in_markdown_stays_as_written() {
        let html = markdown_to_html(
            "<table><tr><td>mine</td></tr></table>\n\n| Day | Dish |\n| --- | --- |\n| Mon | Soup |",
        );
        assert!(
            html.contains("<table><tr><td>mine</td></tr></table>"),
            "{html}"
        );
        assert!(html.contains("<table style=\"border-collapse"), "{html}");
    }

    /// The quote of a table comes back from a saved draft exactly as it
    /// went in: the words as they arrived, the shape as it arrived, and
    /// nothing gained by the trip.
    #[test]
    fn a_quoted_table_survives_a_save_and_reopen_as_written() {
        let original = message(
            "m5",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "| Day | Dish |\n| --- | --- |\n| Mon | Soup |",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        draft.markdown = "Thanks.".into();
        let (reopened, _) = saved_and_reopened(&draft);
        assert_eq!(reopened.quoted, draft.quoted);
    }

    #[test]
    fn a_quoted_table_without_outer_pipes_keeps_its_last_cell() {
        let body = "Day | Dish\n--- | ---\nMon | Soup";
        let original = message(
            "m-edge",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            body,
            None,
            std::slice::from_ref(&original),
            &[],
        );
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        let plain = RichBody::from_markdown(quoted).to_plain();
        assert!(plain.contains("> | Day | Dish |"), "{plain}");
        assert!(plain.contains("> | Mon | Soup |"), "{plain}");
    }

    #[test]
    fn a_quoted_table_keeps_its_shape_but_not_its_inline_markup() {
        let body = "| Day | Link |\n| --- | --- |\n| Mon | [label](https://example.test) **bold** ![alt](cid:one) <b>words</b> |";
        let original = message(
            "m6",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            body,
            None,
            std::slice::from_ref(&original),
            &[],
        );
        draft.markdown = "Thanks.".into();
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        let history = RichBody::from_markdown(quoted);
        assert_eq!(
            history
                .blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableRow)
                .count(),
            2,
            "{quoted}"
        );
        assert!(
            history
                .blocks
                .iter()
                .flat_map(|block| &block.spans)
                .all(|span| span.link.is_none() && span.image.is_none()),
            "{quoted}"
        );
        for rich in [None, Some(RichBody::from_markdown("Thanks."))] {
            draft.rich = rich;
            let (_, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
            assert!(html.contains("<table"), "{html}");
            assert!(html.contains("[label](https://example.test)"), "{html}");
            assert!(html.contains("**bold**"), "{html}");
            assert!(html.contains("![alt](cid:one)"), "{html}");
            assert!(html.contains("&lt;b&gt;words&lt;/b&gt;"), "{html}");
            assert!(!html.contains("<a"), "{html}");
            assert!(!html.contains("<img"), "{html}");
            assert!(!html.contains("<b>words</b>"), "{html}");
        }
        let converted = markdown_to_html(&history.to_markdown());
        assert!(converted.contains("<table"), "{converted}");
        assert!(
            converted.contains("[label](https://example.test)"),
            "{converted}"
        );
        assert!(converted.contains("**bold**"), "{converted}");
        assert!(converted.contains("![alt](cid:one)"), "{converted}");
        assert!(
            converted.contains("&lt;b&gt;words&lt;/b&gt;"),
            "{converted}"
        );
        assert!(!converted.contains("<a"), "{converted}");
        assert!(!converted.contains("<img"), "{converted}");
        assert!(!converted.contains("<b>words</b>"), "{converted}");
    }

    #[test]
    fn an_escaped_pipe_in_a_quoted_table_stays_inside_its_cell() {
        let original = message(
            "m7",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "| Day | Note |\n| --- | --- |\n| Mon | a \\| b |",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        let (_, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
        assert!(html.contains("a | b</td>"), "{html}");
        assert_eq!(html.matches("<td").count(), 2, "{html}");
        let markdown = RichBody::from_markdown(draft.quoted.as_deref().unwrap()).to_markdown();
        assert!(markdown.contains("a \\| b"), "{markdown}");
        let converted = markdown_to_html(&markdown);
        assert!(converted.contains("a | b</td>"), "{converted}");
        assert_eq!(converted.matches("<td").count(), 2, "{converted}");
    }

    #[test]
    fn an_ambiguous_escaped_pipe_fails_closed_outside_table_shape() {
        let body = concat!(r"| H |", "\n", r"| --- |", "\n", r"| a \\\| b |");
        let quoted = quote(body);
        let history = RichBody::from_markdown(&quoted);
        assert!(
            !history
                .blocks
                .iter()
                .any(|block| block.kind == BlockKind::TableRow),
            "{quoted}"
        );
        assert!(
            history.to_plain().contains(r"> | a \\\| b |"),
            "{}",
            history.to_plain()
        );
    }

    #[test]
    fn a_delimiter_shaped_data_row_is_not_given_delimiter_grammar() {
        let quoted = quote("| H |\n| --- |\n| --- |\n| x |");
        assert!(quoted.contains("> | \\--- |"), "{quoted}");
    }

    #[test]
    fn requoting_unquoted_pipe_lines_leaves_authored_markdown_as_it_is() {
        let source = "| H |\n| --- |\n| x |";
        assert_eq!(requote(source), source);
    }

    #[test]
    fn a_plain_alternative_still_wins_when_no_real_table_tag_is_there() {
        let body = MessageBody {
            text: Some("plain words".into()),
            html: Some("<div data-table=\"layout\">table in words</div>".into()),
            ..Default::default()
        };
        assert_eq!(body_text(&body), "plain words");
        assert_eq!(quoted_body_text(&body), "plain words");
    }

    #[test]
    fn a_single_column_data_table_still_uses_its_html_shape() {
        let body = MessageBody {
            text: Some("DayMon".into()),
            html: Some("<table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table>".into()),
            ..Default::default()
        };
        assert_eq!(body_text(&body), "DayMon");
        assert_eq!(quoted_body_text(&body), "| Day |\n| --- |\n| Mon |");
    }

    #[test]
    fn a_layout_table_does_not_replace_a_plain_alternative() {
        let body = MessageBody {
            text: Some("Hello\n\nGoodbye".into()),
            html: Some(
                "<table role=\"presentation\"><tr><td><p>Hello</p><p>Goodbye</p></td></tr></table>"
                    .into(),
            ),
            ..Default::default()
        };
        assert_eq!(body_text(&body), "Hello\n\nGoodbye");
        assert_eq!(quoted_body_text(&body), "Hello\n\nGoodbye");
    }

    #[test]
    fn a_reply_goes_to_the_sender_and_quotes_them() {
        let first = message(
            "m1",
            me(),
            vec![addr(Some("Ann"), "ann@example.com")],
            vec![],
        );
        let second = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let thread = [first, second.clone()];
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &second,
            "Noon works.\n\nSee you",
            None,
            &thread,
            &[],
        );
        assert_eq!(draft.to, vec![addr(Some("Ann"), "ann@example.com")]);
        assert!(draft.cc.is_empty());
        assert_eq!(draft.subject, "Re: Lunch plans");
        // The quote waits folded under the words, out of the body.
        assert_eq!(draft.markdown, "\n\n");
        let quoted = draft.quoted.as_deref().unwrap_or_default();
        assert!(
            quoted.contains("Ann wrote:\n> Noon works.\n>\n> See you"),
            "{quoted}"
        );
        assert_eq!(draft.in_reply_to.as_deref(), Some("<m2@mail.example.com>"));
        assert_eq!(
            draft.references,
            ["<m1@mail.example.com>", "<m2@mail.example.com>"]
        );
        assert_eq!(draft.thread_id.as_deref(), Some("t1"));
    }

    #[test]
    fn a_reply_from_another_account_keeps_reply_headers_but_not_a_foreign_thread() {
        let original = message("m2", addr(None, "ann@example.com"), vec![me()], vec![]);
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "hello",
            None,
            &[],
            &[],
        );
        draft.use_account(2, addr(None, "work@example.com"));
        assert_eq!(draft.account_id, 2);
        assert_eq!(draft.from.email, "work@example.com");
        assert_eq!(draft.in_reply_to.as_deref(), Some("<m2@mail.example.com>"));
        assert_eq!(draft.references, ["<m2@mail.example.com>"]);
        assert!(draft.thread_id.is_none());
        assert_eq!(draft.to, [addr(None, "ann@example.com")]);
    }

    #[test]
    fn keeping_the_account_keeps_its_provider_thread() {
        let original = message("m2", addr(None, "ann@example.com"), vec![me()], vec![]);
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "hello",
            None,
            &[],
            &[],
        );
        draft.use_account(1, me());
        assert_eq!(draft.thread_id.as_deref(), Some("t1"));
    }

    fn shop_message() -> MessageMeta {
        message(
            "m1",
            addr(Some("Shop"), "noreply@shop.example"),
            vec![me()],
            vec![addr(Some("Cy"), "cy@example.com")],
        )
    }

    #[test]
    fn a_reply_goes_to_the_reply_to_address_and_says_so() {
        let ask = [addr(Some("Sam"), "customer@example.org")];
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &shop_message(),
            "x",
            None,
            &[],
            &ask,
        );
        assert_eq!(draft.to, ask);
        assert_eq!(
            draft.redirected,
            Some(("customer@example.org".into(), "Shop".into()))
        );
        assert!(draft.quoted.unwrap().contains("Shop wrote:"));
    }

    #[test]
    fn reply_all_puts_the_reply_to_address_in_to_and_keeps_the_rest() {
        let ask = [addr(None, "customer@example.org")];
        let draft = respond(
            ReplyKind::ReplyAll,
            1,
            &[me()],
            &shop_message(),
            "x",
            None,
            &[],
            &ask,
        );
        assert_eq!(draft.to, ask);
        assert_eq!(draft.cc, [addr(Some("Cy"), "cy@example.com")]);
    }

    #[test]
    fn the_redirect_is_said_only_while_the_address_is_a_recipient() {
        let asked = ("customer@example.org".to_string(), "Shop".to_string());
        assert_eq!(
            redirect_line(Some(&asked), ["cy@example.com", "Customer@example.org"]).as_deref(),
            Some("Replies to this message go to customer@example.org, not to Shop.")
        );
        assert_eq!(redirect_line(Some(&asked), ["cy@example.com"]), None);
        assert_eq!(redirect_line(None, ["customer@example.org"]), None);
    }

    #[test]
    fn a_reply_to_on_the_senders_domain_is_not_announced() {
        let ask = [addr(None, "help@SHOP.example")];
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &shop_message(),
            "x",
            None,
            &[],
            &ask,
        );
        assert_eq!(draft.to, ask);
        assert_eq!(draft.redirected, None);
    }

    #[test]
    fn a_reply_to_that_names_no_usable_address_or_only_you_goes_to_the_sender() {
        for ask in [vec![], vec![addr(None, "not an address")], vec![me()]] {
            let draft = respond(
                ReplyKind::Reply,
                1,
                &[me()],
                &shop_message(),
                "x",
                None,
                &[],
                &ask,
            );
            assert_eq!(draft.to, [addr(Some("Shop"), "noreply@shop.example")]);
            assert_eq!(draft.redirected, None);
        }
    }

    #[test]
    fn replying_to_your_own_message_ignores_its_reply_to() {
        let sent = message("m1", me(), vec![addr(None, "bob@example.com")], vec![]);
        let ask = [addr(None, "elsewhere@example.org")];
        let draft = respond(ReplyKind::Reply, 1, &[me()], &sent, "hi", None, &[], &ask);
        assert_eq!(draft.to, [addr(None, "bob@example.com")]);
    }

    #[test]
    fn replying_to_your_own_message_goes_to_its_recipients() {
        let sent = message("m1", me(), vec![addr(None, "bob@example.com")], vec![]);
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &sent,
            "hi",
            None,
            std::slice::from_ref(&sent),
            &[],
        );
        assert_eq!(draft.to, vec![addr(None, "bob@example.com")]);
    }

    #[test]
    fn reply_all_drops_you_and_duplicates() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![
                addr(None, "DANA@example.com"),
                addr(Some("Bob"), "bob@example.com"),
            ],
            vec![
                addr(None, "ann@example.com"),
                addr(Some("Cy"), "cy@example.com"),
            ],
        );
        let draft = respond(
            ReplyKind::ReplyAll,
            1,
            &[me()],
            &original,
            "x",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        assert_eq!(
            draft.to,
            vec![
                addr(Some("Ann"), "ann@example.com"),
                addr(Some("Bob"), "bob@example.com")
            ]
        );
        assert_eq!(draft.cc, vec![addr(Some("Cy"), "cy@example.com")]);
    }

    fn sales() -> Address {
        addr(Some("Sales"), "sales@example.com")
    }

    fn identity(account: AccountId, email: &str, signature: &str, default: bool) -> Identity {
        Identity {
            suffixes: Suffixes::default(),
            account_id: account,
            account_email: format!("own{account}@example.com"),
            address: addr(None, email),
            signature: signature.to_string(),
            default,
            masks: false,
        }
    }

    #[test]
    fn the_site_is_the_first_recipients_domain() {
        let to = [
            addr(None, "hello@Allotment-Supplies.example"),
            addr(None, "x@other.example"),
        ];
        assert_eq!(masked_site(&to), "allotment-supplies.example");
    }

    #[test]
    fn no_recipient_gives_no_site() {
        assert_eq!(masked_site(&[addr(None, "half typed")]), "");
    }

    #[test]
    fn a_draft_from_a_masked_address_keeps_it() {
        let mut fastmail = identity(1, "dana@fastmail.example", "", true);
        fastmail.masks = true;
        let from = addr(Some("Dana"), "tern.quill@fastmail.example");
        let kept = kept_mask(std::slice::from_ref(&fastmail), &fastmail, &from, None);
        assert_eq!(
            kept.map(|a| a.email),
            Some("tern.quill@fastmail.example".to_string())
        );
    }

    #[test]
    fn a_draft_from_one_of_the_accounts_addresses_has_no_mask() {
        let mut fastmail = identity(1, "dana@fastmail.example", "", true);
        fastmail.masks = true;
        let mut alias = identity(1, "dana@home.example", "", false);
        alias.masks = true;
        // The From row opened on the alias, the address this account last
        // sent from, while the new draft still names the account's own.
        let from = addr(None, "Dana@Fastmail.example");
        assert_eq!(
            kept_mask(&[fastmail, alias.clone()], &alias, &from, None),
            None
        );
    }

    #[test]
    fn an_account_without_masks_keeps_no_mask() {
        let plain = identity(1, "dana@example.com", "", true);
        let from = addr(None, "someone.else@example.com");
        assert_eq!(
            kept_mask(std::slice::from_ref(&plain), &plain, &from, None),
            None
        );
    }

    #[test]
    fn a_masked_address_becomes_the_sender() {
        let mut identity = identity(1, "me@fastmail.com", "", true);
        identity.masks = true;
        let masked = Address {
            name: Some("Me".into()),
            email: "kite.fern@fastmail.com".into(),
        };
        let sending = sender_with_mask(&identity, Some(&masked));
        assert_eq!(sending.address.email, "kite.fern@fastmail.com");
        assert_eq!(sending.account_id, 1);
        let plain = sender_with_mask(&identity, None);
        assert_eq!(plain.address.email, "me@fastmail.com");
    }

    #[test]
    fn a_reply_to_a_masked_address_comes_from_it() {
        let senders = vec![SendAsAddress {
            email: "dana@fastmail.example".into(),
            name: Some("Dana".into()),
            default: true,
            ..Default::default()
        }];
        let original = message(
            "m1",
            addr(None, "orders@kites.example"),
            vec![addr(None, "Tern.Quill@fastmail.example")],
            vec![addr(None, "cy@example.com")],
        );
        let masked = |email: &str| email.eq_ignore_ascii_case("tern.quill@fastmail.example");
        let mine = reply_addresses(&senders, &original, &[], masked);
        let draft = respond(ReplyKind::ReplyAll, 1, &mine, &original, "", None, &[], &[]);
        assert_eq!(
            draft.from,
            addr(Some("Dana"), "Tern.Quill@fastmail.example")
        );
        assert_eq!(draft.to, vec![addr(None, "orders@kites.example")]);
        assert_eq!(draft.cc, vec![addr(None, "cy@example.com")]);
    }

    #[test]
    fn a_draft_from_an_address_the_masked_list_lacks_keeps_no_mask() {
        let mut fastmail = identity(1, "dana@fastmail.example", "", true);
        fastmail.masks = true;
        let from = addr(None, "someone.else@example.com");
        assert_eq!(
            kept_mask(
                std::slice::from_ref(&fastmail),
                &fastmail,
                &from,
                Some(false)
            ),
            None
        );
        let listed = kept_mask(
            std::slice::from_ref(&fastmail),
            &fastmail,
            &from,
            Some(true),
        );
        assert_eq!(
            listed.map(|a| a.email),
            Some("someone.else@example.com".to_string())
        );
    }

    #[test]
    fn a_reply_comes_from_the_address_it_was_written_to() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![sales()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me(), sales()],
            &original,
            "x",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        assert_eq!(draft.from, sales());
        // Neither of the account's own addresses belongs in the answer.
        assert_eq!(draft.to, vec![addr(Some("Ann"), "ann@example.com")]);
    }

    #[test]
    fn delivery_headers_choose_only_an_allowed_sender_and_to_cc_still_win() {
        let senders = vec![
            SendAsAddress {
                email: me().email,
                default: true,
                ..Default::default()
            },
            SendAsAddress {
                email: sales().email,
                suffixes: Suffixes {
                    plus: true,
                    dot: false,
                },
                ..Default::default()
            },
        ];
        let mut original = message(
            "m1",
            addr(None, "news@example.net"),
            vec![addr(None, "list@example.net")],
            vec![],
        );
        for (delivery, expected) in [
            (vec!["stranger@example.com".into()], me().email),
            (vec![sales().email], sales().email),
            (
                vec!["sales+news@example.com".into()],
                "sales+news@example.com".into(),
            ),
            (
                vec!["stranger@example.com".into(), sales().email],
                sales().email,
            ),
        ] {
            let mine = reply_addresses(&senders, &original, &delivery, |_| false);
            for kind in [ReplyKind::Reply, ReplyKind::ReplyAll] {
                let draft = respond(kind, 1, &mine, &original, "text", None, &[], &[]);
                assert_eq!(draft.from.email, expected);
                assert!(
                    !draft
                        .to
                        .iter()
                        .chain(&draft.cc)
                        .any(|a| a.email == expected)
                );
                assert_eq!(draft.to[0].email, "news@example.net");
            }
        }
        original.cc = vec![me()];
        let mine = reply_addresses(&senders, &original, &[sales().email], |_| false);
        assert_eq!(
            respond(ReplyKind::Reply, 1, &mine, &original, "", None, &[], &[])
                .from
                .email,
            me().email
        );
    }

    #[test]
    fn a_reply_to_a_list_falls_back_to_the_first_address() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![addr(None, "list@example.com")],
            vec![],
        );
        let draft = respond(
            ReplyKind::Reply,
            1,
            &[me(), sales()],
            &original,
            "x",
            None,
            std::slice::from_ref(&original),
            &[],
        );
        assert_eq!(draft.from, me());
    }

    #[test]
    fn an_alias_in_cc_still_picks_the_sender() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![addr(None, "team@example.com")],
            vec![addr(None, "SALES@example.com")],
        );
        assert_eq!(
            reply_from(&[me(), sales()], &original),
            Some(&sales()),
            "an alias copied in is still the address to answer from"
        );
    }

    #[test]
    fn suffix_replies_keep_the_full_address_and_leave_us_out_of_reply_all() {
        let senders = vec![SendAsAddress {
            email: "user@second.example".into(),
            name: Some("Our Name".into()),
            suffixes: Suffixes {
                plus: true,
                dot: true,
            },
            ..Default::default()
        }];
        for suffix in ["+Shop", ".Shop"] {
            let email = format!("user{suffix}@second.example");
            let original = message(
                "m1",
                addr(None, "ann@example.com"),
                vec![addr(Some("Untrusted Name"), &email)],
                vec![
                    addr(None, "user+copy@second.example"),
                    addr(None, "cy@example.com"),
                ],
            );
            let mine = reply_addresses(&senders, &original, &[], |_| false);
            let draft = respond(
                ReplyKind::ReplyAll,
                1,
                &mine,
                &original,
                "hello",
                None,
                &[],
                &[],
            );
            assert_eq!(draft.from, addr(Some("Our Name"), &email));
            assert_eq!(draft.to, vec![addr(None, "ann@example.com")]);
            assert_eq!(draft.cc, vec![addr(None, "cy@example.com")]);
            let raw = build_mime(&draft, 0, "id@example.com").unwrap();
            let from = mailrs_mime::parts(&raw)
                .unwrap()
                .header("From")
                .unwrap()
                .to_string();
            assert_eq!(parse_recipients(&from), vec![draft.from.clone()]);
            let reopened: Draft =
                serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
            let mut identities = vec![identity(1, "user@second.example", "", true)];
            identities[0].suffixes = senders[0].suffixes;
            let selected = opening_identity(&identities, 1, &reopened.from, None).unwrap();
            let base = &identities[selected];
            let suffix = base
                .suffixes
                .suffix(&base.address.email, &reopened.from.email)
                .unwrap();
            assert_eq!(
                base.suffixes.address(&base.address, suffix).unwrap().email,
                email
            );
        }
    }

    #[test]
    fn a_suffix_in_cc_is_ours_but_a_similar_address_elsewhere_is_not() {
        let senders = vec![SendAsAddress {
            email: "user@example.com".into(),
            suffixes: Suffixes {
                plus: true,
                dot: false,
            },
            ..Default::default()
        }];
        let original = message(
            "m1",
            addr(None, "ann@example.com"),
            vec![addr(None, "user+shop@other.example")],
            vec![
                addr(None, "user+shop@example.com"),
                addr(None, "user.shop@example.com"),
            ],
        );
        let mine = reply_addresses(&senders, &original, &[], |_| false);
        let draft = respond(ReplyKind::ReplyAll, 1, &mine, &original, "", None, &[], &[]);
        assert_eq!(draft.from.email, "user+shop@example.com");
        assert!(
            draft
                .to
                .iter()
                .any(|a| a.email == "user+shop@other.example")
        );
        assert_eq!(draft.cc[0].email, "user.shop@example.com");
    }

    #[test]
    fn reopening_a_suffix_uses_the_closest_base_in_its_account() {
        let mut identities = vec![
            identity(1, "user@example.com", "", true),
            identity(1, "user.shop@example.com", "Shop", false),
            identity(2, "user.shop@example.com", "Other", false),
        ];
        for identity in &mut identities {
            identity.suffixes = Suffixes {
                dot: true,
                plus: true,
            };
        }
        let from = addr(None, "user.shop+order@example.com");
        assert_eq!(opening_identity(&identities, 1, &from, None), Some(1));
        assert_eq!(opening_identity(&identities, 2, &from, None), Some(2));
        assert_eq!(opening_identity(&identities, 3, &from, None), None);
    }

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(String::from).collect()
    }

    /// `lines` with `change` made to them.
    fn changed(mut lines: Vec<String>, change: LineChange) -> String {
        lines.splice(change.first..change.first + change.removed, change.lines);
        lines.join("\n")
    }

    #[test]
    fn signature_tokens_use_the_full_sender_and_keep_markdown() {
        for (email, target) in [
            ("user+Shop@domain.example", "user%2BShop@domain.example"),
            ("user.shop@domain.example", "user.shop@domain.example"),
            ("a*b_c@domain.example", "a*b_c@domain.example"),
            ("sales#shop@example.com", "sales%23shop@example.com"),
            ("sales?shop@example.com", "sales%3Fshop@example.com"),
            ("sales%shop@example.com", "sales%25shop@example.com"),
            ("random-mask@domain.example", "random-mask@domain.example"),
        ] {
            let template =
                "**Dana**\n<email>\n[Email](mailto:<email>) · [Website](https://<domain>)";
            let expanded = expand_signature(template, email);
            for html in [
                markdown_to_html(&expanded),
                RichBody::from_markdown(&expanded).to_html(),
            ] {
                assert!(html.contains("<strong>Dana</strong>"), "{html}");
                assert!(html.contains(email), "{html}");
                assert!(html.contains(&format!("mailto:{target}")), "{html}");
                assert!(
                    html.contains(&format!("https://{}", email.split_once('@').unwrap().1)),
                    "{html}"
                );
                assert!(!html.contains("&lt;email&gt;"));
            }
        }
        assert_eq!(
            expand_signature("Unknown <name>", "me@example.com"),
            "Unknown <name>"
        );
        assert_eq!(expand_signature("", "me@example.com"), "");
    }

    #[test]
    fn signature_tokens_in_code_keep_the_address_literal() {
        for email in ["me+shop@example.com", "a`b@example.com"] {
            for template in ["`<email>`", "```\n<email>\n<domain>\n```"] {
                let expanded = expand_signature(template, email);
                for html in [
                    markdown_to_html(&expanded),
                    RichBody::from_markdown(&expanded).to_html(),
                ] {
                    assert!(html.contains(email), "{html}");
                    assert!(!html.contains("\\"), "{html}");
                }
            }
        }
    }

    #[test]
    fn rich_signatures_change_without_touching_words_quotes_or_manual_styles() {
        let old = expand_signature("**Dana**\n[Email](mailto:<email>)", "me@example.com");
        let new = expand_signature("**Dana**\n[Email](mailto:<email>)", "me+shop@example.com");
        for quote in ["", "\n\nOn Monday, Ann wrote:\n> Hello"] {
            let text = format!("My *own* words.\n\n-- \n{old}{quote}");
            let body = RichBody::from_markdown(&text);
            let (first, removed, replacement) =
                rich_signature_change(body.blocks.iter().cloned(), &old, &new, true).unwrap();
            let mut changed = body.clone();
            changed
                .blocks
                .splice(first..first + removed, replacement.blocks);
            assert_eq!(changed.blocks[0], body.blocks[0]);
            assert!(changed.to_html().contains("mailto:me%2Bshop@example.com"));
            assert_eq!(
                changed.blocks.last().unwrap().kind,
                body.blocks.last().unwrap().kind
            );
            assert!(
                rich_signature_change(changed.blocks.iter().cloned(), &old, &new, true).is_none()
            );
            let mut edited = body.clone();
            edited.blocks[first + 1].spans[0].style.italic = true;
            assert!(
                rich_signature_change(edited.blocks.iter().cloned(), &old, &new, true).is_none()
            );
            edited.blocks[first + 1].spans[0].text.push_str(" edited");
            assert!(
                rich_signature_change(edited.blocks.iter().cloned(), &old, &new, true).is_none()
            );
        }
    }

    #[test]
    fn rich_signature_blocks_follow_the_sender() {
        for template in [
            "# <email>",
            "- <email>\n- <domain>",
            "```\n<email>\n```",
            "| Sender |\n| --- |\n| <email> |",
        ] {
            let old = expand_signature(template, "me@example.com");
            let new = expand_signature(template, "me+shop@example.com");
            let body = RichBody::from_markdown(&with_signature("Hello", &old, true));
            assert!(
                rich_signature_change(body.blocks.iter().cloned(), &old, &new, true).is_some(),
                "{template}"
            );
        }
    }

    #[test]
    fn a_swapped_rich_signature_keeps_the_words_and_the_quote() {
        let typed = "Hello\n\nOn Monday, Ann wrote:\n> Original message";
        let body = RichBody::from_markdown(&with_signature(typed, "Ann Lee", true));
        let swapped = swap_rich_signature(&body, "Ann Lee", "Bo Peep", true).expect("it changes");
        assert_eq!(
            swapped,
            RichBody::from_markdown(&with_signature(typed, "Bo Peep", true))
        );
        assert_eq!(
            swap_rich_signature(&body, "Cy", "Bo Peep", true),
            None,
            "an edited one stays"
        );
    }

    #[test]
    fn a_blockquote_signature_changes_and_disappears_before_history() {
        let old = expand_signature("> <email>\n> **Sales**", "me@example.com");
        let new = expand_signature("> <email>\n> **Sales**", "me+shop@example.com");
        for history in ["", "\n\nOn Monday, Ann wrote:\n> Original message"] {
            let body = RichBody::from_markdown(&format!(
                "{}{}",
                with_signature("My words", &old, true),
                history
            ));
            for replacement in [&new[..], ""] {
                let (first, removed, added) =
                    rich_signature_change(body.blocks.iter().cloned(), &old, replacement, true)
                        .unwrap();
                let mut changed = body.clone();
                changed.blocks.splice(first..first + removed, added.blocks);
                assert_eq!(changed.blocks[0], body.blocks[0]);
                assert!(!changed.to_plain().contains("me@example.com"));
                if !replacement.is_empty() {
                    assert!(changed.to_plain().contains("me+shop@example.com"));
                }
                if !history.is_empty() {
                    assert_eq!(changed.blocks.last(), body.blocks.last());
                    assert!(changed.to_plain().contains("On Monday, Ann wrote:"));
                }
                let mut edited = body.clone();
                edited.blocks[first + removed - 1].spans[0]
                    .text
                    .push_str(" edited");
                assert!(rich_signature_change(edited.blocks, &old, replacement, true).is_none());
            }
        }
    }

    #[test]
    fn markdown_blockquote_signatures_change_and_disappear() {
        let old = "> me@example.com\n> **Sales**";
        let new = "> me+shop@example.com\n> **Sales**";
        for history in ["", "\n\nOn Monday, Ann wrote:\n> Original message"] {
            let body = format!("{}{}", with_signature("My words", old, true), history);
            for replacement in [new, ""] {
                let changed = restyle_signature(&body, old, replacement, true);
                assert!(changed.starts_with("My words"));
                assert!(!changed.contains("me@example.com"));
                assert!(changed.ends_with(history));
                if !replacement.is_empty() {
                    assert!(changed.contains(new));
                }
            }
            let edited = body.replace("**Sales**", "**Personal**");
            assert_eq!(restyle_signature(&edited, old, new, true), edited);
        }
    }

    #[test]
    fn changing_a_signature_does_not_read_the_rest_of_the_history() {
        for old in ["", "Dana", "> Dana\n> Sales", "# Dana\n\n> Sales"] {
            let prefix = RichBody::from_markdown(&format!(
                "{}\n\nOn Monday, Ann wrote:\n> First history line",
                with_signature("My words", old, true)
            ));
            let unread_history = std::iter::from_fn(|| -> Option<Block> {
                panic!("signature replacement read past the first history block");
            });
            assert!(
                rich_signature_change(
                    prefix.blocks.into_iter().chain(unread_history),
                    old,
                    "New signature",
                    true
                )
                .is_some()
            );
        }
    }

    #[test]
    fn rich_signatures_can_be_disabled_and_added_again() {
        let old = "**Dana**";
        let body = RichBody::from_markdown(&with_signature("Hello", old, true));
        let (first, removed, replacement) =
            rich_signature_change(body.blocks.iter().cloned(), old, "", true).unwrap();
        let mut changed = body.clone();
        changed
            .blocks
            .splice(first..first + removed, replacement.blocks);
        assert!(!changed.to_html().contains("Dana"));
        let (first, removed, replacement) =
            rich_signature_change(changed.blocks.iter().cloned(), "", old, true).unwrap();
        changed
            .blocks
            .splice(first..first + removed, replacement.blocks);
        assert!(changed.to_html().contains("<strong>Dana</strong>"));
        assert_eq!(changed.blocks[0], body.blocks[0]);
    }

    #[test]
    fn a_signature_swap_touches_only_the_signature_lines() {
        let body = "Hi Ann,\n\nMonday works.\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi";
        let change = signature_change(&lines(body), "Dana", "Dana Reyes\nSales", true).unwrap();
        assert_eq!(
            change,
            LineChange {
                first: 5,
                removed: 1,
                lines: vec!["Dana Reyes".into(), "Sales".into()],
            }
        );
        assert_eq!(
            changed(lines(body), change),
            restyle_signature(body, "Dana", "Dana Reyes\nSales", true)
        );
    }

    #[test]
    fn a_signature_comes_and_goes_as_whole_lines() {
        for (body, old, new) in [
            ("Hi\n\nOn Monday, Ann wrote:\n> hi", "", "Dana"),
            ("Hi\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi", "Dana", ""),
            ("Hi", "", "Dana"),
            ("Hi\n\n-- \nDana", "Dana", ""),
            // The rich buffer loses the space after the dashes.
            ("Hi\n\n--\nDana", "Dana", "Sales"),
        ] {
            let change = signature_change(&lines(body), old, new, true).unwrap();
            assert_eq!(
                changed(lines(body), change),
                restyle_signature(body, old, new, true),
                "{body:?}"
            );
        }
    }

    #[test]
    fn an_edited_signature_is_left_alone() {
        let body = "Hi\n\n-- \nDana, who rewrote this";
        assert_eq!(signature_change(&lines(body), "Dana", "Sales", true), None);
    }

    #[test]
    fn the_composer_opens_on_the_address_the_draft_names() {
        let identities = [
            identity(1, "dana@example.com", "", true),
            identity(1, "sales@example.com", "", false),
        ];
        let from = addr(None, "SALES@example.com");
        assert_eq!(opening_identity(&identities, 1, &from, None), Some(1));
    }

    #[test]
    fn a_new_message_opens_on_the_address_the_account_last_used() {
        let identities = [
            identity(1, "dana@example.com", "", true),
            identity(1, "sales@example.com", "", false),
        ];
        let blank = addr(None, "");
        assert_eq!(
            opening_identity(&identities, 1, &blank, Some("sales@example.com")),
            Some(1)
        );
        // With nothing remembered, Gmail's own default wins.
        assert_eq!(opening_identity(&identities, 1, &blank, None), Some(0));
    }

    #[test]
    fn the_from_row_only_offers_the_drafts_own_account() {
        let identities = [
            identity(1, "dana@example.com", "", false),
            identity(2, "other@example.com", "", true),
            identity(2, "alias@example.com", "", false),
        ];
        let blank = addr(None, "");
        assert_eq!(opening_identity(&identities, 2, &blank, None), Some(1));
        assert_eq!(opening_identity(&identities, 9, &blank, None), None);
    }

    #[test]
    fn the_signature_follows_the_address() {
        // What the writer typed sits above the block, as it does once they
        // start answering.
        let typed = "Thanks Ann.\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi";
        assert_eq!(
            restyle_signature(typed, "Dana", "Dana, Sales", true),
            "Thanks Ann.\n\n-- \nDana, Sales\n\nOn Monday, Ann wrote:\n> hi"
        );
        let signed = with_signature("\n\nOn Monday, Ann wrote:\n> hi", "Dana", true);
        let swapped = restyle_signature(&signed, "Dana", "Dana, Sales", true);
        assert_eq!(
            swapped,
            "\n\n-- \nDana, Sales\n\nOn Monday, Ann wrote:\n> hi"
        );
        // And back again, so switching twice leaves no trail.
        assert_eq!(
            restyle_signature(&swapped, "Dana, Sales", "Dana", true),
            signed
        );
    }

    #[test]
    fn an_address_with_no_signature_gains_and_loses_one() {
        // The signature goes below what was typed and above any quote.
        assert_eq!(restyle_signature("", "", "Dana", true), "\n\n-- \nDana");
        assert_eq!(restyle_signature("\n\n-- \nDana", "Dana", "", true), "");
        assert_eq!(
            restyle_signature("Hi Ann\n\nOn Monday, Ann wrote:\n> hi", "", "Dana", true),
            "Hi Ann\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi"
        );
    }

    #[test]
    fn the_signature_survives_the_trip_through_the_rich_body() {
        // In rich text the composer reads the body back as Markdown before
        // swapping, so the block has to come out of that round trip intact,
        // trailing space and all.
        let signed = with_signature("\n\nOn Monday, Ann wrote:\n> hi", "Dana", true);
        let round_tripped = crate::richtext::RichBody::from_markdown(&signed).to_markdown();
        let swapped = restyle_signature(&round_tripped, "Dana", "Dana, Sales", true);
        assert!(
            swapped.contains("\n\n-- \nDana, Sales"),
            "{swapped:?} came from {round_tripped:?}"
        );
        assert!(swapped.contains("> hi"));
    }

    #[test]
    fn a_signature_someone_edited_is_left_alone() {
        // Losing a rewritten sign-off to a dropdown would be worse than
        // showing the wrong one, so an edited block stays put.
        let edited = "\n\n-- \nDana (on leave)\n\nOn Monday, Ann wrote:\n> hi";
        assert_eq!(restyle_signature(edited, "Dana", "Sales", true), edited);
    }

    #[test]
    fn prefixes_are_not_doubled() {
        let mut original = message("m1", addr(None, "a@example.com"), vec![], vec![]);
        original.subject = "RE: Budget".into();
        assert_eq!(
            respond(ReplyKind::Reply, 1, &[me()], &original, "", None, &[], &[]).subject,
            "RE: Budget"
        );
        original.subject = "Fw: Budget".into();
        assert_eq!(
            respond(
                ReplyKind::Forward,
                1,
                &[me()],
                &original,
                "",
                None,
                &[],
                &[]
            )
            .subject,
            "Fw: Budget"
        );
    }

    #[test]
    fn a_forward_starts_a_new_thread_with_the_original_inline() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let draft = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            "Menu attached.",
            None,
            &[],
            &[],
        );
        assert!(draft.to.is_empty());
        assert_eq!(draft.subject, "Fwd: Lunch plans");
        // The writer starts on an empty page; the original travels beside it.
        assert!(draft.markdown.trim().is_empty());
        let forwarded = draft.forwarded.as_ref().unwrap();
        assert_eq!(forwarded.from, "Ann <ann@example.com>");
        assert_eq!(forwarded.text, "Menu attached.");
        assert!(
            forwarded
                .to_plain()
                .contains("From: Ann <ann@example.com>\n")
        );
        assert!(forwarded.to_plain().ends_with("Menu attached."));
        assert!(draft.in_reply_to.is_none() && draft.thread_id.is_none());
    }

    #[test]
    fn a_forwarded_html_message_goes_out_as_it_arrived() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        // A newsletter: a table, a heading, an asterisk, a line of dashes.
        // Read as Markdown and written back out, none of it survives.
        let html = "<table><tr><td><h1>Sale *now* on</h1></td></tr></table>\
                    <p>Terms apply</p>";
        let text = "Sale *now* on\n-------------\n# Terms apply";
        let mut draft = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            text,
            Some(html),
            &[],
            &[],
        );
        draft.to = vec![addr(None, "bob@example.com")];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let sent = parsed.body_html(0).unwrap();
        assert!(sent.contains("<table>"), "the table is still a table");
        assert!(sent.contains("<h1>Sale *now* on</h1>"), "and the heading");
        assert!(sent.contains("---------- Forwarded message ----------"));
        assert!(sent.contains("<b>From:</b> Ann &lt;ann@example.com&gt;"));
        let plain = parsed.body_text(0).unwrap();
        assert!(plain.contains("Sale *now* on"));
    }

    /// The request that leaves a mailing list carries the sender's words,
    /// so they go out as the text they are, never read as Markdown or
    /// HTML.
    #[test]
    fn a_list_request_goes_out_as_plain_text_only() {
        let body = "Hi,\n\n<a href=\"https://elsewhere.example/\">Open</a> **now**";
        let draft = request_draft(
            Draft::new(1, me()),
            "leave@news.example",
            "Remove me".into(),
            body.into(),
        )
        .expect("one address");
        let raw = build_request(&draft, 0, "id@example.com").expect("built");
        let parsed = MessageParser::default().parse(&raw).expect("parsed");

        assert_eq!(parsed.parts().len(), 1, "{}", String::from_utf8_lossy(&raw));
        let kind = parsed.content_type().expect("a content type");
        assert_eq!((kind.ctype(), kind.subtype()), ("text", Some("plain")));
        let sent = parsed
            .body_text(0)
            .expect("a text body")
            .replace("\r\n", "\n");
        assert_eq!(sent, body);
        assert_eq!(parsed.subject(), Some("Remove me"));
        let to = parsed
            .to()
            .expect("a To list")
            .mailboxes()
            .collect::<Vec<_>>();
        assert_eq!(to.len(), 1);
        assert_eq!(to[0].address(), Some("leave@news.example"));
        assert!(!String::from_utf8_lossy(&raw).contains("text/html"));
    }

    #[test]
    fn a_list_request_to_more_than_one_address_is_refused() {
        for to in [
            "a@list.example, b@corp.example",
            "a@list.example;b@corp.example",
            "",
            "not an address",
        ] {
            assert!(
                request_draft(Draft::new(1, me()), to, "s".into(), "b".into()).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn a_forwarded_text_message_keeps_its_line_breaks_and_punctuation() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let text = "Line one\nLine two\n-------------\n# Not a heading\n* Not a bullet";
        let mut draft = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            text,
            None,
            &[],
            &[],
        );
        draft.to = vec![addr(None, "bob@example.com")];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let sent = MessageParser::default()
            .parse(&raw)
            .unwrap()
            .body_html(0)
            .unwrap()
            .to_string();
        assert!(sent.contains("# Not a heading"), "{sent}");
        assert!(sent.contains("* Not a bullet"), "{sent}");
        assert!(!sent.contains("<h1>"), "a hash in mail is a hash");
        assert!(
            !sent.contains("<li dir=\"auto\">"),
            "an asterisk in mail is an asterisk"
        );
    }

    #[test]
    fn a_saved_forward_reopens_with_the_original_still_whole() {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let html = "<table><tr><td>Sale</td></tr></table>";
        let mut draft = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            "Sale",
            Some(html),
            &[],
            &[],
        );
        draft.to = vec![addr(None, "bob@example.com")];
        draft.markdown = "Thought you would want this.".into();
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let saved = MessageBody {
            html: Some(parsed.body_html(0).unwrap().to_string()),
            text: Some(parsed.body_text(0).unwrap().to_string()),
            ..Default::default()
        };
        let mut reopened = Draft::new(1, me());
        reopened.take_body(&saved);
        assert!(reopened.markdown.contains("Thought you would want this."));
        assert!(!reopened.markdown.contains("Forwarded message"));
        let forwarded = reopened.forwarded.as_ref().expect("the forward came back");
        assert_eq!(forwarded.from, "Ann <ann@example.com>");
        assert_eq!(forwarded.subject, "Lunch plans");
        assert!(forwarded.to_html().contains("<table>"));

        // And sending the reopened draft writes the same message again.
        reopened.to = vec![addr(None, "bob@example.com")];
        let again = build_mime(&reopened, 0, "id2@example.com").unwrap();
        let sent = MessageParser::default()
            .parse(&again)
            .unwrap()
            .body_html(0)
            .unwrap()
            .to_string();
        assert!(sent.contains("<table>"));
        assert_eq!(sent.matches("Forwarded message").count(), 1);
    }

    #[test]
    fn markdown_keeps_single_line_breaks() {
        let html = markdown_to_html("Hi Bob,\nThanks for **this**.\n\n> quoted");
        assert!(html.contains("Hi Bob,<br />"), "{html}");
        assert!(html.contains("<strong>this</strong>"));
        assert!(html.contains("<blockquote dir=\"auto\" style="));
    }

    #[test]
    fn a_markdown_table_goes_out_as_html_and_pipes() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |".into();
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let plain = parsed.body_text(0).unwrap().replace("\r\n", "\n");
        assert_eq!(plain.trim_end(), draft.markdown);
        let html = parsed.body_html(0).unwrap();
        assert!(html.contains("<table style=\"border-collapse"), "{html}");
        assert!(html.contains("<th style=\"border"), "{html}");
        assert!(html.contains("<td style=\"border"), "{html}");
        assert!(
            html.contains("border:1px solid #d4d4d4;padding:4px 8px;text-align:right"),
            "{html}"
        );
        assert!(html.contains("Day</th>"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
    }

    #[test]
    fn a_rich_table_goes_out_as_html_and_pipes() {
        let markdown = "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |";
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = markdown.into();
        draft.rich = Some(RichBody::from_markdown(markdown));
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let plain = parsed.body_text(0).unwrap().replace("\r\n", "\n");
        assert_eq!(plain.trim_end(), markdown);
        let html = parsed.body_html(0).unwrap();
        assert!(html.contains("<table style="), "{html}");
        assert!(html.contains("<th style="), "{html}");
        assert!(html.contains("text-align:right"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
    }

    #[test]
    fn a_saved_table_draft_reopens_as_a_table() {
        let markdown = "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |";
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = markdown.into();
        draft.rich = Some(RichBody::from_markdown(markdown));
        let raw = build_saved_draft(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let body = MessageBody {
            text: parsed.body_text(0).map(|text| text.to_string()),
            html: parsed.body_html(0).map(|html| html.to_string()),
            ..Default::default()
        };
        let mut reopened = Draft::new(1, me());
        reopened.take_body(&body);
        let rich = reopened.rich.expect("the table comes back as rich text");
        assert_eq!(rich.to_html(), draft.rich.as_ref().unwrap().to_html());
        assert_eq!(rich.to_markdown(), markdown);
    }

    #[test]
    fn a_markdown_table_draft_reopens_with_its_source_exactly() {
        let markdown = "**bold**\n\n[label](https://example.test)\n\n| Day | Dish |\n| --- | ---: |\n| Mon | Soup |";
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = markdown.into();
        let (reopened, _) = saved_and_reopened(&draft);
        assert_eq!(reopened.markdown, markdown);
    }

    #[test]
    fn built_messages_parse_back() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(Some("Lee, Ann"), "ann@example.com")];
        draft.cc = vec![addr(None, "bob@example.com")];
        draft.subject = "Plans".into();
        draft.markdown = "Hello **Ann**\nSee you".into();
        draft.in_reply_to = Some("<m2@mail.example.com>".into());
        draft.references = vec![
            "<m1@mail.example.com>".into(),
            "<m2@mail.example.com>".into(),
        ];
        draft.attachments = vec![OutgoingAttachment {
            content_id: None,
            filename: "menu.pdf".into(),
            mime_type: "application/pdf".into(),
            data: b"%PDF-1.7".to_vec().into(),
        }];
        let raw = build_mime(&draft, 1_757_000_000, "<new@example.com>").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let from = parsed.from().unwrap().first().unwrap();
        assert_eq!(
            (from.name(), from.address()),
            (Some("Dana Reyes"), Some("dana@example.com"))
        );
        assert_eq!(
            parsed.to().unwrap().first().unwrap().name(),
            Some("Lee, Ann")
        );
        assert_eq!(
            parsed.cc().unwrap().first().unwrap().address(),
            Some("bob@example.com")
        );
        assert_eq!(parsed.subject(), Some("Plans"));
        assert_eq!(parsed.message_id(), Some("new@example.com"));
        assert_eq!(
            parsed.in_reply_to().and_then(|ids| ids.get(0)),
            Some("m2@mail.example.com")
        );
        assert_eq!(
            parsed.references().unwrap().iter().collect::<Vec<_>>(),
            ["m1@mail.example.com", "m2@mail.example.com"]
        );
        assert_eq!(
            parsed
                .body_text(0)
                .unwrap()
                .replace("\r\n", "\n")
                .trim_end(),
            "Hello **Ann**\nSee you"
        );
        assert!(
            parsed
                .body_html(0)
                .unwrap()
                .contains("<strong>Ann</strong>")
        );
        assert_eq!(parsed.attachments().len(), 1);
        assert_eq!(
            parsed.attachments().next().unwrap().attachment_name(),
            Some("menu.pdf")
        );
    }

    #[test]
    fn a_rich_body_decides_both_parts_of_the_message() {
        use crate::richtext::{Block, BlockKind, Span, Style};

        let bold = |text: &str| Span {
            style: Style {
                bold: true,
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let link = |text: &str, url: &str| Span {
            link: Some(url.into()),
            ..Span::plain(text)
        };
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.bcc = vec![addr(None, "cy@example.com")];
        draft.rich = Some(RichBody {
            blocks: vec![
                Block::new(
                    BlockKind::Paragraph,
                    vec![
                        Span::plain("Hi "),
                        bold("Ann"),
                        Span::plain(", see "),
                        link("the menu", "https://example.com/menu"),
                    ],
                ),
                Block::new(BlockKind::Bullet, vec![Span::plain("soup")]),
            ],
        });
        draft.markdown = draft.rich.as_ref().unwrap().to_markdown();
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(
            parsed.bcc().unwrap().first().unwrap().address(),
            Some("cy@example.com")
        );
        let text = parsed.body_text(0).unwrap().replace("\r\n", "\n");
        assert_eq!(
            text.trim_end(),
            "Hi Ann, see the menu <https://example.com/menu>\n- soup"
        );
        let html = parsed.body_html(0).unwrap();
        assert!(html.contains("<strong>Ann</strong>"), "{html}");
        assert!(html.contains("<li dir=\"auto\">soup</li>"), "{html}");
        assert!(!html.contains("**"), "{html}");
    }

    #[test]
    fn a_rich_body_keeps_the_images_it_still_shows() {
        use crate::richtext::{Block, BlockKind, Span};

        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.rich = Some(RichBody {
            blocks: vec![Block::new(
                BlockKind::Paragraph,
                vec![Span::image("map", "cid:map1@mailrs")],
            )],
        });
        let image = |cid: &str| OutgoingAttachment {
            filename: format!("{cid}.png"),
            mime_type: "image/png".into(),
            data: vec![137, 80, 78, 71].into(),
            content_id: Some(cid.into()),
        };
        draft.attachments = vec![image("map1@mailrs"), image("gone@mailrs")];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let ids: Vec<&str> = parsed
            .attachments()
            .filter_map(|a| a.content_id())
            .collect();
        assert_eq!(ids, ["map1@mailrs"]);
    }

    #[test]
    fn drafts_without_recipients_or_with_bad_ones_cannot_be_sent() {
        let mut draft = Draft::new(1, me());
        assert!(draft.problem().is_some());
        draft.to = parse_recipients("ann@example.com; not-an-address");
        assert!(draft.problem().unwrap().contains("not-an-address"));
        draft.to = parse_recipients("ann@example.com");
        assert!(draft.problem().is_none());
    }

    #[test]
    fn recipients_round_trip_through_the_text_field() {
        let list = vec![
            addr(Some("Lee, Ann"), "ann@example.com"),
            addr(None, "bob@example.com"),
            addr(Some("Cy"), "cy@example.com"),
        ];
        let text = format_recipients(&list);
        assert_eq!(
            text,
            "\"Lee, Ann\" <ann@example.com>, bob@example.com, Cy <cy@example.com>"
        );
        assert_eq!(parse_recipients(&text), list);
    }

    #[test]
    fn a_greater_than_sign_in_an_attribute_stays_out_of_the_quote() {
        let text = html_to_text(r#"<p title="a > b">Hello</p><p>there</p>"#);
        assert_eq!(text, "Hello\n\nthere");
    }

    #[test]
    fn a_forward_is_found_by_its_tag_not_by_a_stray_angle_bracket() {
        let mine = r#"<p title="x<y">Mine</p>"#;
        let theirs = r#"<div title="a > b" class="mailrs-forwarded"><p>Theirs</p></div>"#;
        let (written, forwarded) = split_forwarded_html(&format!("{mine}{theirs}"));
        assert_eq!(written, mine);
        assert_eq!(forwarded.as_deref(), Some(theirs));
        // The marker's name said in the text, or in a comment, is no forward.
        for html in [
            r#"<p>class="mailrs-forwarded"</p>"#,
            r#"<!-- <div class="mailrs-forwarded"> --><p>hi</p>"#,
        ] {
            assert_eq!(
                split_forwarded_html(html),
                (html.to_string(), None),
                "{html}"
            );
        }
    }

    #[test]
    fn html_bodies_become_readable_text() {
        let text = html_to_text(
            "<html><head><style>p{color:red}</style></head><body><p>Hello&nbsp;there</p><div>Line <b>two</b><br>three</div>\
             <script>x()</script><p></p><p>&amp; four</p></body></html>",
        );
        assert_eq!(text, "Hello there\n\nLine two\nthree\n\n& four");
    }

    #[test]
    fn list_and_quote_prefixes_toggle_on_whole_lines() {
        assert_eq!(
            toggle_prefix("milk\neggs", LinePrefix::Bullet),
            "- milk\n- eggs"
        );
        assert_eq!(
            toggle_prefix("- milk\n- eggs", LinePrefix::Bullet),
            "milk\neggs"
        );
        assert_eq!(
            toggle_prefix("- milk\n\n- eggs", LinePrefix::Numbered),
            "1. milk\n\n2. eggs"
        );
        assert_eq!(toggle_prefix("1. a\n2. b", LinePrefix::Numbered), "a\nb");
        assert_eq!(toggle_prefix("said", LinePrefix::Quote), "> said");
        assert_eq!(toggle_prefix("> said", LinePrefix::Quote), "said");
        // One level at a time, and a deeper line stays while others join.
        assert_eq!(toggle_prefix("> > a\n> b", LinePrefix::Quote), "> a\nb");
        assert_eq!(toggle_prefix("> > a\nb", LinePrefix::Quote), "> > a\n> b");
    }

    #[test]
    fn inline_images_go_in_as_related_parts() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "Look: ![map](cid:map1@mailrs)".into();
        let image = |cid: &str| OutgoingAttachment {
            filename: format!("{cid}.png"),
            mime_type: "image/png".into(),
            data: vec![137, 80, 78, 71].into(),
            content_id: Some(cid.into()),
        };
        draft.attachments = vec![image("map1@mailrs"), image("gone@mailrs")];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let ids: Vec<&str> = parsed
            .attachments()
            .filter_map(|a| a.content_id())
            .collect();
        assert_eq!(ids, ["map1@mailrs"]);
        assert!(
            parsed
                .body_html(0)
                .unwrap()
                .contains("src=\"cid:map1@mailrs\"")
        );
        let mime = String::from_utf8(raw).unwrap();
        assert!(
            mime.contains("multipart/related"),
            "a cid: image resolves inside multipart/related, not beside the text"
        );
        assert!(
            !mime.contains("multipart/mixed"),
            "nothing was attached, so nothing needs the mixed wrapper"
        );
    }

    #[test]
    fn an_inline_image_carries_a_filename_as_well_as_its_id() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "Look: ![map](cid:map1@mailrs)".into();
        draft.attachments = vec![OutgoingAttachment {
            filename: "map.png".into(),
            mime_type: "image/png".into(),
            data: vec![137, 80, 78, 71].into(),
            content_id: Some("map1@mailrs".into()),
        }];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let mime = String::from_utf8(raw.clone()).unwrap();
        assert!(mime.contains("Content-Disposition: inline; filename=\"map.png\""));
        assert!(mime.contains("Content-Type: image/png; name=\"map.png\""));
        // Gmail's API lists a part by its filename, so a nameless part
        // never reaches the reader that has to fetch it.
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(
            parsed
                .attachments()
                .next()
                .unwrap()
                .attachment_name()
                .unwrap(),
            "map.png"
        );
    }

    #[test]
    fn an_attached_file_and_a_shown_image_nest_one_inside_the_other() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "Look: ![map](cid:map1@mailrs)".into();
        draft.attachments = vec![
            OutgoingAttachment {
                filename: "map.png".into(),
                mime_type: "image/png".into(),
                data: vec![137, 80, 78, 71].into(),
                content_id: Some("map1@mailrs".into()),
            },
            OutgoingAttachment {
                filename: "notes.pdf".into(),
                mime_type: "application/pdf".into(),
                data: b"%PDF-1.4".to_vec().into(),
                content_id: None,
            },
        ];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let mime = String::from_utf8(raw.clone()).unwrap();
        let mixed = mime.find("multipart/mixed").expect("a file was attached");
        let related = mime.find("multipart/related").expect("an image is shown");
        let alternative = mime
            .find("multipart/alternative")
            .expect("the body reads two ways");
        assert!(
            mixed < related && related < alternative,
            "mixed holds related holds alternative"
        );
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(parsed.attachments().len(), 2);
    }

    #[test]
    fn a_picture_the_text_dropped_does_not_go_out_as_a_file_in_plain_text() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "No picture here.".into();
        draft.plain_only = true;
        draft.attachments = vec![OutgoingAttachment {
            filename: "shot.png".into(),
            mime_type: "image/png".into(),
            data: b"png".to_vec().into(),
            content_id: Some("gone@mailrs".into()),
        }];
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(parsed.attachments().len(), 0);
        draft.markdown = "See ![](cid:gone@mailrs)".into();
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(
            parsed.attachments().len(),
            1,
            "a shown picture goes as a file"
        );
    }

    #[test]
    fn a_name_with_a_backslash_cannot_add_a_recipient() {
        for name in [
            "Boss\\\" <eve@evil.example>, \"",
            "DOMAIN\\user",
            "Ann, Lee",
        ] {
            let one = addr(Some(name), "boss@company.example");
            let text = format_recipients(std::slice::from_ref(&one));
            assert_eq!(parse_recipients(&text), vec![one], "{text}");
        }
    }

    #[test]
    fn an_umlaut_domain_goes_to_the_server_in_ascii() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "info@b\u{fc}cher.example")];
        draft.markdown = "Hi".into();
        let raw = String::from_utf8(build_mime(&draft, 0, "id@example.com").unwrap()).unwrap();
        assert!(raw.contains("info@xn--bcher-kva.example"), "{raw}");
    }

    #[test]
    fn plain_only_sends_one_text_part_with_quotes_and_files() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.markdown = "Agreed.\n\nOn Monday, Ann wrote:\n> Lunch?\n> Noon".into();
        draft.attachments = vec![OutgoingAttachment {
            filename: "notes.pdf".into(),
            mime_type: "application/pdf".into(),
            data: b"%PDF-1.4".to_vec().into(),
            content_id: None,
        }];
        let both = String::from_utf8(build_mime(&draft, 0, "id@example.com").unwrap()).unwrap();
        assert!(both.contains("text/html"));
        draft.plain_only = true;
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let mime = String::from_utf8(raw.clone()).unwrap();
        assert!(!mime.contains("text/html") && !mime.contains("multipart/alternative"));
        assert!(mime.contains("multipart/mixed"));
        let parsed = MessageParser::default().parse(&raw).unwrap();
        assert!(
            parsed
                .body_text(0)
                .unwrap()
                .replace("\r\n", "\n")
                .contains("\n> Lunch?\n> Noon")
        );
        assert_eq!(parsed.attachments().len(), 1);
    }

    #[test]
    fn plain_only_sends_a_table_as_pipe_text_without_html() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.rich = Some(RichBody::from_markdown(
            "| Day | Dish |\n| --- | --- |\n| Mon | Soup |",
        ));
        draft.plain_only = true;
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let mime = String::from_utf8(raw.clone()).unwrap();
        assert!(!mime.contains("text/html"));
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let text = parsed.body_text(0).unwrap().replace("\r\n", "\n");
        assert!(text.contains("| Day | Dish |"), "{text}");
        assert!(text.contains("| Mon | Soup |"), "{text}");
    }

    #[test]
    fn with_the_switch_off_the_body_and_what_goes_out_have_no_separator() {
        assert_eq!(with_signature("", "Dana\n", false), "\n\nDana");
        assert_eq!(with_signature("Hi", "Dana", false), "Hi\n\nDana");
        let mut draft = folded_reply();
        draft.signature_separator = false;
        draft.markdown = with_signature("Thanks.", "Dana", false);
        assert!(!draft.markdown.contains("--"), "{}", draft.markdown);
        let (text, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
        assert!(text.contains("Thanks.\n\nDana"), "{text}");
        assert!(!text.contains("--") && !html.contains("--"), "{text}{html}");
        // The same words in a rich body, and then with an HTML signature.
        draft.rich = Some(RichBody::from_markdown(&draft.markdown));
        let (text, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
        assert!(!text.contains("--") && !html.contains("--"), "{text}{html}");
        draft.html_signature = html_signature::expand("<p>Dana</p>", "dana@example.com");
        draft.html_signature.as_mut().unwrap().shown = "Dana".into();
        let (_, html) = parts(&build_mime(&draft, 0, "id@example.com").unwrap());
        assert!(html.contains("Dana") && !html.contains("--"), "{html}");
        // On, the line is there as before.
        let mut on = folded_reply();
        on.rich = Some(RichBody::from_markdown(&on.markdown));
        let (text, html) = parts(&build_mime(&on, 0, "id@example.com").unwrap());
        assert!(
            text.contains("--\nDana") && html.contains("--"),
            "{text}{html}"
        );
    }

    #[test]
    fn the_sender_swap_finds_a_signature_with_no_separator() {
        let reply = "Hi\n\nDana\n\nOn Monday, Ann wrote:\n> hi";
        assert_eq!(
            restyle_signature(reply, "Dana", "Dana, Sales", false),
            "Hi\n\nDana, Sales\n\nOn Monday, Ann wrote:\n> hi"
        );
        assert_eq!(
            restyle_signature(reply, "Dana", "", false),
            "Hi\n\nOn Monday, Ann wrote:\n> hi"
        );
        assert_eq!(
            restyle_signature("Hi\n\nDana", "Dana", "Sales", false),
            "Hi\n\nSales"
        );
        // A rewritten sign-off, or the name inside a sentence, stays.
        let edited = "Hi\n\nDana (on leave)";
        assert_eq!(restyle_signature(edited, "Dana", "Sales", false), edited);
        let inline = "Hi\nDana";
        assert_eq!(restyle_signature(inline, "Dana", "Sales", false), inline);
        // A signature that begins with a quote mark is not the quote.
        assert_eq!(
            restyle_signature("Hi\n\n> Dana", "> Dana", "Sales", false),
            "Hi\n\nSales"
        );
        // The rich body finds it too.
        let body = RichBody::from_markdown(reply);
        let (first, len, replacement) =
            rich_signature_change(body.blocks.iter().cloned(), "Dana", "Sales", false).unwrap();
        assert_eq!(len, 1);
        assert_eq!(body.blocks[first].text(), "Dana");
        assert_eq!(replacement.blocks[0].text(), "Sales");
    }

    #[test]
    fn signatures_sit_under_the_words_and_above_the_quote() {
        assert_eq!(with_signature("", "Dana\n", true), "\n\n-- \nDana");
        assert_eq!(
            with_signature("\n\nOn Monday, Ann wrote:\n> hi", "Dana", true),
            "\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi"
        );
        // A message someone or something already wrote keeps its words
        // first, which is where the assistant's drafts arrive.
        assert_eq!(
            with_signature("Hello,\n\nMonday works.", "Dana", true),
            "Hello,\n\nMonday works.\n\n-- \nDana"
        );
        assert_eq!(
            with_signature("Monday works.\n\nOn Monday, Ann wrote:\n> hi", "Dana", true),
            "Monday works.\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi"
        );
        assert_eq!(with_signature("body", "  ", true), "body");
    }

    #[test]
    fn a_rich_draft_comes_back_from_the_message_it_was_saved_as() {
        use crate::richtext::{Block, BlockKind, Span, Style};

        let bold = |text: &str| Span {
            style: Style {
                bold: true,
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.subject = "Lunch".into();
        draft.rich = Some(RichBody {
            blocks: vec![
                Block::new(
                    BlockKind::Paragraph,
                    vec![
                        Span::plain("Hi "),
                        bold("Ann"),
                        Span::plain(", the menu is "),
                        Span {
                            link: Some("https://e.com/menu".into()),
                            ..Span::plain("here")
                        },
                    ],
                ),
                Block::default(),
                Block::new(BlockKind::Bullet, vec![Span::plain("soup")]),
                Block::new(BlockKind::Bullet, vec![Span::plain("salad")]),
            ],
        });
        draft.markdown = draft.rich.as_ref().unwrap().to_markdown();

        // Save it the way the composer does, then reopen it from Gmail.
        let raw = build_mime(&draft, 0, "id@example.com").unwrap();
        let parsed = MessageParser::default().parse(&raw).unwrap();
        let body = MessageBody {
            text: parsed.body_text(0).map(|t| t.to_string()),
            html: parsed.body_html(0).map(|h| h.to_string()),
            ..Default::default()
        };
        let mut reopened = Draft::new(1, me());
        reopened.take_body(&body);
        assert_eq!(reopened.rich, draft.rich, "{:#?}", reopened.rich);
        // What goes out the second time is what went out the first.
        let again = build_mime(&reopened, 0, "id@example.com").unwrap();
        let parsed_again = MessageParser::default().parse(&again).unwrap();
        assert_eq!(parsed_again.body_html(0), parsed.body_html(0));
    }

    #[test]
    fn a_draft_written_in_another_client_reopens_with_its_words() {
        let body = MessageBody {
            text: Some("Hi Ann,\r\nBringing soup.".into()),
            html: Some(
                "<div dir=\"ltr\"><div>Hi Ann,</div><div>Bringing <b>soup</b>.</div></div>".into(),
            ),
            ..Default::default()
        };
        let mut draft = Draft::new(1, me());
        draft.take_body(&body);
        assert_eq!(draft.markdown, "Hi Ann,\nBringing soup.");
        let rich = draft.rich.expect("the HTML part opens as rich text");
        assert_eq!(rich.to_plain(), "Hi Ann,\nBringing soup.");
        assert!(rich.blocks[1].spans[1].style.bold);
    }

    #[test]
    fn a_signature_previews_as_it_is_sent() {
        let email = "jane@example.com";
        let markdown = signature_html("**Jane Doe**\n*Example Role*\n<email>", email);
        assert!(markdown.contains("<strong>Jane Doe</strong>"), "{markdown}");
        assert!(markdown.contains("<em>Example Role</em>"), "{markdown}");
        assert!(markdown.contains("jane@example.com"), "{markdown}");
        assert!(!markdown.contains("-- "), "no separator: {markdown}");
        let html = signature_html(
            "<table><tr><td><b>Jane Doe</b></td><td style=\"color:#336699\"><domain></td></tr></table>",
            email,
        );
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("color:#336699"), "{html}");
        assert!(html.contains("example.com"), "{html}");
        assert!(
            !signature_html("", email).contains("<p"),
            "an empty signature shows nothing"
        );
    }

    #[test]
    fn a_signature_preview_is_a_sealed_page() {
        let page = signature_preview_page("Preview", "**Jane Doe**", "jane@example.com", true);
        assert!(page.contains("<strong>Jane Doe</strong>"), "{page}");
        assert!(page.contains("script-src 'none'"), "{page}");
        assert!(page.contains("Preview"), "{page}");
    }

    #[test]
    fn a_draft_with_no_html_reopens_as_markdown() {
        let body = MessageBody {
            text: Some("# Title\r\nBody".into()),
            html: None,
            ..Default::default()
        };
        let mut draft = Draft::new(1, me());
        draft.take_body(&body);
        assert_eq!(draft.markdown, "# Title\nBody");
        assert!(draft.rich.is_none());
    }

    #[test]
    fn drafts_reopen_from_their_text_part() {
        let body = MessageBody {
            text: Some("# Title\r\nBody".into()),
            html: Some("<h1>Title</h1>".into()),
            ..Default::default()
        };
        assert_eq!(body_text(&body), "# Title\nBody");
    }

    #[test]
    fn a_markdown_body_is_quoted_from_its_source() {
        let raw = b"Content-Type: text/markdown\r\n\r\n# Plan\r\n\r\n- one\r\n";
        let body = mailrs_mime::read(raw);
        assert_eq!(body_text(&body), "# Plan\n\n- one\n");
    }

    #[test]
    fn the_part_handed_to_gpg_is_the_body_and_nothing_about_the_sender() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.subject = "Lunch".into();
        draft.markdown = "Meet at six.".into();

        let part = String::from_utf8(build_body_part(&draft).unwrap()).unwrap();

        assert!(
            part.starts_with("Content-Type: multipart/alternative"),
            "{part}"
        );
        assert!(part.contains("Meet at six."), "{part}");
        for header in ["From:", "To:", "Subject:", "Date:"] {
            assert!(!part.contains(header), "{header} is in {part}");
        }
    }

    #[test]
    fn a_protected_message_carries_the_entity_byte_for_byte() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.subject = "Lunch".into();
        // What the engine hands back: one header, a blank line, the parts.
        let entity = "Content-Type: multipart/signed; micalg=pgp-sha256; \
                      protocol=\"application/pgp-signature\";\r\n \
                      boundary=\"=-=-pgp01\"\r\n\r\n\
                      --=-=-pgp01\r\nContent-Type: text/plain\r\n\r\nMeet at six.\r\n\
                      --=-=-pgp01\r\nContent-Type: application/pgp-signature\r\n\r\n\
                      -----BEGIN PGP SIGNATURE-----\r\n-----END PGP SIGNATURE-----\r\n\
                      --=-=-pgp01--\r\n";

        let raw =
            build_protected(&draft, 1_757_000_000, "<id@example.com>", entity.into()).unwrap();
        let raw = String::from_utf8(raw).unwrap();

        assert!(raw.contains("Subject: Lunch\r\n"), "{raw}");
        assert!(raw.contains("To: <ann@example.com>\r\n"), "{raw}");
        assert!(raw.ends_with(entity), "{raw}");
        // The one Content-Type on the message is the engine's own.
        assert_eq!(raw.matches("Content-Type: multipart/signed").count(), 1);
    }

    /// A draft that could go: one recipient, a body promising a file.
    fn ready() -> Draft {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.subject = "Menu".into();
        draft.markdown = "Please find the attached file.".into();
        draft
    }

    const NOW: EpochMillis = 1_757_000_000_000;

    fn asking(secret: bool, attachments: bool) -> Asking {
        Asking {
            secret,
            attachments,
        }
    }

    #[test]
    fn a_message_that_cannot_go_is_refused_before_anything_is_asked() {
        let mut draft = ready();
        draft.to.clear();
        assert_eq!(
            gate(&draft, SendWhen::Now, NOW, asking(true, true)),
            Gate::Refuse(gettext("Add at least one recipient."))
        );
        // A time already gone counts the same, and only for Send Later.
        let past = SendWhen::At(NOW - 1);
        assert_eq!(
            gate(&ready(), past, NOW, asking(true, true)),
            Gate::Refuse(gettext("Choose a time in the future"))
        );
        assert_ne!(
            gate(
                &ready(),
                SendWhen::At(NOW + 60_000),
                NOW,
                asking(false, false)
            ),
            gate(&ready(), past, NOW, asking(false, false))
        );
    }

    #[test]
    fn going_out_readable_is_asked_about_before_the_missing_file() {
        let draft = ready();
        assert_eq!(
            gate(&draft, SendWhen::Now, NOW, asking(true, true)),
            Gate::ConfirmReadable
        );
        // Send Readable clears the wish, and the file is next.
        let Gate::ConfirmNoFile(promise) = gate(&draft, SendWhen::Now, NOW, asking(false, true))
        else {
            panic!("the promise should be asked about");
        };
        assert_eq!(promise.sentence, "Please find the attached file.");
        // Send Anyway answers that, and nothing is left to ask.
        assert_eq!(
            gate(&draft, SendWhen::Now, NOW, asking(false, false)),
            Gate::Send
        );
    }

    #[test]
    fn a_message_going_out_encrypted_is_not_asked_about() {
        let mut draft = ready();
        draft.encrypt = true;
        draft.attachments.push(OutgoingAttachment {
            filename: "menu.pdf".into(),
            mime_type: "application/pdf".into(),
            data: b"%PDF".to_vec().into(),
            content_id: None,
        });
        assert_eq!(
            gate(&draft, SendWhen::Now, NOW, asking(true, true)),
            Gate::Send
        );
    }

    #[test]
    fn a_pasted_picture_keeps_a_promise_of_something_to_look_at() {
        let mut draft = ready();
        draft.markdown = "See attached, the sea was warm.".into();
        draft.attachments.push(OutgoingAttachment {
            filename: "photo.png".into(),
            mime_type: "image/png".into(),
            data: vec![0x89].into(),
            content_id: Some("photo@mailrs".into()),
        });
        assert_eq!(
            gate(&draft, SendWhen::Now, NOW, asking(false, true)),
            Gate::Send
        );
        // A picture is not the file a message says it attaches.
        draft.markdown = "Please find the attached file.".into();
        assert!(matches!(
            gate(&draft, SendWhen::Now, NOW, asking(false, true)),
            Gate::ConfirmNoFile(_)
        ));
    }

    #[test]
    fn a_plain_message_is_built_whole_and_a_protected_one_up_to_its_body() {
        let mut draft = Draft::new(1, me());
        draft.to = vec![addr(None, "ann@example.com")];
        draft.subject = "Lunch".into();
        draft.markdown = "Meet at six.".into();
        let Ok(Built::Message(raw)) = build(&draft, 1_757_000_000, "id@example.com") else {
            panic!("a plain message goes out whole");
        };
        let raw = String::from_utf8(raw).unwrap();
        assert!(raw.contains("Subject: Lunch\r\n"), "{raw}");
        assert!(raw.contains("Meet at six."), "{raw}");

        draft.sign = true;
        let Ok(Built::Body(part)) = build(&draft, 1_757_000_000, "id@example.com") else {
            panic!("a signed message leaves its body for the engine");
        };
        let part = String::from_utf8(part).unwrap();
        assert!(!part.contains("Subject:"), "{part}");
        assert!(part.contains("Meet at six."), "{part}");
    }

    /// A reply from Dana to Ann's "Noon works.", with "Thanks." typed and
    /// Dana's signature under it, the quote still folded.
    fn folded_reply() -> Draft {
        let original = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "Noon works.\n\nSee you",
            None,
            &[],
            &[],
        );
        draft.markdown = with_signature("Thanks.", "Dana", true);
        draft
    }

    /// The text and HTML parts of `raw`, line ends as the composer writes them.
    fn parts(raw: &[u8]) -> (String, String) {
        let parsed = MessageParser::default().parse(raw).unwrap();
        (
            parsed.body_text(0).unwrap().replace("\r\n", "\n"),
            parsed.body_html(0).unwrap().to_string(),
        )
    }

    /// Saves `draft` the way the composer does and reads it back the way
    /// Drafts reopens it.
    fn saved_and_reopened(draft: &Draft) -> (Draft, (String, String)) {
        let raw = build_saved_draft(draft, 0, "id@example.com").unwrap();
        let (text, html) = parts(&raw);
        let mut reopened = Draft::new(1, me());
        reopened.take_body(&MessageBody {
            text: Some(text.clone()),
            html: Some(html.clone()),
            ..Default::default()
        });
        (reopened, (text, html))
    }

    #[test]
    fn a_folded_quote_goes_out_as_the_open_quote_did() {
        let folded = folded_reply();
        let quoted = folded.quoted.clone().expect("a reply folds its quote");
        // The body as the composer held it before folding: words, signature,
        // then the quote, all in the editor.
        let mut open = folded.clone();
        open.quoted = None;
        open.markdown = format!("Thanks.\n\n-- \nDana\n\n{quoted}");
        assert_eq!(
            parts(&build_mime(&folded, 0, "id@example.com").unwrap()),
            parts(&build_mime(&open, 0, "id@example.com").unwrap())
        );
    }

    #[test]
    fn a_folded_quote_in_rich_text_goes_out_under_the_words() {
        let mut folded = folded_reply();
        let quoted = folded.quoted.clone().unwrap();
        folded.rich = Some(RichBody::from_markdown("Thanks."));
        let mut open = folded.clone();
        open.quoted = None;
        let mut blocks = RichBody::from_markdown("Thanks.").blocks;
        blocks.push(crate::richtext::Block::default());
        blocks.extend(RichBody::from_markdown(&quoted).blocks);
        open.rich = Some(RichBody { blocks });
        let (text, html) = parts(&build_mime(&folded, 0, "id@example.com").unwrap());
        assert!(text.contains("Thanks.\n\nOn "), "{text}");
        assert!(text.contains("> Noon works."), "{text}");
        assert!(html.contains("<blockquote"), "{html}");
        assert_eq!(
            (text, html),
            parts(&build_mime(&open, 0, "id@example.com").unwrap())
        );
    }

    #[test]
    fn a_dropped_quote_goes_out_without_it() {
        let mut dropped = folded_reply();
        dropped.quoted = None;
        let (text, html) = parts(&build_mime(&dropped, 0, "id@example.com").unwrap());
        assert!(!text.contains("wrote:"), "{text}");
        assert!(!html.contains("Noon works"), "{html}");
    }

    #[test]
    fn unfolding_a_reply_puts_the_quote_under_the_words() {
        let mut draft = folded_reply();
        let quoted = draft.quoted.clone().unwrap();
        let history = draft.unfold().expect("there was a quote to unfold");
        assert_eq!(draft.quoted, None);
        assert_eq!(history.markdown, quoted);
        assert_eq!(draft.markdown, format!("Thanks.\n\n-- \nDana\n\n{quoted}"));
        // Nothing is left to unfold the second time.
        assert!(draft.unfold().is_none());
    }

    #[test]
    fn unfolding_an_empty_reply_leaves_room_to_write_above_the_quote() {
        let mut draft = folded_reply();
        draft.markdown = "\n\n".into();
        let quoted = draft.quoted.clone().unwrap();
        draft.unfold();
        assert_eq!(draft.markdown, format!("\n\n{quoted}"));
    }

    #[test]
    fn a_folded_quote_reopens_folded() {
        let folded = folded_reply();
        let (reopened, (text, html)) = saved_and_reopened(&folded);
        // Gmail, or any client, sees the whole reply in the saved draft.
        assert!(text.contains("> Noon works."), "{text}");
        assert!(html.contains("Noon works."), "{html}");
        assert_eq!(reopened.quoted, folded.quoted);
        assert_eq!(reopened.markdown, "Thanks.\n\n-- \nDana");
    }

    /// A reply to a message that itself carries a message forwarded by this
    /// app, so the quote holds the marker line behind its `> `.
    fn reply_to_a_forward() -> Draft {
        let original = message(
            "m2",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Reply,
            1,
            &[me()],
            &original,
            "Look:\n\n---------- Forwarded message ----------\nFrom: Bob\nSubject: Plans\n\nSee you at noon.",
            None,
            &[],
            &[],
        );
        draft.markdown = "Thanks.".into();
        draft
    }

    #[test]
    fn a_quote_that_holds_a_forwarded_message_reopens_folded_and_whole() {
        let folded = reply_to_a_forward();
        let (reopened, (_, html)) = saved_and_reopened(&folded);
        assert!(html.contains("See you at noon."), "{html}");
        assert_eq!(reopened.quoted, folded.quoted);
        assert_eq!(reopened.markdown, "Thanks.");
        assert!(reopened.forwarded.is_none(), "{:?}", reopened.forwarded);
    }

    #[test]
    fn an_open_quote_that_holds_a_forwarded_message_keeps_the_writers_words_below_it() {
        let mut open = reply_to_a_forward();
        open.unfold();
        open.markdown.push_str("\n\nMy answer to Bob.");
        let (reopened, _) = saved_and_reopened(&open);
        assert!(reopened.forwarded.is_none(), "{:?}", reopened.forwarded);
        assert!(
            reopened.markdown.contains("See you at noon."),
            "{}",
            reopened.markdown
        );
        assert!(
            reopened.markdown.contains("My answer to Bob."),
            "{}",
            reopened.markdown
        );
    }

    #[test]
    fn a_folded_quote_in_rich_text_reopens_folded() {
        let mut folded = folded_reply();
        folded.rich = Some(RichBody::from_markdown("Thanks, **Ann**."));
        let (reopened, _) = saved_and_reopened(&folded);
        assert_eq!(reopened.rich, folded.rich);
        assert!(
            reopened
                .quoted
                .as_deref()
                .unwrap()
                .contains("> Noon works.")
        );
    }

    #[test]
    fn an_open_quote_reopens_open() {
        let mut open = folded_reply();
        open.unfold();
        let (reopened, _) = saved_and_reopened(&open);
        assert_eq!(reopened.quoted, None);
        assert!(reopened.markdown.contains("Ann wrote:\n> Noon works."));
    }

    #[test]
    fn a_dropped_quote_reopens_without_one() {
        let mut dropped = folded_reply();
        dropped.quoted = None;
        let (reopened, _) = saved_and_reopened(&dropped);
        assert_eq!(reopened.quoted, None);
        assert!(!reopened.markdown.contains("wrote:"));
    }

    #[test]
    fn only_the_saved_draft_carries_the_fold_mark() {
        let folded = folded_reply();
        let (_, sent) = parts(&build_mime(&folded, 0, "id@example.com").unwrap());
        let (_, kept) = parts(&build_saved_draft(&folded, 0, "id@example.com").unwrap());
        assert!(!sent.contains(QUOTE_MARK), "{sent}");
        assert!(kept.contains(QUOTE_MARK), "{kept}");
    }

    fn forward_of_a_sale() -> Draft {
        let original = message(
            "m1",
            addr(Some("Ann"), "ann@example.com"),
            vec![me()],
            vec![],
        );
        let mut draft = respond(
            ReplyKind::Forward,
            1,
            &[me()],
            &original,
            "Sale today",
            Some("<p>Sale <b>today</b></p>"),
            &[],
            &[],
        );
        draft.markdown = "FYI".into();
        draft
    }

    #[test]
    fn showing_a_forward_leaves_what_it_sends_alone() {
        let mut draft = forward_of_a_sale();
        let before = build_mime(&draft, 0, "id@example.com").unwrap();
        // "•••" on a forward shows the original beside the editor and puts
        // nothing in the body.
        assert!(draft.take_history().is_none());
        let shown = draft.forwarded.as_ref().unwrap().to_html();
        assert!(shown.contains("<p>Sale <b>today</b></p>"), "{shown}");
        let after = build_mime(&draft, 0, "id@example.com").unwrap();
        let html = |raw: &[u8]| {
            MessageParser::default()
                .parse(raw)
                .unwrap()
                .body_html(0)
                .unwrap()
                .to_string()
        };
        assert_eq!(html(&after), html(&before));
        assert!(html(&after).contains("<p>Sale <b>today</b></p>"));
    }

    #[test]
    fn a_folded_forward_reopens_folded() {
        let draft = forward_of_a_sale();
        let (reopened, _) = saved_and_reopened(&draft);
        assert_eq!(reopened.markdown, "FYI");
        let forwarded = reopened.forwarded.expect("the forward stays folded");
        assert!(forwarded.to_html().contains("<b>today</b>"));
    }

    #[test]
    fn a_reply_without_its_quote_has_no_trailing_quote() {
        assert_eq!(trailing_quote_at("Hi\n> my own quote\nbye"), None);
        let text = "Hi\n> mine\n\nOn Monday, Ann wrote:\n> hi\n>\n> there";
        assert_eq!(trailing_quote_at(text), text.find("On Monday"));
    }

    #[test]
    fn a_copy_of_a_draft_shares_its_files() {
        let mut draft = Draft::new(1, me());
        draft.attachments = vec![OutgoingAttachment {
            filename: "film.mov".into(),
            mime_type: "video/quicktime".into(),
            data: vec![7; 1024].into(),
            content_id: None,
        }];
        let copy = draft.clone();
        assert_eq!(
            copy.attachments[0].data.as_ptr(),
            draft.attachments[0].data.as_ptr(),
            "Send, Send Later and Save Draft each copy the draft"
        );
    }

    /// The process's peak resident memory in KiB since the last reset.
    fn peak_kib() -> u64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    /// Sends a 25 MB file the way the composer does and prints what it
    /// costs: the time the GTK thread spends, and the peak memory over
    /// the file's own size. Linux only; run alone, since other tests
    /// share the process: `cargo test -p mailrs --bin penguin-mail
    /// measure_sending_a_large_attachment -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, run on its own"]
    fn measure_sending_a_large_attachment() {
        const SIZE: usize = 25 * 1024 * 1024;
        let payload: Vec<u8> = (0..SIZE).map(|i| (i * 7919 % 251) as u8).collect();
        // The composer's list of files.
        let held = vec![OutgoingAttachment {
            filename: "film.mov".into(),
            mime_type: "video/quicktime".into(),
            data: payload.into(),
            content_id: None,
        }];
        std::fs::write("/proc/self/clear_refs", "5").unwrap();
        let before = peak_kib();
        let started = std::time::Instant::now();
        // What Send does on the GTK thread: collect, then hand the build
        // to a worker thread and wait without blocking.
        let mut draft = Draft::new(1, me());
        draft.to = parse_recipients("ines@allotment.example");
        draft.attachments = held.clone();
        let building = off_thread(move || build(&draft, 0, "a@example.com"));
        let stall = started.elapsed();
        let built = futures::executor::block_on(building).unwrap().unwrap();
        let peak = peak_kib() - before;
        let Built::Message(raw) = built else {
            panic!("a plain draft builds whole")
        };
        eprintln!(
            "GTK thread {stall:?}, peak {} MiB over the file held, message {} MiB",
            peak / 1024,
            raw.len() / (1024 * 1024)
        );
    }
}
