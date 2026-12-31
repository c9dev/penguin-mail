//! Builds the HTML document the conversation WebView shows. The page has no
//! JavaScript: expanding a message or saving an attachment is a `mailrs:`
//! link that the app intercepts.

pub use mailrs_mime::shown_images;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use mailrs_domain::{Address, MessageBody, MessageMeta, Provenance, ReadReport};

use crate::format::{avatar_hue, full_date, header_date, human_size, initials};
use crate::quoted;
use mailrs_domain::translate::{fill, fill_plural, gettext};

mod card_icons;
pub mod cards;
pub mod receipt;
pub mod sender;

pub use receipt::Receipt;

/// How long a message's fold takes to open or close.
pub const FOLD_MS: u32 = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    /// The page's own colours when a GTK theme is in force over
    /// libadwaita; None keeps the page's palette.
    pub colors: Option<PageColors>,
    /// CSS colour of the desktop accent, for fills, dots and outlines.
    pub accent: String,
    /// The accent as libadwaita limits it for text, dark enough on a
    /// light page and light enough on a dark one.
    pub accent_text: String,
    /// Whether the head offers Summarize, which asks the assistant. A
    /// change of it changes the head, so the page loads whole.
    pub summarize: bool,
    /// The desktop's interface font family as a quoted CSS name, or
    /// empty when it is not known. The page and every body that names
    /// no font of its own read in it.
    pub font: String,
}

pub enum BodyState<'a> {
    Loading,
    Loaded(&'a MessageBody),
    Failed(&'a str),
    /// The body arrived but could not be cleaned for drawing, and has no
    /// text to show instead.
    Unreadable,
}

pub struct MessageView<'a> {
    pub meta: &'a MessageMeta,
    pub body: BodyState<'a>,
    pub expanded: bool,
    /// Gmail's attachment id to a small `data:` URI, for the picture on an
    /// attachment row. A row without one falls back to the paperclip.
    pub thumbnails: &'a HashMap<String, String>,
    /// Whether the page shows each attachment in place, in the order of the
    /// body's list. One it shows gets no row.
    pub shown: Vec<bool>,
    /// The body's HTML, already cleaned, or `None` for a body drawn from
    /// its text. Cleaning a long message costs milliseconds, so whoever
    /// builds the page keeps the result and passes it in here.
    pub sanitized: Option<Sanitized<'a>>,
    /// Whether this message carries the invitation on the event card. Its
    /// article then keeps an empty place between the header and the body,
    /// which the card, a widget of the window, is laid over.
    pub event_slot: bool,
    /// The booking and account cards this message carries, drawn in the
    /// page between its header and its body.
    pub cards: &'a [cards::Card],
    /// Whether the page may load remote pictures, which the cards' photos
    /// and thumbnails wait on.
    pub images: bool,
    /// What the message says about the read receipt its sender asked for,
    /// or `None` when it asked for none the app would offer.
    pub receipt: Option<Receipt<'a>>,
    /// The receipt this message is, drawn as one line in place of its
    /// body. Set only for a receipt about mail the person sent.
    pub read_by: Option<&'a ReadReport>,
    /// The warning about the sender, or `None` for a sender nobody doubts.
    pub warning: Option<sender::Note<'a>>,
}

/// A body's cleaned HTML, and whether it chooses its own colours. Mail
/// that does is written for a white page and keeps one; mail that does not
/// takes the window's colours.
#[derive(Debug, Clone)]
pub struct Sanitized<'a> {
    pub html: &'a str,
    pub paints: bool,
    /// The quoted history at the end of `html`, which the page folds away
    /// behind a button.
    pub history: Option<Range<usize>>,
    /// Whether the sender's stylesheets are drawn too.
    pub styled: bool,
}

/// What the top of the page says about the thread as a whole.
pub struct Head<'a> {
    pub subject: &'a str,
    /// How many messages the thread has.
    pub count: usize,
    /// Whether remote images and styles may load.
    pub allow_remote: bool,
}

/// A whole thread, for the tests that read one page at once.
#[cfg(test)]
pub struct Conversation<'a> {
    pub subject: &'a str,
    pub messages: Vec<MessageView<'a>>,
    /// The account's own addresses, shown as "me" in recipient lists.
    pub me: Me<'a>,
    /// Contact photos by lower-case sender address, as `data:` URIs. The
    /// page loads nothing from disk, so a photo travels inline.
    pub photos: &'a Photos,
    /// Whether remote images and styles may load.
    pub allow_remote: bool,
}

/// The whole page: the head, one article per message, and the end.
#[cfg(test)]
pub fn render(conversation: &Conversation, theme: &Theme) -> String {
    let mut html = head(
        &Head {
            subject: conversation.subject,
            count: conversation.messages.len(),
            allow_remote: conversation.allow_remote,
        },
        theme,
    );
    let senders: Vec<&str> = conversation
        .messages
        .iter()
        .map(|view| sender_address(view.meta))
        .collect();
    for (index, view) in conversation.messages.iter().enumerate() {
        let face = face(conversation.photos, senders[index], &senders[..index]);
        html.push_str(&article(view, conversation.me, face));
    }
    html.push_str(TAIL);
    html
}

/// What closes the page after the last article.
pub const TAIL: &str = "</body></html>";

/// Everything before the first message: the document's head with its
/// policy and stylesheet, and the thread's subject and count. A page is
/// patched one article at a time only while this stays the same.
pub fn head(conversation: &Head, theme: &Theme) -> String {
    let mut html = String::with_capacity(16 * 1024);
    html.push_str("<!doctype html><html");
    // Without this a screen reader reads the page in whatever voice it
    // started in, which turns Portuguese into nonsense.
    let language = page_language();
    if !language.is_empty() {
        let _ = write!(html, " lang=\"{}\"", escape(&language));
    }
    html.push_str("><head><meta charset=\"utf-8\">");
    let remote = if conversation.allow_remote {
        " https: http:"
    } else {
        ""
    };
    let _ = write!(
        html,
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'none'; form-action 'none'; \
         style-src 'unsafe-inline'{remote}; img-src data: mailrs-cid:{remote}; font-src data:{remote}\">"
    );
    let _ = write!(html, "<style>{}</style></head><body>", page_css(theme));
    html.push_str("<div id=\"mailrs-link-preview\" role=\"status\" aria-live=\"polite\" aria-atomic=\"true\" hidden></div>");
    let subject = if conversation.subject.trim().is_empty() {
        gettext("(no subject)")
    } else {
        conversation.subject.to_string()
    };
    let count = conversation.count;
    let many = fill_plural(
        "{count} message",
        "{count} messages",
        count,
        &[("count", &count.to_string())],
    );
    let offer = if theme.summarize {
        format!(
            "<a class=\"summarize\" href=\"mailrs:summarize\">{}</a> <a class=\"summarize\" href=\"mailrs:explain\">{}</a>",
            escape(&gettext("Summarize")),
            escape(&gettext("Explain"))
        )
    } else {
        String::new()
    };
    let _ = write!(
        html,
        "<header class=\"thread\"><div class=\"headline\"><h1>{}</h1>{offer}</div><p>{}</p></header>",
        escape(&subject),
        escape(&many),
    );
    html
}

/// Contact photos by lower-case address, as `data:` URIs shared with the
/// photo cache.
pub type Photos = HashMap<String, Rc<str>>;

/// A sender's photo as one article draws it.
#[derive(Debug, Clone, Copy)]
pub struct Face<'a> {
    uri: &'a Rc<str>,
    /// The class that paints the photo on the avatar.
    class: u64,
    /// Whether this article carries the rule that paints it. Only the
    /// first article from each sender does, so a long thread from one
    /// person holds their photo once; a rule in one article reaches the
    /// avatars in all of them.
    paints: bool,
}

impl<'a> Face<'a> {
    /// The photo, and whether this article carries the rule that paints it.
    pub fn photo(&self) -> (&'a Rc<str>, bool) {
        (self.uri, self.paints)
    }
}

/// The address a message's face stands for.
pub fn sender_address(meta: &MessageMeta) -> &str {
    meta.from.as_ref().map_or("", |from| from.email.as_str())
}

/// The face of a message from `address`, after messages from `earlier`.
pub fn face<'a>(photos: &'a Photos, address: &str, earlier: &[&str]) -> Option<Face<'a>> {
    let key = address.trim().to_lowercase();
    let uri = photos.get(&key)?;
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    Some(Face {
        uri,
        class: hasher.finish(),
        paints: !earlier
            .iter()
            .any(|before| before.trim().eq_ignore_ascii_case(address.trim())),
    })
}

/// One message's `<article>`, whole, as a patch puts it in place of the
/// one before.
/// The message whose source a "View Source" link on the page asks for.
pub fn source_of(uri: &str) -> Option<&str> {
    uri.strip_prefix("mailrs:source/")
        .filter(|id| !id.is_empty())
}

/// The person's own addresses as a recipient list shows them.
#[derive(Clone, Copy)]
pub struct Me<'a> {
    /// The account's own addresses, which the list calls "me".
    pub addresses: &'a [String],
    /// Whether the person gets mail at more than one address, so "me"
    /// also says which one this message went to.
    pub several: bool,
}

/// Whether these addresses, the person's accounts and the addresses they
/// send as, come to more than one once case is ignored.
pub fn several_addresses<'a>(addresses: impl IntoIterator<Item = &'a str>) -> bool {
    let mut first: Option<&str> = None;
    for address in addresses {
        match first {
            None => first = Some(address),
            Some(seen) if !seen.eq_ignore_ascii_case(address) => return true,
            Some(_) => {}
        }
    }
    false
}

pub fn article(view: &MessageView, me: Me, face: Option<Face>) -> String {
    let mut html = String::new();
    render_message(&mut html, view, me, face);
    html
}

fn render_message(html: &mut String, view: &MessageView, me: Me, face: Option<Face>) {
    let meta = view.meta;
    // A closed message is also shut, which keeps its body out of layout: a
    // forty message newsletter thread with one message open finished
    // loading in 180 ms instead of 710. The view shuts a message it closes
    // only once the fold has finished moving, since a shut body has no
    // height to animate from.
    let state = if view.expanded {
        "expanded"
    } else {
        "collapsed shut"
    };
    let unread = if meta.is_unread() { " unread" } else { "" };
    let (name, address) = match &meta.from {
        Some(from) => (from.display().to_string(), from.email.clone()),
        None => (gettext("Unknown sender"), String::new()),
    };
    // The whole header toggles the message, so the toggle is a layer
    // under it. The face and the name sit above that layer and open the
    // sender's card instead.
    let card = format!("mailrs:contact/{}", escape(&address));
    let _ = write!(
        html,
        "<article class=\"message {state}{unread}\" id=\"m-{id}\">",
        id = escape(&meta.id),
    );
    if view.receipt.is_some() {
        receipt::note(html);
    }
    let _ = write!(
        html,
        "<div class=\"header\"><a class=\"toggle\" href=\"mailrs:toggle/{id}\" aria-label=\"{toggle}\"></a>",
        id = escape(&meta.id),
        toggle = escape(&gettext("Show or hide this message")),
    );
    let contact = escape(&gettext("Contact"));
    // The face carries no meaning a reader needs, and the initials behind
    // it are two letters of the name said beside them, so the link says
    // whose card it opens and the picture itself says nothing.
    let opens = escape(&fill(
        &gettext("Contact card for {person}"),
        &[("person", &name)],
    ));
    match face {
        Some(face) => {
            let class = face.class;
            // The URI is base64 the app wrote, which holds no quote and
            // no "<" to end the rule or the element early.
            if face.paints {
                let _ = write!(
                    html,
                    "<style>.face-{class:016x}{{background:center/cover url(\"{uri}\")}}</style>",
                    uri = face.uri,
                );
            }
            let _ = write!(
                html,
                "<a class=\"avatar face-{class:016x}\" href=\"{card}\" title=\"{contact}\" \
                 aria-label=\"{opens}\"></a>"
            );
        }
        None => {
            let _ = write!(
                html,
                "<a class=\"avatar\" href=\"{card}\" title=\"{contact}\" \
                 aria-label=\"{opens}\" style=\"background:{color}\">{initials}</a>",
                color = crate::format::PALETTE[avatar_hue(&name, &address)],
                initials = escape(&initials(&name)),
            );
        }
    }
    // The thread's subject is the page's only h1; each message's sender
    // is its heading under it, so a reader can jump message to message.
    let _ = write!(
        html,
        "<span class=\"who\" role=\"heading\" aria-level=\"2\">\
         <a class=\"name\" href=\"{card}\">{name}</a>",
        name = escape(&name),
    );
    if !address.is_empty() && address != name {
        let _ = write!(html, "<span class=\"address\">{}</span>", escape(&address));
    }
    let _ = write!(
        html,
        "</span><span class=\"date\">{clip}{}</span><span class=\"chev\" aria-hidden=\"true\"></span>\
         <button type=\"button\" class=\"menu\" aria-haspopup=\"menu\" aria-label=\"{actions}\" title=\"{actions}\"></button>",
        escape(&header_date(meta.date, chrono::Local::now())),
        clip = match meta.has_attachments {
            true => format!(
                "<span class=\"clip mark\" role=\"img\" aria-label=\"{0}\" title=\"{0}\"></span>",
                escape(&gettext("Has an attachment"))
            ),
            false => String::new(),
        },
        actions = escape(&gettext("More Actions")),
    );
    render_details(html, meta, me, view);
    let _ = write!(
        html,
        "<span class=\"line snippet\">{}</span></div>",
        escape(&meta.snippet)
    );
    // The body and its files live in one fold, which is what the expand
    // animation grows and shrinks. A collapsed message keeps them in the
    // page at zero height rather than dropping them, so the two states
    // have something to move between.
    html.push_str("<div class=\"fold\"><div class=\"folded\">");
    // The event card is a widget of the window laid over this place, so
    // the page holds no copy of it. The view sets its height to the
    // card's through `--event-card`. The mockup puts the card 20 px under
    // the header and the text 24 px under the card; the body's own top
    // margin collapses into the place's. The place takes the focus in the
    // page's order and hands it to the card, so Tab runs header, card,
    // body, and a screen reader meets the card's name where it sits.
    if view.event_slot {
        let _ = write!(
            html,
            "<div class=\"event-slot\" tabindex=\"0\" role=\"group\" aria-label=\"{}\"></div>",
            escape(&gettext("Invitation"))
        );
    }
    if !view.cards.is_empty() {
        let now = chrono::Local::now();
        html.push_str(&cards::cards_html(
            view.cards,
            &cards::Ctx {
                now: now.timestamp_millis(),
                today: now.date_naive(),
                images: view.images,
            },
        ));
    }
    if let Some(Receipt::Asked { to, working }) = view.receipt {
        receipt::card(html, &meta.id, to, working);
    }
    render_body(html, view);
    html.push_str("</div></div></article>");
}

fn render_body(html: &mut String, view: &MessageView) {
    if let (BodyState::Loaded(_), Some(report)) = (&view.body, view.read_by) {
        let when = crate::format::local(view.meta.date).map_or_else(String::new, |at| {
            fill(
                &gettext("{date}, {time}"),
                &[
                    (
                        "date",
                        &crate::format::day_month(
                            at.date_naive(),
                            chrono::Local::now().date_naive(),
                        ),
                    ),
                    ("time", &crate::clock_format::time_text(at.time())),
                ],
            )
        });
        receipt::report_line(html, report, &when);
        return;
    }
    match &view.body {
        BodyState::Loading => {
            let _ = write!(
                html,
                "<div class=\"body status loading\">{}</div>",
                escape(&gettext("Loading…"))
            );
        }
        BodyState::Failed(reason) => {
            let said = fill(
                &gettext("This message could not be loaded: {reason}"),
                &[("reason", reason)],
            );
            let _ = write!(html, "<div class=\"body status\">{}</div>", escape(&said));
        }
        BodyState::Unreadable => {
            // The source is still there to read, or to save as an .eml
            // file from the window that shows it.
            let _ = write!(
                html,
                "<div class=\"body status unreadable\"><span>{}</span>\
                 <a class=\"pill\" role=\"button\" href=\"mailrs:source/{}\">{}</a></div>",
                escape(&gettext("This message could not be displayed")),
                escape(&view.meta.id),
                escape(&gettext("View Source"))
            );
        }
        BodyState::Loaded(body) => {
            render_attachments(html, &view.meta.id, body, &view.shown, view.thumbnails);
            if let Some(warning) = view.warning {
                let in_junk = view.meta.in_role(mailrs_domain::Role::Junk);
                sender::note(html, &view.meta.id, warning, in_junk);
            }
            let suspicious = match &view.sanitized {
                Some(clean) => crate::link_safety::suspicious_html(clean.html),
                None => body
                    .text
                    .as_deref()
                    .is_some_and(|text| crate::link_safety::suspicious_html(&render_text(text))),
            };
            if suspicious {
                let _ = write!(
                    html,
                    "<aside class=\"link-warning\" role=\"note\"><strong>{}</strong><p>{}</p></aside>",
                    escape(&gettext("Possible phishing links")),
                    escape(&gettext(
                        "This message contains potentially deceptive links. Check the destination before opening them."
                    )),
                );
            }
            if let Some(clean) = &view.sanitized {
                // Mail's styles reach its own shadow host (`:host`), and a
                // host moved up the page would paint over the sender row
                // or the receipt card and take the clicks meant for them.
                // The frame is the page's, so mail cannot style it, and it
                // clips whatever the host paints outside it.
                let _ = write!(
                    html,
                    "<div class=\"body-frame\"><div class=\"body html{plain}\"><template shadowrootmode=\"open\"><style>{HTML_BODY_CSS}{TRIMMED_CSS}</style>\
                     <div class=\"root\">",
                    plain = if clean.paints { "" } else { " plain" },
                );
                let part = |part| match clean.styled {
                    true => Cow::Borrowed(part),
                    false => Cow::Owned(crate::sanitize::without_styles(part)),
                };
                match &clean.history {
                    Some(history) => {
                        html.push_str(&part(&clean.html[..history.start]));
                        fold_history(html, &part(&clean.html[history.clone()]));
                        html.push_str(&part(&clean.html[history.end..]));
                    }
                    None => html.push_str(&part(clean.html)),
                }
                html.push_str("</div></template></div></div>");
            } else {
                let text = body.text.as_deref().unwrap_or("");
                html.push_str("<div class=\"body text\">");
                match quoted::history_in_text(text) {
                    Some(at) => {
                        html.push_str(&render_text(&text[..at]));
                        fold_history(html, &render_text(&text[at..]));
                    }
                    None => html.push_str(&render_text(text)),
                }
                html.push_str("</div>");
            }
        }
    }
}

/// The recipients line, and under it everything the headers say about
/// where the message came from.
///
/// It is a `<details>` element, so Details opens and closes it with no
/// JavaScript: the page carries none, and a link that opened a panel
/// would cost a round trip through the app and a redraw.
fn render_details(html: &mut String, meta: &MessageMeta, me: Me, view: &MessageView) {
    let to = escape(&fill(
        &gettext("To: {recipients}"),
        &[("recipients", &recipients(meta, me))],
    ));
    let more = escape(&gettext("Details"));
    // Who it is from, who it went to, when, and about what: all of that
    // comes off the metadata every message already has, so the panel opens
    // on any message. The three lines below it need headers that arrive
    // with the body, and a message read before this app learned to keep
    // them has none; those lines are left out rather than the whole panel.
    let provenance = match &view.body {
        BodyState::Loaded(body) => Some(&body.provenance),
        _ => None,
    };
    let empty = Provenance::default();
    let provenance = provenance.unwrap_or(&empty);
    let _ = write!(
        html,
        "<div class=\"line to\"><span class=\"recipients\">{to}</span>\
         <details><summary class=\"more\">{more}</summary><table class=\"details\">"
    );
    let mut row = |name: String, value: String| {
        let _ = write!(html, "<tr><th>{}</th><td>{value}</td></tr>", escape(&name));
    };
    row(
        gettext("from"),
        match meta.from.as_ref() {
            Some(from) if from.name.is_some() => format!(
                "<b>{}</b> &lt;{}&gt;",
                escape(from.display()),
                escape(&from.email)
            ),
            Some(from) => escape(&from.email),
            None => String::new(),
        },
    );
    row(gettext("to"), escape(&addresses(&meta.to)));
    let delivered: Vec<&str> = provenance
        .delivery_addresses()
        .iter()
        .filter(|email| {
            !meta
                .to
                .iter()
                .chain(&meta.cc)
                .any(|a| a.email.eq_ignore_ascii_case(email))
        })
        .map(String::as_str)
        .collect();
    if !delivered.is_empty() {
        row(gettext("delivered-to"), escape(&delivered.join(", ")));
    }
    if !meta.cc.is_empty() {
        row(gettext("cc"), escape(&addresses(&meta.cc)));
    }
    let date = full_date(meta.date);
    if !date.is_empty() {
        row(gettext("date"), escape(&date));
    }
    row(gettext("subject"), escape(&meta.subject));
    if let Some(mailed_by) = &provenance.mailed_by {
        row(gettext("mailed-by"), escape(mailed_by));
    }
    if let Some(signed_by) = &provenance.signed_by {
        row(gettext("signed-by"), escape(signed_by));
    }
    if let Some(encrypted) = provenance.encrypted {
        row(
            gettext("security"),
            match encrypted {
                true => escape(&gettext("Standard encryption (TLS)")),
                // Worth saying plainly. Mail that crossed the internet in
                // the clear could be read on the way.
                false => format!(
                    "<span class=\"warn\">{}</span>",
                    escape(&gettext("Not encrypted in transit"))
                ),
            },
        );
    }
    html.push_str("</table></details></div>");
}

/// "Ann Lee <ann@example.com>, bo@example.com", for the details table.
fn addresses(list: &[Address]) -> String {
    list.iter()
        .map(|address| match &address.name {
            Some(name) => format!("{name} <{}>", address.email),
            None => address.email.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_attachments(
    html: &mut String,
    message_id: &str,
    body: &MessageBody,
    shown: &[bool],
    thumbnails: &HashMap<String, String>,
) {
    let listed: Vec<(usize, &mailrs_domain::Attachment)> = body
        .attachments
        .iter()
        .enumerate()
        .filter(|(i, _)| !shown.get(*i).copied().unwrap_or_default())
        .collect();
    if listed.is_empty() {
        return;
    }
    let id = escape(message_id);
    let count = listed.len();
    let heading = fill_plural(
        "{count} attachment",
        "{count} attachments",
        count,
        &[("count", &count.to_string())],
    );
    let _ = write!(
        html,
        "<div class=\"attachments\" role=\"list\" aria-label=\"{}\">",
        escape(&heading),
    );
    for (index, attachment) in &listed {
        let thumbnail = attachment
            .attachment_id
            .as_deref()
            .and_then(|key| thumbnails.get(key));
        let face = match thumbnail {
            Some(uri) => format!("<img class=\"thumb\" src=\"{uri}\" alt=\"\">"),
            None => "<span class=\"clip\"></span>".to_string(),
        };
        // The download link is an empty square with a background image,
        // so its name has to be given; the open link's own words are the
        // file name and its size, which is not what pressing it does.
        let _ = write!(
            html,
            "<span class=\"attachment\" role=\"listitem\">\
             <a class=\"open\" href=\"mailrs:preview/{id}/{index}\" \
             title=\"{look}\" aria-label=\"{opens}\">{face}<span class=\"file\">{}</span>\
             <span class=\"size\">{}</span></a>\
             <a class=\"get\" href=\"mailrs:attachment/{id}/{index}\" \
             title=\"{save}\" aria-label=\"{gets}\"></a></span>",
            escape(&attachment.filename),
            human_size(attachment.size),
            look = escape(&gettext("Quick Look")),
            save = escape(&gettext("Save As…")),
            opens = escape(&fill(
                &gettext("Open {file}, {size}"),
                &[
                    ("file", &attachment.filename),
                    ("size", &human_size(attachment.size)),
                ],
            )),
            gets = escape(&fill(
                &gettext("Save {file}…"),
                &[("file", &attachment.filename)],
            )),
        );
    }
    if count > 1 {
        let all = fill_plural(
            "Save All ({count})",
            "Save All ({count})",
            count,
            &[("count", &count.to_string())],
        );
        let _ = write!(
            html,
            "<a class=\"attachment all\" role=\"listitem\" \
             href=\"mailrs:attachments/{id}\" \
             title=\"{title}\" aria-label=\"{title}\"><span class=\"file\">{}</span></a>",
            escape(&all),
            title = escape(&gettext("Save every attachment to a folder")),
        );
    }
    html.push_str("</div>");
}

/// The language tag to put on the page, written the way a screen reader
/// wants it: `pt-PT` rather than `pt_PT.UTF-8`. Empty when the desktop
/// names no language, and then the page claims none rather than English.
fn page_language() -> String {
    language_tag(
        ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok()),
    )
}

/// The tag the first usable locale in `asked` gives. `LANGUAGE` holds a
/// list, best first; the others hold one locale, with an encoding and a
/// variant that no tag wants. `C` and `POSIX` name no language at all.
fn language_tag(asked: impl IntoIterator<Item = String>) -> String {
    for value in asked {
        let tag = value
            .split(':')
            .next()
            .unwrap_or_default()
            .split(['.', '@'])
            .next()
            .unwrap_or_default();
        if tag.is_empty() || tag == "C" || tag == "POSIX" {
            continue;
        }
        return tag.replace('_', "-");
    }
    String::new()
}

/// "me, Bob Smith, and 2 others", or "me (work@example.com), Bob Smith"
/// for someone with several addresses.
fn recipients(meta: &MessageMeta, me: Me) -> String {
    let names: Vec<String> = meta
        .to
        .iter()
        .chain(&meta.cc)
        .map(|a| label(a, me))
        .collect();
    match names.len() {
        0 => gettext("undisclosed recipients"),
        1..=3 => names.join(", "),
        n => fill_plural(
            "{named}, and {count} other",
            "{named}, and {count} others",
            n - 2,
            &[
                ("named", &names[..2].join(", ")),
                ("count", &(n - 2).to_string()),
            ],
        ),
    }
}

fn label(address: &Address, me: Me) -> String {
    if !me
        .addresses
        .iter()
        .any(|m| m.eq_ignore_ascii_case(&address.email))
    {
        address.display().to_string()
    } else if me.several {
        fill(&gettext("me ({address})"), &[("address", &address.email)])
    } else {
        gettext("me")
    }
}

/// Puts the quoted history behind a button, the way Gmail trims it. A
/// `<details>` element opens and shuts with a click, Enter or Space, and
/// tells a screen reader which it is, with no script in the page.
fn fold_history(html: &mut String, history: &str) {
    let name = escape(&gettext("Show trimmed content"));
    let _ = write!(
        html,
        "<details class=\"trimmed\"><summary title=\"{name}\" aria-label=\"{name}\">•••</summary>\
         {history}</details>"
    );
}

/// Plain text as HTML: quoted lines become nested blockquotes, a `-- `
/// line starts a dimmed signature, and web addresses become links.
pub fn render_text(text: &str) -> String {
    render_text_in(text, 0)
}

/// How many quotes and signatures may sit inside each other before the
/// rest shows as it is written. Each is a call inside a call, so a line of
/// ten thousand `>` would overflow the stack and end the app.
const MAX_QUOTES: usize = 50;

fn render_text_in(text: &str, depth: usize) -> String {
    if depth > MAX_QUOTES {
        return escape(text);
    }
    let mut out = String::new();
    let mut quote: Vec<&str> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.trim_start().strip_prefix('>') {
            quote.push(rest.strip_prefix(' ').unwrap_or(rest));
            continue;
        }
        flush_quote(&mut out, &mut quote, depth);
        if line == "-- " || line == "--" {
            let rest: Vec<&str> = lines.by_ref().collect();
            let _ = write!(
                out,
                "<div class=\"signature\">-- \n{}</div>",
                render_text_in(&rest.join("\n"), depth + 1)
            );
            break;
        }
        out.push_str(&linkify(line));
        out.push('\n');
    }
    flush_quote(&mut out, &mut quote, depth);
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

fn flush_quote(out: &mut String, quote: &mut Vec<&str>, depth: usize) {
    if !quote.is_empty() {
        let _ = write!(
            out,
            "<blockquote class=\"quote\">{}</blockquote>",
            render_text_in(&quote.join("\n"), depth + 1)
        );
        quote.clear();
    }
}

/// Escapes a line and turns `http` and `https` addresses into links.
fn linkify(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = find_url(rest) {
        out.push_str(&escape(&rest[..start]));
        let candidate = &rest[start..];
        let end = candidate
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .unwrap_or(candidate.len());
        let url = candidate[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
        let _ = write!(out, "<a href=\"{0}\">{0}</a>", escape(url));
        rest = &candidate[url.len()..];
    }
    out.push_str(&escape(rest));
    out
}

fn find_url(s: &str) -> Option<usize> {
    [s.find("https://"), s.find("http://")]
        .into_iter()
        .flatten()
        .min()
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Styles for an HTML body inside its shadow root. Most email HTML assumes
/// dark text on white, so the body keeps that in both themes.
///
/// Long words break only where nothing else fits (`break-word`), since
/// `anywhere` let a table column shrink to one letter and set "Status"
/// down the page a letter per line. Tables get a `max-width` without
/// `!important`, so a newsletter's own 600 px card still wins. A picture
/// is no wider than the message (`cqw` of `.root`): a percentage would
/// be of its table cell, and a cell counts such a picture as zero wide
/// when it shares out a row, so a small icon beside a cell that asks for
/// all the width vanished.
///
/// Helvetica, which much mail asks for, is Liberation Sans here, as in
/// Chrome. Fontconfig would give Nimbus Sans, whose shorter ascent and
/// descent leave more leading in a line: text in a table cell aligned by
/// its baseline then sits about 2 px higher than in Chrome, enough to
/// make GitHub's annotation count look like a superscript. The
/// last source keeps the system's own Helvetica when Liberation Sans is
/// missing.
///
/// Mail that reads from the right scrolls inside its own element: `.root`
/// reads from the left, and cannot scroll to what runs off its left edge.
pub const HTML_BODY_CSS: &str = "@font-face{font-family:Helvetica;src:local(\"Liberation Sans\"),local(\"Arimo\"),local(\"Helvetica\")}\
:host{all:initial;display:block;contain:content}\
:host(.plain) .root{color:var(--fg)}:host(.plain) a{color:var(--accent-text)}\
@media screen{:host(.dark){color-scheme:dark;--link:var(--accent-text)}:host(.dark) .root{color:var(--fg)}}\
.root{font:14px/1.5 var(--ui-font,-apple-system),\"Adwaita Sans\",Cantarell,\"Segoe UI\",Roboto,Helvetica,Arial,sans-serif;\
color:#1d1d20;overflow-wrap:break-word;overflow-x:auto;container-type:inline-size}\
.mailrs-html:dir(rtl),.mailrs-body:dir(rtl){overflow-x:auto}\
img{max-width:100cqw !important;height:auto !important}\
table{max-width:100%}a{color:var(--link,#1c71d8)}\
.markdown table{border-collapse:collapse}\
.markdown th,.markdown td{border:1px solid color-mix(in srgb,currentColor 30%,transparent);padding:4px 10px}\
.markdown th{background:color-mix(in srgb,currentColor 8%,transparent)}\
a:focus-visible{outline:2px solid var(--accent,#1c71d8);outline-offset:2px}";

/// The button that shows the quoted history, drawn in the page's colours
/// and, on mail that keeps its white page, in the grey Gmail uses. It sits
/// in the page for a text body and in the shadow root for an HTML one.
const TRIMMED_CSS: &str = "details.trimmed{margin:10px 0 0}\
details.trimmed[open]>summary{margin-bottom:10px}\
details.trimmed>summary{display:inline-block;list-style:none;padding:0 7px;height:12px;border-radius:6px;\
background:#e8eaed;color:#5f6368;font:700 11px/10px sans-serif;letter-spacing:1px;cursor:pointer;\
user-select:none;white-space:nowrap;vertical-align:middle;transition:background-color 120ms ease}\
details.trimmed>summary::-webkit-details-marker{display:none}\
details.trimmed>summary:hover{background:#dadce0}\
details.trimmed>summary:focus-visible{outline:2px solid #1c71d8;outline-offset:2px}\
:host(.plain) details.trimmed>summary,:host(.dark) details.trimmed>summary,.text details.trimmed>summary{\
background:color-mix(in srgb,var(--fg) 12%,transparent);color:var(--dim)}\
:host(.plain) details.trimmed>summary:hover,:host(.dark) details.trimmed>summary:hover,.text details.trimmed>summary:hover{\
background:color-mix(in srgb,var(--fg) 20%,transparent)}\
:host(.plain) details.trimmed>summary:focus-visible,.text details.trimmed>summary:focus-visible{\
outline-color:var(--accent)}";

/// The page's column: at most this wide, with this much room at each side
/// of its text. The cards GTK lays above the page (`ui::page_column`)
/// take the same column, so their edges line up with the text under them.
pub const PAGE_MAX_WIDTH: i32 = 980;
pub const PAGE_SIDE: i32 = 36;
/// At or under this width the page keeps less room at its sides.
pub const PAGE_NARROW: i32 = 560;
pub const PAGE_NARROW_SIDE: i32 = 14;

/// The two colours a GTK theme hands the page: its view background and
/// its window text. The rest of the palette is mixed from them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageColors {
    pub bg: Rgba,
    pub fg: Rgba,
}

/// A colour by its channels, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

// A theme's colours are compared to tell whether the page has to load
// again, and a colour a theme names is never NaN.
impl Eq for Rgba {}

impl Rgba {
    /// The colour as CSS, written the way GDK writes one: `rgb(r,g,b)`
    /// when the alpha, as a double, is over 0.999, otherwise
    /// `rgba(r,g,b,a)` with the alpha in C's `%g` form, so a page drawn
    /// from it stays the same.
    pub fn css(self) -> String {
        let byte = |c: f32| (0.5 + f64::from(c.clamp(0.0, 1.0)) * 255.0) as i32;
        let (r, g, b) = (byte(self.red), byte(self.green), byte(self.blue));
        if f64::from(self.alpha) > 0.999 {
            format!("rgb({r},{g},{b})")
        } else {
            let alpha = shortest(f64::from(self.alpha.clamp(0.0, 1.0)));
            format!("rgba({r},{g},{b},{alpha})")
        }
    }
}

/// An alpha from 0 to 1 as C's `printf("%g")` writes it: six significant
/// digits, trailing zeros dropped, and an exponent under 0.0001.
fn shortest(alpha: f64) -> String {
    if alpha == 0.0 {
        return "0".into();
    }
    let trim = |digits: &str| match digits.contains('.') {
        true => digits
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        false => digits.to_string(),
    };
    let rounded = format!("{alpha:.5e}");
    let (mantissa, power) = rounded.split_once('e').unwrap_or((&rounded, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    if power < -4 {
        return format!("{}e-{:02}", trim(mantissa), -power);
    }
    let decimals = usize::try_from(5 - power).unwrap_or(0);
    trim(&format!("{alpha:.decimals$}"))
}

/// The conversation page's colours in one theme.
pub struct PagePalette {
    pub bg: String,
    pub fg: String,
    /// Secondary text: counts, addresses, dates, recipients, quotes.
    pub dim: String,
    pub card: String,
    pub line: String,
    pub hover: String,
    /// What a message sits on.
    pub surface: String,
}

/// The page's palette under a GTK theme: `colors` as it gives them, and
/// cards, lines and surface mixed from its text colour. Secondary text
/// keeps enough opacity to read against both the page and the message.
pub fn themed_palette(dark: bool, colors: &PageColors) -> PagePalette {
    let (bg, fg) = (colors.bg.css(), colors.fg.css());
    let over = |strength: u8| format!("color-mix(in srgb,{fg} {strength}%,transparent)");
    let (dim, card, line, hover, surface) = match dark {
        true => (58, 8, 9, 4, 7),
        false => (60, 5, 8, 3, 4),
    };
    PagePalette {
        dim: themed_dim(colors, dim, surface),
        card: over(card),
        line: over(line),
        hover: over(hover),
        surface: format!("color-mix(in srgb,{fg} {surface}%,{bg})"),
        bg,
        fg,
    }
}

/// Secondary text raises its opacity toward AA on the page and message.
/// A theme may already make its foreground translucent, so its alpha
/// cannot be multiplied by the page's dimming share again.
fn themed_dim(colors: &PageColors, strength: u8, surface: u8) -> String {
    let (fg, bg) = (colors.fg, colors.bg);
    let ink = [fg.red, fg.green, fg.blue];
    let page = [bg.red, bg.green, bg.blue];
    let blend = |under: [f32; 3], alpha: f32| {
        std::array::from_fn::<_, 3, _>(|i| ink[i] * alpha + under[i] * (1.0 - alpha))
    };
    let message = blend(page, fg.alpha * f32::from(surface) / 100.0);
    let luminance = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(|c| {
            let c = f64::from(c);
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let mut dim = fg;
    for opacity in strength..=100 {
        let alpha = f32::from(opacity) / 100.0;
        dim.alpha = alpha;
        if [page, message].into_iter().all(|under| {
            let paper = luminance(under);
            let text = luminance(blend(under, alpha));
            (paper.max(text) + 0.05) / (paper.min(text) + 0.05) >= 4.55
        }) {
            break;
        }
    }
    dim.css()
}

/// A message sits on a surface a step away from the page: lighter in a
/// dark window, darker in a light one, so an open message reads as a
/// sheet rather than as more page.
pub fn page_palette(dark: bool) -> PagePalette {
    let own = |s: &str| s.to_string();
    if dark {
        PagePalette {
            bg: own("#1e1e21"),
            fg: own("#ffffff"),
            dim: own("rgba(255,255,255,0.58)"),
            card: own("rgba(255,255,255,0.08)"),
            line: own("rgba(255,255,255,0.09)"),
            hover: own("rgba(255,255,255,0.04)"),
            surface: own("#2b2b30"),
        }
    } else {
        PagePalette {
            bg: own("#ffffff"),
            fg: own("rgba(0,0,6,0.84)"),
            // At 52 % the dim text read 4.3:1 on the page, under the
            // 4.5:1 WCAG asks of 12.5 px text; 60 % reads 5.7:1 there and
            // 5.2:1 on a message's surface, and stays well under the body.
            dim: own("rgba(0,0,6,0.6)"),
            card: own("rgba(0,0,6,0.05)"),
            line: own("rgba(0,0,6,0.08)"),
            hover: own("rgba(0,0,6,0.03)"),
            surface: own("#f4f4f6"),
        }
    }
}

/// The page's style. A thread opened before its bodies are stored would
/// show "Loading…" in each open message and then jump as the bodies took
/// its place. While an open message is loading, the settle animation keeps
/// what is on the page transparent for its first 600 ms, and the page shows
/// the moment the bodies are patched in. A slow server still gets its
/// loading state after that. The 600 ms count from the page's load, so a
/// body that goes back to loading later, such as one the engine opened,
/// never hides the page again.
///
/// It must not use `visibility` or hide the body itself: WebKit keeps the
/// page before on screen until the new one has something visible, or until
/// its last remote picture is in.
fn page_css(theme: &Theme) -> String {
    let PagePalette {
        bg,
        fg,
        dim,
        card,
        line,
        hover,
        surface,
    } = match &theme.colors {
        Some(colors) => themed_palette(theme.dark, colors),
        None => page_palette(theme.dark),
    };
    // A dark window still prints on white paper.
    let paper = if theme.dark {
        let light = page_palette(false);
        format!(
            "@media print{{:root{{color-scheme:light;--bg:{};--fg:{};--dim:{};--card:{};--line:{};--hover:{};--surface:{};\
--accent-text:color-mix(in srgb,{} 60%,#000);--caution:#8f5902}}{}}}",
            light.bg,
            light.fg,
            light.dim,
            light.card,
            light.line,
            light.hover,
            light.surface,
            theme.accent,
            cards::colors(false),
        )
    } else {
        String::new()
    };
    format!(
        ":root{{color-scheme:{scheme};--bg:{bg};--fg:{fg};--dim:{dim};--card:{card};--line:{line};--hover:{hover};--surface:{surface};--accent:{accent};--accent-text:{accent_text};--caution:{caution}{font}}}\
html{{background:var(--bg)}}\
body{{margin:0 auto;max-width:{PAGE_MAX_WIDTH}px;padding:20px {PAGE_SIDE}px 64px;color:var(--fg);\
font:15px/1.5 var(--ui-font,\"Adwaita Sans\"),Cantarell,system-ui,sans-serif;-webkit-font-smoothing:antialiased}}\
.thread h1{{font-size:22px;line-height:1.25;font-weight:800;letter-spacing:-0.01em;margin:0}}\
.thread .headline{{display:flex;align-items:flex-start;gap:12px}}\
.thread .headline h1{{flex:1;min-width:0}}\
.thread p{{margin:4px 0 4px;color:var(--dim);font-size:12.5px}}\
.summarize{{flex:none;display:inline-flex;align-items:center;gap:6px;padding:5px 12px;margin:7px 0 -10px;line-height:20px;\
border-radius:999px;background:color-mix(in srgb,var(--accent) 12%,var(--bg));color:var(--accent-text);\
font-size:13px;font-weight:700;text-decoration:none;transition:background-color 120ms ease}}\
.summarize::before{{content:\"\";width:16px;height:16px;background:var(--accent-text);\
-webkit-mask:url(\"{SPARKLE}\") center/contain no-repeat}}\
.summarize:hover{{background:color-mix(in srgb,var(--accent) 18%,var(--bg))}}\
.summarize:active{{transform:scale(0.97)}}\
.summarize:focus-visible{{outline:2px solid var(--accent);outline-offset:2px}}\
.message{{position:relative;border-top:1px solid var(--line);padding:16px 12px 18px;margin:0 -12px;border-radius:12px}}\
.thread+.message{{border-top-color:transparent}}\
.message.collapsed:hover{{background:var(--hover)}}\
.header{{display:grid;grid-template-columns:40px minmax(0,1fr) auto auto 28px;\
column-gap:12px;align-items:center;color:inherit}}\
.chev{{grid-column:3;grid-row:1;width:16px;height:16px;margin-right:-6px;background:var(--dim);opacity:0;\
-webkit-mask:url(\"{CHEV}\") center/14px no-repeat;\
transition:transform 200ms cubic-bezier(0.23,1,0.32,1),opacity 120ms ease}}\
.message:hover .chev,.toggle:focus-visible~.chev{{opacity:.7}}\
.expanded .chev{{transform:rotate(180deg)}}\
a:focus-visible,summary:focus-visible,.event-slot:focus-visible{{outline:2px solid var(--accent);outline-offset:2px}}\
.toggle:focus-visible{{outline:2px solid var(--accent);outline-offset:-3px;border-radius:12px}}\
.toggle{{position:absolute;inset:0;border-radius:12px}}\
.menu{{position:relative;grid-column:5;grid-row:1;width:28px;height:28px;margin-left:8px;padding:0;border:0;border-radius:8px;\
background:transparent;cursor:pointer;color:var(--dim);display:flex;align-items:center;justify-content:center;transition:background-color 120ms ease}}\
.menu::before{{content:\"\";width:16px;height:16px;background:currentColor;-webkit-mask:url(\"{DOTS}\") center/contain no-repeat}}\
.menu:hover{{background:var(--hover);color:var(--fg)}}\
.menu:active{{transform:scale(0.95)}}\
.menu:focus-visible{{outline:2px solid var(--accent);outline-offset:1px}}\
.expanded .header{{position:relative}}\
.expanded .toggle{{inset:-16px -12px -10px;cursor:pointer}}\
.fold{{position:relative}}\
.avatar{{position:relative;grid-row:span 2;align-self:start;width:40px;height:40px;border-radius:50%;display:flex;align-items:center;\
justify-content:center;overflow:hidden;color:#fff;font-weight:700;font-size:15px;letter-spacing:0.02em;text-decoration:none}}\
.who{{position:relative;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
.name{{font-weight:800;color:inherit;text-decoration:none}}\
.name:hover{{text-decoration:underline}}\
.unread .name::before{{content:'';display:inline-block;width:8px;height:8px;border-radius:50%;\
background:var(--accent);margin-right:7px;vertical-align:1px}}\
.address{{color:var(--dim);font-size:12.5px;font-weight:500;margin-left:8px}}\
.date{{grid-column:4;grid-row:1;color:var(--dim);font-size:12.5px;white-space:nowrap}}\
.line{{grid-column:2 / 5;color:var(--dim);font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
.line.to{{position:relative;overflow:visible;white-space:normal;padding-right:96px;pointer-events:none}}\
.line.to details{{pointer-events:auto}}\
.line.to .recipients{{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
.line.to summary{{position:absolute;top:0;right:0;list-style:none;display:flex;align-items:center;gap:4px;\
color:var(--accent-text);font-weight:700;cursor:pointer;user-select:none;border-radius:6px}}\
.line.to summary::-webkit-details-marker{{display:none}}\
.line.to summary::after{{content:\"\";width:12px;height:12px;background:currentColor;\
-webkit-mask:url(\"{CHEV}\") center/12px no-repeat;transition:transform 200ms cubic-bezier(0.23,1,0.32,1)}}\
.line.to details[open]>summary::after{{transform:rotate(180deg)}}\
.line.to summary:focus-visible{{outline:2px solid var(--accent);outline-offset:2px}}\
table.details td,table.details th{{user-select:text}}\
table.details{{margin:8px 0 2px;border-collapse:collapse;font-size:13px;line-height:1.45}}\
table.details th{{text-align:right;font-weight:normal;color:var(--dim);padding:1px 10px 1px 0;\
vertical-align:top;white-space:nowrap}}\
table.details td{{text-align:left;color:var(--fg);padding:1px 0;word-break:break-word}}\
table.details .warn{{color:#c0392b}}\
.collapsed .to,.collapsed .address,.expanded .snippet,.expanded .clip.mark{{display:none}}\
.clip.mark{{display:inline-block;width:12px;height:12px;margin-right:6px;vertical-align:-1px}}\
.collapsed .toggle{{cursor:pointer}}\
.fold{{display:grid;grid-template-rows:minmax(0,1fr);\
transition:grid-template-rows {fold}ms cubic-bezier(0.23,1,0.32,1),\
opacity 180ms cubic-bezier(0.23,1,0.32,1)}}\
.folded{{overflow:hidden;min-height:0}}\
.collapsed .fold{{grid-template-rows:minmax(0,0fr);opacity:0}}\
.shut .folded{{content-visibility:hidden}}\
.message{{transition:background-color 120ms ease}}\
.attachment,.attachment .get{{transition:background-color 120ms ease,opacity 120ms ease}}\
@media (prefers-reduced-motion:reduce){{.fold,.message{{transition:none}}}}\
.event-slot{{height:var(--event-card,0px);margin:20px 0 24px;outline:none}}\
@media print{{.event-slot{{display:none}}}}\
{cards}\
.body{{margin:14px 0 2px 52px}}\
.text{{white-space:pre-wrap;overflow-wrap:anywhere}}\
.body.text{{margin-left:0}}\
.body.status,.html{{background:var(--surface);border-radius:12px;padding:14px;\
border:1px solid var(--line);overflow:hidden;margin-left:0}}\
.html{{background:#fff}}@media screen{{.html.dark{{background:var(--ground,var(--surface))}}}}\
.body-frame{{contain:paint;margin:14px 0 2px}}.body-frame>.html{{margin:0}}\
.link-warning{{margin:14px 0;padding:12px 14px;border-radius:10px;background:color-mix(in srgb,var(--caution) 9%,var(--bg));border:1px solid var(--line);font-size:13px}}\
.link-warning strong{{color:var(--caution)}}\
.link-warning p{{margin:3px 0 0;color:var(--fg)}}\
#mailrs-link-preview{{position:fixed;bottom:0;right:0;z-index:1000;box-sizing:border-box;max-width:min(640px,100%);width:max-content;padding:7px 12px;background:var(--surface);color:var(--fg);border:1px solid var(--line);border-bottom:0;border-right:0;border-radius:8px 0 0 0;font-size:12px;line-height:1.4;pointer-events:none;text-align:left;direction:ltr;unicode-bidi:isolate}}\
#mailrs-link-preview[hidden]{{display:none}}\
#mailrs-link-preview strong,#mailrs-link-preview span,#mailrs-link-preview small{{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
#mailrs-link-preview span{{color:var(--dim)}}\
#mailrs-link-preview small{{font-size:12px;white-space:normal;max-width:50ch}}\
#mailrs-link-preview.caution small{{color:var(--caution);font-weight:600}}\
@media print{{#mailrs-link-preview{{display:none}}}}\
.html.plain{{background:none;border:none;padding:0;border-radius:0}}\
.status{{color:var(--dim);font-style:italic}}\
@keyframes settle{{from,to{{--settle:0}}}}\
body{{animation:settle 0s}}\
body:has(.expanded .loading){{animation-duration:600ms}}\
body:has(.expanded .loading)>*{{opacity:var(--settle,1)}}\
.unreadable{{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:10px 16px}}\
.unreadable .pill{{font-style:normal}}\
blockquote.quote{{margin:6px 0;padding:0 0 0 12px;border-left:3px solid color-mix(in srgb,var(--accent) 45%,transparent);color:var(--dim)}}\
.signature{{color:var(--dim)}}{trimmed}{receipts}\
a{{color:var(--accent-text)}}{sender}\
.attachments{{display:flex;flex-wrap:wrap;gap:8px;margin:14px 0 0 52px}}\
.attachments:has(+.body.text){{margin-left:0}}\
.attachment{{display:inline-flex;align-items:center;border-radius:10px;background:var(--card);\
color:inherit;text-decoration:none;font-size:13px;max-width:340px;overflow:hidden}}\
.attachment:hover{{background:color-mix(in srgb,var(--card) 100%,var(--fg) 6%)}}\
.attachment .open{{display:inline-flex;align-items:center;gap:8px;padding:8px 4px 8px 12px;\
color:inherit;text-decoration:none;min-width:0}}\
.attachment.all{{padding:8px 12px}}\
.attachment .file{{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
.attachment .size{{color:var(--dim);white-space:nowrap}}\
.attachment .get{{width:28px;align-self:stretch;flex:none;background:var(--dim);\
-webkit-mask:url(\"{DOWN}\") center/16px no-repeat;opacity:.6}}\
.attachment .get:hover{{opacity:1;background:var(--accent)}}\
.thumb{{width:32px;height:32px;flex:none;border-radius:5px;object-fit:cover;background:var(--card)}}\
.clip{{width:16px;height:16px;flex:none;background:var(--dim);-webkit-mask:url(\"{CLIP}\") center/contain no-repeat}}\
@media (max-width:{PAGE_NARROW}px){{body{{padding:18px {PAGE_NARROW_SIDE}px 40px}}.body,.attachments{{margin-left:0}}.thread h1{{font-size:20px}}\
.address{{display:none}}.message{{padding:14px 8px 16px;margin:0 -8px}}.chev{{display:none}}}}{paper}",
        caution = if theme.dark { "#f8e45c" } else { "#8f5902" },
        fold = FOLD_MS,
        trimmed = TRIMMED_CSS,
        receipts = receipt::css(theme.dark),
        sender = sender::css(theme.dark),
        cards = cards::css(theme.dark),
        scheme = if theme.dark { "dark" } else { "light" },
        accent = theme.accent,
        accent_text = theme.accent_text,
        // Without a font from the desktop, var(--ui-font) falls back to
        // the stack after it.
        font = match theme.font.is_empty() {
            true => String::new(),
            false => format!(";--ui-font:{}", theme.font),
        },
    )
}

const CLIP: &str = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
<path fill='black' d='M10.5 2A3.5 3.5 0 0 0 7 5.5v5a1.5 1.5 0 0 0 3 0V6h-1v4.5a.5.5 0 0 1-1 0v-5a2.5 2.5 0 0 1 5 0v6a3.5 3.5 0 0 1-7 0V5H5v6.5a4.5 4.5 0 0 0 9 0v-6A3.5 3.5 0 0 0 10.5 2z'/></svg>";

/// The chevron beside a message's date, which says the header opens it.
const CHEV: &str = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
<path fill='black' d='M8 10.9 3.3 6.2l1-1L8 8.9l3.7-3.7 1 1z'/></svg>";

/// The three dots on a message's menu button.
const DOTS: &str = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
<circle fill='black' cx='3' cy='8' r='1.4'/><circle fill='black' cx='8' cy='8' r='1.4'/><circle fill='black' cx='13' cy='8' r='1.4'/></svg>";

const DOWN: &str = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
<path fill='black' d='M7.5 1.5h1v8.3l3-3 .7.7-4.2 4.2-4.2-4.2.7-.7 3 3V1.5zM3 13h10v1H3z'/></svg>";

/// The sparkle on the Summarize pill, drawn as the mockup draws it.
const SPARKLE: &str = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
<path fill='none' stroke='black' stroke-width='1.6' stroke-linejoin='round' \
d='M8 2 9.3 6.7 14 8 9.3 9.3 8 14 6.7 9.3 2 8 6.7 6.7Z'/></svg>";

#[cfg(test)]
mod tests {
    #[test]
    fn quotes_and_signatures_without_end_do_not_overflow_the_stack() {
        let deep = super::render_text(&format!("hi\n{} <b>x", ">".repeat(100_000)));
        assert!(deep.ends_with("</blockquote>") && deep.contains("&lt;b&gt;x"));
        let signed = super::render_text(&"-- \n".repeat(100_000));
        assert!(signed.starts_with("<div class=\"signature\">"));
    }

    /// GDK wrote these before the page did; `app` checks the two against
    /// each other over many more.
    #[test]
    fn a_colour_is_written_as_gdk_writes_it() {
        let css = |red, green, blue, alpha| {
            super::Rgba {
                red,
                green,
                blue,
                alpha,
            }
            .css()
        };
        assert_eq!(css(1.0, 1.0, 1.0, 1.0), "rgb(255,255,255)");
        assert_eq!(css(0.0, 0.0, 0.0, 0.8), "rgba(0,0,0,0.8)");
        assert_eq!(css(0.2, 0.4, 0.6, 0.58), "rgba(51,102,153,0.58)");
        assert_eq!(css(0.2, 0.4, 0.6, 0.00001), "rgba(51,102,153,1e-05)");
        assert_eq!(css(0.2, 0.4, 0.6, 0.0), "rgba(51,102,153,0)");
    }

    /// Mail keeps its own layout: no column squeezed to a letter a line,
    /// and a newsletter's own width limit is not overridden.
    #[test]
    fn a_body_keeps_its_columns_and_its_own_width() {
        assert!(!HTML_BODY_CSS.contains("anywhere"), "{HTML_BODY_CSS}");
        assert!(
            HTML_BODY_CSS.contains("table{max-width:100%}"),
            "{HTML_BODY_CSS}"
        );
    }

    /// A hidden body kept the message before on screen until the last
    /// remote picture was in.
    #[test]
    fn only_a_page_with_a_loading_body_starts_out_of_sight() {
        let css = page_css(&theme());
        assert!(css.contains("@keyframes settle{from,to{--settle:0}}"));
        assert!(css.contains("body{animation:settle 0s}"));
        assert!(css.contains("body:has(.expanded .loading){animation-duration:600ms}"));
        assert!(css.contains("body:has(.expanded .loading)>*{opacity:var(--settle,1)}"));
        assert!(!css.contains("{visibility:hidden"));
    }

    /// Tables drawn from Markdown get a grid, and the rules name the
    /// Markdown wrapper so a sender's own tables keep their layout.
    #[test]
    fn only_markdown_tables_get_a_grid() {
        for rule in HTML_BODY_CSS
            .split('}')
            .filter(|rule| rule.contains("border:1px"))
        {
            assert!(rule.starts_with(".markdown "), "{rule}");
        }
        assert!(HTML_BODY_CSS.contains(".markdown th,.markdown td{border:1px solid"));
    }

    /// A picture's width limit is the message's width, not its cell's.
    /// A percentage let a table cell count a picture as zero wide, and a
    /// row whose middle cell asked for all the width lost the picture
    /// beside it: GitHub's red cross next to a failed job never showed.
    #[test]
    fn a_picture_in_a_table_cell_keeps_its_size() {
        assert!(
            HTML_BODY_CSS.contains("container-type:inline-size"),
            "{HTML_BODY_CSS}"
        );
        assert!(
            HTML_BODY_CSS.contains("img{max-width:100cqw !important;height:auto !important}"),
            "{HTML_BODY_CSS}"
        );
    }

    /// Fontconfig answers Helvetica with Nimbus Sans, whose line metrics
    /// set a table cell's text higher than Arial's do. GitHub's annotation
    /// count sat above its icon because of it; Chrome picks Liberation Sans.
    #[test]
    fn helvetica_is_drawn_in_liberation_sans() {
        assert!(
            HTML_BODY_CSS
                .starts_with("@font-face{font-family:Helvetica;src:local(\"Liberation Sans\")"),
            "{HTML_BODY_CSS}"
        );
    }

    use std::collections::HashMap;
    use std::rc::Rc;

    use mailrs_domain::{Address, Attachment, MessageBody, MessageMeta, ReadReport};

    use super::*;

    /// A message of a megabyte of HTML with hundreds of logos in it, which
    /// the page asks about each time it draws.
    fn many_inline_pictures() -> MessageBody {
        let count = 300;
        let mut html = String::new();
        for n in 0..count {
            html.push_str(&format!("<img src=\"cid:logo{n}\">"));
        }
        html.push_str(&"<p>Padding to make the message long.</p>".repeat(30_000));
        MessageBody {
            html: Some(html),
            attachments: (0..count)
                .map(|n| Attachment {
                    part_id: format!("{}", n + 2),
                    filename: format!("logo{n}.png"),
                    mime_type: "image/png".into(),
                    size: 100,
                    attachment_id: Some(format!("a{n}")),
                    content_id: Some(format!("logo{n}")),
                })
                .collect(),
            ..MessageBody::default()
        }
    }

    #[test]
    fn a_message_with_hundreds_of_inline_pictures_reads_its_html_once_to_list_its_files() {
        let body = many_inline_pictures();
        let mut html = String::new();
        let started = std::time::Instant::now();
        let shown = shown_images(&body);
        render_attachments(&mut html, "m1", &body, &shown, &HashMap::new());
        assert!(html.is_empty(), "the body shows every one");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    fn meta(id: &str, name: &str, labels: &[&str]) -> MessageMeta {
        let mut meta = MessageMeta {
            account_id: 1,
            id: id.into(),
            thread_id: "t1".into(),
            rfc822_msgid: None,
            from: Some(Address {
                name: Some(name.into()),
                email: "ann@example.com".into(),
            }),
            to: vec![
                Address {
                    name: None,
                    email: "me@example.com".into(),
                },
                Address {
                    name: Some("Bob Smith".into()),
                    email: "bob@example.com".into(),
                },
            ],
            cc: vec![],
            subject: "Hello".into(),
            date: 1_700_000_000_000,
            snippet: format!("snippet of {id}"),
            size: 10,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        };
        let labels: Vec<String> = labels.iter().map(|l| l.to_string()).collect();
        mailrs_gmail::labels::set_label_ids(&mut meta, &labels);
        meta
    }

    fn theme() -> Theme {
        Theme {
            dark: false,
            accent: "#3584e4".into(),
            accent_text: "#1a5fb4".into(),
            summarize: false,
            colors: None,
            font: String::new(),
        }
    }

    #[test]
    fn the_page_puts_the_desktop_font_first() {
        let css = page_css(&Theme {
            font: "\"Ubuntu Sans\"".into(),
            ..theme()
        });
        assert!(css.contains("--ui-font:\"Ubuntu Sans\""), "{css}");
        assert!(
            css.contains("font:15px/1.5 var(--ui-font,\"Adwaita Sans\")"),
            "{css}"
        );
    }

    #[test]
    fn attachments_under_a_text_body_start_where_its_words_do() {
        assert!(page_css(&theme()).contains(".attachments:has(+.body.text){margin-left:0}"));
    }

    #[test]
    fn a_mail_body_that_names_no_font_takes_the_desktop_font() {
        assert!(HTML_BODY_CSS.contains("font:14px/1.5 var(--ui-font,-apple-system)"));
    }

    /// HTML that paints nothing of its own reads like plain text, so it
    /// sits on the page the same way, with no sheet round it.
    #[test]
    fn html_that_paints_nothing_has_no_sheet() {
        let html = page("s", vec![]);
        let rule = html
            .split('}')
            .find(|rule| rule.split('{').next() == Some(".html.plain"))
            .expect("a rule for plain HTML");
        for word in ["background:none", "border:none", "padding:0"] {
            assert!(rule.contains(word), "{rule}");
        }
    }

    /// Ruling R8: a plain-text body sits on the page as the mockup draws
    /// it, starting at the avatar's column; HTML and status lines keep
    /// their sheet.
    #[test]
    fn a_plain_text_body_has_no_sheet() {
        let html = page("s", vec![]);
        let rules: Vec<&str> = html
            .split('}')
            .filter(|rule| {
                rule.split('{')
                    .next()
                    .is_some_and(|selectors| selectors.split(',').any(|s| s.trim() == ".body.text"))
            })
            .collect();
        assert_eq!(rules.len(), 1, "{rules:?}");
        for word in ["background", "border", "padding"] {
            assert!(!rules[0].contains(word), "{rules:?}");
        }
        assert!(rules[0].contains("margin-left:0"), "{rules:?}");
        assert!(
            html.contains(".body.status,.html{background:var(--surface)"),
            "HTML and status bodies keep the sheet"
        );
    }

    fn page(subject: &str, views: Vec<MessageView>) -> String {
        page_with(subject, views, &HashMap::new())
    }

    fn page_with(subject: &str, views: Vec<MessageView>, photos: &Photos) -> String {
        let me = ["me@example.com".to_string()];
        render(
            &Conversation {
                subject,
                messages: views,
                me: Me {
                    addresses: &me,
                    several: false,
                },
                photos,
                allow_remote: false,
            },
            &theme(),
        )
    }

    /// Writes a page with one long collapsed message to `PM_DUMP_PAGE`,
    /// for a by-hand check of the fold in a real engine. Does nothing
    /// without that variable.
    #[test]
    fn dump_a_page_for_the_animation_check() {
        let Ok(path) = std::env::var("PM_DUMP_PAGE") else {
            return;
        };
        let one = meta("m1", "Kites", &[]);
        let body = MessageBody {
            text: Some("line\n".repeat(40)),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "Kites",
            vec![MessageView {
                meta: &one,
                body: BodyState::Loaded(&body),
                expanded: false,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        std::fs::write(path, html).expect("the page is written");
    }

    #[test]
    fn mail_that_picks_no_colours_takes_the_window_s_own() {
        let plain = meta("m1", "Kites", &[]);
        let body = MessageBody {
            html: Some("<div dir=\"ltr\">Hello,<br><br>Monday works.</div>".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let view = |body: &'static MessageBody, meta: &'static MessageMeta, paints| MessageView {
            meta,
            body: BodyState::Loaded(body),
            expanded: true,
            thumbnails: &no_thumbs,
            shown: Vec::new(),
            // Both fixtures are already clean.
            event_slot: false,
            cards: &[],
            images: false,
            receipt: None,
            read_by: None,
            warning: None,
            sanitized: body.html.as_deref().map(|html| Sanitized {
                html,
                paints,
                history: None,
                styled: true,
            }),
        };
        let html = page(
            "Kites",
            vec![view(
                Box::leak(Box::new(body)),
                Box::leak(Box::new(plain)),
                false,
            )],
        );
        assert!(html.contains("body html plain"), "{html}");

        let painted = meta("m2", "Sale", &[]);
        let loud = MessageBody {
            html: Some("<table bgcolor=\"#ffffff\"><tr><td>Sale</td></tr></table>".into()),
            ..Default::default()
        };
        let html = page(
            "Sale",
            vec![view(
                Box::leak(Box::new(loud)),
                Box::leak(Box::new(painted)),
                true,
            )],
        );
        assert!(
            html.contains("body html\""),
            "a newsletter keeps its white page: {html}"
        );
    }

    #[test]
    fn subjects_and_names_are_escaped() {
        let evil = meta("m1", "<img src=x onerror=alert(1)>", &[]);
        let body = MessageBody {
            text: Some("hi".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "<script>alert(1)</script>",
            vec![MessageView {
                meta: &evil,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(
            !html.contains("<script>alert") && !html.contains("<img src=x"),
            "{html}"
        );
        assert!(html.contains("&lt;script&gt;"));
    }

    /// Tab walks the page's links, its summaries and the invitation's
    /// slot. Each kind has to show where the focus is, or a keyboard user
    /// presses Tab with nothing on screen changing.
    #[test]
    fn every_kind_of_stop_tab_reaches_in_the_page_shows_a_focus_ring() {
        let css = page_css(&theme());
        for stop in [
            "a:focus-visible",
            "summary:focus-visible",
            ".event-slot:focus-visible",
        ] {
            assert!(css.contains(stop), "no ring for {stop}");
        }
        // An HTML body sits in a shadow root the page's rules do not
        // reach, so its links need a ring of their own.
        assert!(
            HTML_BODY_CSS.contains("a:focus-visible"),
            "no ring for links in an HTML body"
        );
    }

    /// WebKit sizes a plain `1fr` track from a cache that a change of the
    /// page's width does not clear, so a fold laid out wide stayed as short
    /// as it was after the window narrowed and clipped the text below. A
    /// track that cannot be smaller than nothing is sized from the item's
    /// current height. Both ends keep the same shape so the row still
    /// animates between them.
    #[test]
    fn the_fold_row_follows_the_content_when_the_width_changes() {
        let css = page_css(&theme());
        assert!(
            css.contains(".fold{display:grid;grid-template-rows:minmax(0,1fr);"),
            "{css}"
        );
        assert!(
            css.contains(".collapsed .fold{grid-template-rows:minmax(0,0fr);opacity:0}"),
            "{css}"
        );
    }

    #[test]
    fn a_contact_photo_replaces_the_initials() {
        let from_ann = meta("m1", "Ann Lee", &[]);
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let view = || MessageView {
            meta: &from_ann,
            body: BodyState::Loaded(&body),
            expanded: false,
            thumbnails: &no_thumbs,
            shown: Vec::new(),
            event_slot: false,
            cards: &[],
            images: false,
            receipt: None,
            read_by: None,
            warning: None,
            sanitized: None,
        };
        let initials = page("Hi", vec![view()]);
        assert!(initials.contains(">AL</a>"), "{initials}");

        let photos = ann_s_photo();
        let with_photo = page_with("Hi", vec![view()], &photos);
        assert!(
            with_photo.contains("background:center/cover url(\"data:image/jpeg;base64,AAAA\")"),
            "{with_photo}"
        );
        assert!(!with_photo.contains(">AL</a>"));
        // Either way the face opens the sender's card.
        for html in [initials, with_photo] {
            assert!(
                html.contains("href=\"mailrs:contact/ann@example.com\""),
                "{html}"
            );
        }
    }

    fn ann_s_photo() -> Photos {
        HashMap::from([(
            "ann@example.com".to_string(),
            Rc::from("data:image/jpeg;base64,AAAA"),
        )])
    }

    /// A long thread from one sender carries their photo once, however
    /// many of their messages it holds, and every one shows it.
    #[test]
    fn a_sender_s_photo_is_in_the_page_once() {
        let metas: Vec<MessageMeta> = (1..=3)
            .map(|n| meta(&format!("m{n}"), "Ann Lee", &[]))
            .collect();
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let views = metas
            .iter()
            .map(|meta| MessageView {
                meta,
                body: BodyState::Loaded(&body),
                expanded: false,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            })
            .collect();
        let html = page_with("Hi", views, &ann_s_photo());
        assert_eq!(html.matches("base64,AAAA").count(), 1, "{html}");
        assert_eq!(html.matches("class=\"avatar face-").count(), 3, "{html}");
    }

    #[test]
    fn collapsed_messages_show_a_snippet_and_expanded_ones_a_body() {
        let first = meta("m1", "Ann", &[]);
        let second = meta("m2", "Ann", &["UNREAD"]);
        let body = MessageBody {
            text: Some("the body".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "Hello",
            vec![
                MessageView {
                    meta: &first,
                    body: BodyState::Loaded(&body),
                    expanded: false,
                    thumbnails: &no_thumbs,
                    shown: Vec::new(),
                    event_slot: false,
                    cards: &[],
                    images: false,
                    receipt: None,
                    read_by: None,
                    warning: None,
                    sanitized: None,
                },
                MessageView {
                    meta: &second,
                    body: BodyState::Loaded(&body),
                    expanded: true,
                    thumbnails: &no_thumbs,
                    shown: Vec::new(),
                    event_slot: false,
                    cards: &[],
                    images: false,
                    receipt: None,
                    read_by: None,
                    warning: None,
                    sanitized: None,
                },
            ],
        );
        assert!(html.contains("message collapsed shut\" id=\"m-m1\""));
        assert!(
            html.contains(".shut .folded{content-visibility:hidden}"),
            "a message closed since the page loaded is not laid out"
        );
        assert!(
            html.contains(".collapsed .fold{grid-template-rows:minmax(0,0fr);opacity:0}"),
            "a collapsed message keeps its fold at no height"
        );
        assert_eq!(
            html.matches("<div class=\"fold\">").count(),
            2,
            "each message's body sits in a fold the animation can move"
        );
        assert!(html.contains("snippet of m1") && html.contains("snippet of m2"));
        assert_eq!(
            html.matches("the body").count(),
            2,
            "every body is in the page, so toggling needs no reload"
        );
        assert!(
            html.contains("href=\"mailrs:toggle/m1\"")
                && html.contains("href=\"mailrs:toggle/m2\"")
        );
        assert!(html.contains("message expanded unread"));
        assert!(html.contains("To: me, Bob Smith"));
        assert!(html.contains("2 messages"));
    }

    /// The event card is a widget laid over the page, so the page keeps
    /// room for it in the message that carries the invitation: after the
    /// header, before the body, inside the fold so it closes with them.
    #[test]
    fn the_message_with_the_invitation_keeps_a_place_for_its_card() {
        let first = meta("m1", "Ann", &[]);
        let second = meta("m2", "Ann", &[]);
        let body = MessageBody {
            text: Some("the body".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let view = |meta, event_slot| MessageView {
            meta,
            body: BodyState::Loaded(&body),
            expanded: true,
            thumbnails: &no_thumbs,
            shown: Vec::new(),
            sanitized: None,
            event_slot,
            cards: &[],
            images: false,
            receipt: None,
            read_by: None,
            warning: None,
        };
        let html = page("Hello", vec![view(&first, false), view(&second, true)]);
        assert_eq!(html.matches("class=\"event-slot\"").count(), 1);
        let second_starts = html.find("id=\"m-m2\"").expect("the second article");
        let slot = html.find("class=\"event-slot\"").expect("the slot");
        let folded = second_starts
            + html[second_starts..]
                .find("<div class=\"folded\">")
                .expect("the fold");
        let body = second_starts
            + html[second_starts..]
                .find("<div class=\"body")
                .expect("the body");
        assert!(
            folded < slot && slot < body,
            "the place sits in the fold, before the body"
        );
    }

    /// The card's buttons are widgets outside the page, so the keyboard
    /// reaches them through the place: it takes the focus in the page's
    /// own order and hands it to the card.
    #[test]
    fn the_place_for_the_card_takes_the_focus_under_the_card_s_name() {
        let m = meta("m1", "Ann", &[]);
        let no_thumbs = HashMap::new();
        let html = page(
            "Hello",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loading,
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                sanitized: None,
                event_slot: true,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
            }],
        );
        assert!(html.contains(
            "<div class=\"event-slot\" tabindex=\"0\" role=\"group\" aria-label=\"Invitation\"></div>"
        ));
    }

    #[test]
    fn an_html_body_sits_inside_a_shadow_root() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            html: Some("<p>Hi</p><script>bad()</script>".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: Some(Sanitized {
                    html: "<p>Hi</p>",
                    paints: false,
                    history: None,
                    styled: true,
                }),
            }],
        );
        assert!(html.contains("<template shadowrootmode=\"open\">"));
        assert!(
            html.contains("<div class=\"root\"><p>Hi</p></div>") && !html.contains("bad()"),
            "the page draws the cleaned copy it was given: {html}"
        );
    }

    #[test]
    fn an_image_the_body_shows_gets_no_row_and_everything_else_does() {
        let m = meta("m1", "Ann", &[]);
        let attachment = |name: &str, mime: &str, cid: Option<&str>| Attachment {
            part_id: name.into(),
            filename: name.into(),
            mime_type: mime.into(),
            size: 2048,
            attachment_id: Some(format!("att-{name}")),
            content_id: cid.map(str::to_string),
        };
        let body = MessageBody {
            text: Some("see attached".into()),
            html: Some("<p>Hi</p><img src=\"cid:logo\">".into()),
            attachments: vec![
                attachment("logo.png", "image/png", Some("logo")),
                attachment("report.pdf", "application/pdf", None),
                // Apple Mail and Outlook put a Content-ID on a photo they
                // mean you to save. The body never names it, so it is a file.
                attachment("holiday.jpg", "image/jpeg", Some("logo2")),
                attachment("invite.ics", "text/calendar", Some("cal")),
            ],
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: shown_images(&body),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("href=\"mailrs:attachment/m1/1\""));
        assert!(html.contains("report.pdf") && html.contains("2.0 KB"));
        assert!(html.contains("holiday.jpg"), "the body never shows it");
        assert!(html.contains("invite.ics"), "a file is a file, cid or not");
        assert!(!html.contains("logo.png"), "the body already shows it");
    }

    #[test]
    fn a_picture_shows_on_its_row_and_several_files_offer_save_all() {
        let m = meta("m1", "Ann", &[]);
        let attachment = |name: &str, mime: &str, id: &str| Attachment {
            part_id: name.into(),
            filename: name.into(),
            mime_type: mime.into(),
            size: 2048,
            attachment_id: Some(id.into()),
            content_id: None,
        };
        let body = MessageBody {
            text: Some("two files".into()),
            attachments: vec![
                attachment("cat.png", "image/png", "att-1"),
                attachment("report.pdf", "application/pdf", "att-2"),
            ],
            ..Default::default()
        };
        let mut no_thumbs = HashMap::new();
        no_thumbs.insert(
            "att-1".to_string(),
            "data:image/png;base64,AAAA".to_string(),
        );
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("<img class=\"thumb\" src=\"data:image/png;base64,AAAA\""));
        // The file with no picture keeps the paperclip.
        assert!(html.contains("<span class=\"clip\"></span><span class=\"file\">report.pdf"));
        assert!(html.contains("href=\"mailrs:preview/m1/0\""));
        assert!(html.contains("href=\"mailrs:attachment/m1/1\""));
        assert!(html.contains("href=\"mailrs:attachments/m1\""));
        assert!(html.contains("Save All (2)"));
        // Each row is a list item, and both of its links say which file
        // they act on rather than "Quick Look" twice over.
        assert!(html.contains("role=\"list\" aria-label=\"2 attachments\""));
        assert!(
            html.contains("aria-label=\"Open cat.png, 2.0 KB\""),
            "{html}"
        );
        assert!(html.contains("aria-label=\"Save report.pdf…\""), "{html}");
    }

    #[test]
    fn the_page_names_the_language_it_is_written_in() {
        let asked = |list: &[&str]| language_tag(list.iter().map(|s| s.to_string()));
        assert_eq!(asked(&["pt_PT:pt", "pt_PT.UTF-8"]), "pt-PT");
        assert_eq!(asked(&["", "C", "de_DE.UTF-8"]), "de-DE");
        assert_eq!(asked(&["ca_ES@valencia"]), "ca-ES");
        assert_eq!(asked(&["", "POSIX"]), "");
        assert_eq!(asked(&[]), "");
    }

    #[test]
    fn a_sender_is_the_heading_under_the_subject() {
        let m = meta("m1", "Ann", &[]);
        let thumbs = HashMap::new();
        let html = page(
            "Rent",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loading,
                expanded: true,
                thumbnails: &thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("<h1>Rent</h1>"), "{html}");
        assert!(
            html.contains("<span class=\"who\" role=\"heading\" aria-level=\"2\">"),
            "{html}"
        );
        assert!(
            html.contains("<button type=\"button\" class=\"menu\" aria-haspopup=\"menu\" aria-label=\"More Actions\""),
            "{html}"
        );
        assert!(
            html.contains("aria-label=\"Contact card for Ann\""),
            "{html}"
        );
    }

    #[test]
    fn one_attachment_offers_no_save_all() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("one file".into()),
            attachments: vec![Attachment {
                part_id: "2".into(),
                filename: "report.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 2048,
                attachment_id: Some("att-1".into()),
                content_id: None,
            }],
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(!html.contains("Save All"));
    }

    #[test]
    fn files_sit_above_the_text_and_a_collapsed_message_shows_a_paperclip() {
        let mut m = meta("m1", "Ann", &[]);
        m.has_attachments = true;
        let body = MessageBody {
            text: Some("one file".into()),
            attachments: vec![Attachment {
                part_id: "2".into(),
                filename: "report.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 2048,
                attachment_id: Some("att-1".into()),
                content_id: None,
            }],
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let view = |expanded| MessageView {
            meta: &m,
            body: BodyState::Loaded(&body),
            expanded,
            thumbnails: &no_thumbs,
            shown: Vec::new(),
            event_slot: false,
            cards: &[],
            images: false,
            receipt: None,
            read_by: None,
            warning: None,
            sanitized: None,
        };
        let html = page("x", vec![view(true)]);
        let (files, text) = (html.find("class=\"attachments\""), html.find("one file"));
        assert!(files.is_some() && files < text, "{html}");
        let shut = page("x", vec![view(false)]);
        assert!(shut.contains("class=\"clip mark\" role=\"img\" aria-label=\"Has an attachment\""));
        let mut bare = meta("m2", "Ann", &[]);
        bare.has_attachments = false;
        let mut view = view(false);
        view.meta = &bare;
        assert!(!page("x", vec![view]).contains("clip mark"));
    }

    #[test]
    fn the_details_panel_says_who_really_sent_it() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hello".into()),
            provenance: mailrs_domain::Provenance {
                delivered_to: Some(vec![
                    "BOB@EXAMPLE.COM".into(),
                    "list+news@example.com".into(),
                    "<unsafe>@example.com".into(),
                ]),
                reply_to: Some(vec![]),
                mailed_by: Some("bounce.example.net".into()),
                signed_by: Some("example.net".into()),
                encrypted: Some(true),
                authentication: None,
                ..Default::default()
            },
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("<div class=\"line to\">"), "it opens");
        assert!(html.contains("<th>mailed-by</th><td>bounce.example.net</td>"));
        assert!(html.contains("<th>signed-by</th><td>example.net</td>"));
        assert!(html.contains("Standard encryption (TLS)"));
        assert!(html.contains("<th>subject</th>"));
        assert!(html.contains(
            "<th>delivered-to</th><td>list+news@example.com, &lt;unsafe&gt;@example.com</td>"
        ));
        // The page carries no JavaScript, so the panel must open on its own.
        assert!(!html.contains("mailrs:details"));
    }

    #[test]
    fn only_the_details_button_opens_the_panel_and_its_text_can_be_selected() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hello".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        // The recipients sit outside the summary, so a click on them
        // selects text rather than opening or shutting the panel.
        assert!(
            html.contains("<div class=\"line to\"><span class=\"recipients\">"),
            "{html}"
        );
        assert!(html.contains("<details><summary class=\"more\">"), "{html}");
        // The line sits above the header's toggle layer, so a press on it
        // or on the table never reaches the toggle.
        assert!(
            html.contains(".line.to{position:relative"),
            "the line is lifted over the toggle"
        );
        // A collapsed message opens from anywhere on its card.
        assert!(
            html.contains(".message{position:relative"),
            "the card holds the toggle"
        );
        assert!(
            html.contains(".expanded .header{position:relative}"),
            "an open message toggles from its header only"
        );
    }

    #[test]
    fn an_open_message_shuts_from_its_whole_header_band() {
        let m = meta("m1", "Ann", &[]);
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loading,
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        // The toggle reaches the card's padding, and a press on the
        // recipients passes through to it; only Details and its table
        // keep presses of their own.
        assert!(html.contains(".expanded .toggle{inset:-16px -12px -10px;cursor:pointer}"));
        assert!(
            html.contains("pointer-events:none}"),
            "the recipients pass presses through"
        );
        assert!(html.contains(".line.to details{pointer-events:auto}"));
    }

    #[test]
    fn the_panel_opens_on_a_message_whose_origins_are_unknown() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hello".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        // From, to, date and subject come off the metadata, so they are
        // there whatever the headers did or did not say.
        assert!(html.contains("<div class=\"line to\">"));
        assert!(html.contains("<th>subject</th>"));
        assert!(!html.contains("mailed-by"), "nothing invented");
        assert!(!html.contains("signed-by"));
        assert!(!html.contains("encryption"));
    }

    #[test]
    fn mail_that_crossed_the_internet_in_the_clear_says_so() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hello".into()),
            provenance: mailrs_domain::Provenance {
                encrypted: Some(false),
                ..Default::default()
            },
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("Not encrypted in transit"));
    }

    #[test]
    fn a_photo_with_a_content_id_and_no_html_still_gets_a_row() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Here is the photo.".into()),
            html: None,
            attachments: vec![Attachment {
                part_id: "2".into(),
                filename: "cat.png".into(),
                mime_type: "image/png".into(),
                size: 4096,
                attachment_id: Some("att-1".into()),
                content_id: Some("img1@mailrs".into()),
            }],
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(html.contains("cat.png"));
    }

    #[test]
    fn loading_and_failure_states_render() {
        let m = meta("m1", "Ann", &[]);
        let no_thumbs = HashMap::new();
        let loading = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loading,
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(loading.contains("Loading…"));
        assert!(loading.contains("<div class=\"body status loading\">"));
        let failed = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Failed("offline <now>"),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(failed.contains("could not be loaded: offline &lt;now&gt;"));
    }

    #[test]
    fn plain_text_quotes_signatures_and_links() {
        let html = render_text(
            "Sure, see https://example.com/a?b=1&c=2.\n> On Monday you wrote:\n>> deeper\n> back\nThanks\n-- \nAnn <ann@example.com>",
        );
        assert!(
            html.contains("<a href=\"https://example.com/a?b=1&amp;c=2\">"),
            "{html}"
        );
        assert!(
            html.contains("2</a>."),
            "trailing dot stays outside the link: {html}"
        );
        assert!(html.contains("<blockquote class=\"quote\">On Monday you wrote:\n<blockquote class=\"quote\">deeper</blockquote>back</blockquote>"), "{html}");
        assert!(
            html.contains("<div class=\"signature\">-- \nAnn &lt;ann@example.com&gt;</div>"),
            "{html}"
        );
    }

    #[test]
    fn a_plain_text_reply_folds_its_quoted_history() {
        let m = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Monday works.\n\nOn Friday, Ann wrote:\n> Lunch?\n".into()),
            ..Default::default()
        };
        let no_thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loaded(&body),
                expanded: true,
                thumbnails: &no_thumbs,
                shown: Vec::new(),
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
                sanitized: None,
            }],
        );
        assert!(
            html.contains(
                "Monday works.<details class=\"trimmed\"><summary title=\"Show trimmed content\" \
                 aria-label=\"Show trimmed content\">•••</summary>On Friday, Ann wrote:\n\
                 <blockquote class=\"quote\">Lunch?</blockquote></details>"
            ),
            "{html}"
        );
    }

    #[test]
    fn many_recipients_are_summarised() {
        let mut m = meta("m1", "Ann", &[]);
        m.cc = (0..4)
            .map(|i| Address {
                name: Some(format!("P{i}")),
                email: format!("p{i}@x.com"),
            })
            .collect();
        let me = ["me@example.com".to_string()];
        let me = Me {
            addresses: &me,
            several: false,
        };
        assert_eq!(recipients(&m, me), "me, Bob Smith, and 4 others");
    }

    /// Someone with several addresses sees which one a message went to,
    /// whatever case the message wrote it in.
    #[test]
    fn me_names_the_address_when_there_are_several() {
        let mut m = meta("m1", "Ann", &[]);
        m.to[0].email = "Me@Example.com".into();
        let mine = ["me@example.com".to_string()];
        let several = Me {
            addresses: &mine,
            several: true,
        };
        assert_eq!(recipients(&m, several), "me (Me@Example.com), Bob Smith");
        let one = Me {
            addresses: &mine,
            several: false,
        };
        assert_eq!(recipients(&m, one), "me, Bob Smith");
    }

    #[test]
    fn several_addresses_ignores_case_and_repeats() {
        assert!(!several_addresses([]));
        assert!(!several_addresses(["me@example.com"]));
        assert!(!several_addresses(["me@example.com", "ME@example.com"]));
        assert!(several_addresses(["me@example.com", "team@example.com"]));
        assert!(several_addresses([
            "me@example.com",
            "Me@example.com",
            "alias@example.com"
        ]));
    }

    #[test]
    fn remote_content_is_refused_until_allowed() {
        let me: [String; 0] = [];
        let photos = HashMap::new();
        let blocked = render(
            &Conversation {
                subject: "x",
                messages: vec![],
                me: Me {
                    addresses: &me,
                    several: false,
                },
                photos: &photos,
                allow_remote: false,
            },
            &theme(),
        );
        assert!(
            blocked.contains("img-src data: mailrs-cid:;")
                && blocked.contains("script-src 'none'; form-action 'none'"),
            "{blocked}"
        );
        let allowed = render(
            &Conversation {
                subject: "x",
                messages: vec![],
                me: Me {
                    addresses: &me,
                    several: false,
                },
                photos: &photos,
                allow_remote: true,
            },
            &theme(),
        );
        assert!(allowed.contains("img-src data: mailrs-cid: https: http:"));
    }

    /// The desktop accent is a fill colour. Text in it (links, "and N
    /// more", the Summarize label) takes the accent libadwaita limits for
    /// text, while dots and outlines keep the fill.
    #[test]
    fn accent_text_uses_the_text_accent_and_shapes_the_fill() {
        let css = page_css(&Theme {
            accent: "#ed5b00".into(),
            accent_text: "#b62200".into(),
            ..theme()
        });
        assert!(css.contains("--accent:#ed5b00;--accent-text:#b62200"));
        for text in [
            "a{color:var(--accent-text)}",
            "color:var(--accent-text);font-weight:700;cursor:pointer",
            "background:color-mix(in srgb,var(--accent) 12%,var(--bg));color:var(--accent-text)",
        ] {
            assert!(css.contains(text), "missing {text}");
        }
    }

    #[test]
    fn the_dark_theme_changes_the_page_colours() {
        let dark = page_css(&Theme {
            dark: true,
            accent: "#fff".into(),
            accent_text: "#fff".into(),
            summarize: false,
            colors: None,
            font: String::new(),
        });
        assert!(dark.contains("color-scheme:dark") && dark.contains("#1e1e21"));
        // Paper is white, whatever the window is, and comes last to win.
        let paper = dark.rsplit("@media print{").next().unwrap();
        assert!(paper.starts_with(":root{color-scheme:light;--bg:#ffffff;"));
        assert!(paper.contains(".bc{") && !paper.contains("#1e1e21"));
    }

    #[test]
    fn the_head_offers_summarize_only_when_asked() {
        let head = |summarize| {
            super::head(
                &Head {
                    subject: "Rent",
                    count: 2,
                    allow_remote: false,
                },
                &Theme {
                    summarize,
                    ..theme()
                },
            )
        };
        assert!(
            head(true).contains("<a class=\"summarize\" href=\"mailrs:summarize\">Summarize</a>")
        );
        assert!(head(true).contains("mailrs:explain"));
        assert!(!head(false).contains("mailrs:explain"));
        assert!(!head(false).contains("mailrs:summarize"));
        assert!(
            head(true).contains("<h1>Rent</h1>"),
            "the subject stays the page's heading"
        );
    }

    #[test]
    fn the_message_header_says_to_whom_and_offers_details() {
        let m = meta("m1", "Ann", &[]);
        let thumbs = HashMap::new();
        let html = page(
            "x",
            vec![MessageView {
                meta: &m,
                body: BodyState::Loading,
                expanded: true,
                thumbnails: &thumbs,
                shown: Vec::new(),
                sanitized: None,
                event_slot: false,
                cards: &[],
                images: false,
                receipt: None,
                read_by: None,
                warning: None,
            }],
        );
        assert!(
            html.contains(
                "<div class=\"line to\"><span class=\"recipients\">To: me, Bob Smith</span>\
                 <details><summary class=\"more\">Details</summary>"
            ),
            "{html}"
        );
    }

    fn receipt_view<'a>(
        meta: &'a MessageMeta,
        body: &'a MessageBody,
        no_thumbs: &'a HashMap<String, String>,
    ) -> MessageView<'a> {
        MessageView {
            meta,
            body: BodyState::Loaded(body),
            expanded: true,
            thumbnails: no_thumbs,
            shown: Vec::new(),
            warning: None,
            sanitized: None,
            event_slot: false,
            cards: &[],
            images: false,
            receipt: None,
            read_by: body.read_report.as_ref(),
        }
    }

    #[test]
    fn a_receipt_is_one_line_and_not_its_text() {
        let one = meta("m1", "Tomas", &[]);
        let body = MessageBody {
            text: Some("Your message was shown.".into()),
            read_report: Some(ReadReport {
                by: "tomas@allotment.example".into(),
                displayed: true,
                original: Some("rota@fastmail.example".into()),
            }),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let page = page("Read: Rota", vec![receipt_view(&one, &body, &no_thumbs)]);
        assert!(
            page.contains("Read by <strong>tomas@allotment.example</strong> on "),
            "{page}"
        );
        assert!(!page.contains("Your message was shown."));
    }

    #[test]
    fn a_receipt_for_mail_deleted_unread_says_so() {
        let one = meta("m1", "Tomas", &[]);
        let body = MessageBody {
            read_report: Some(ReadReport {
                by: "tomas@allotment.example".into(),
                displayed: false,
                original: None,
            }),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let page = page("Read: Rota", vec![receipt_view(&one, &body, &no_thumbs)]);
        assert!(
            page.contains("Deleted by <strong>tomas@allotment.example</strong> without being read"),
            "{page}"
        );
    }

    #[test]
    fn an_address_in_a_receipt_line_is_escaped() {
        let one = meta("m1", "Tomas", &[]);
        let body = MessageBody {
            read_report: Some(ReadReport {
                by: "<b>x</b>@y".into(),
                displayed: true,
                original: None,
            }),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let page = page("Read", vec![receipt_view(&one, &body, &no_thumbs)]);
        assert!(
            page.contains("<strong>&lt;b&gt;x&lt;/b&gt;@y</strong>"),
            "{page}"
        );
    }

    /// A body that could not be drawn offers its source, so the person can
    /// still read it or save it as an .eml file.
    #[test]
    fn a_body_that_could_not_be_displayed_offers_its_source() {
        let one = meta("m/1", "Ann", &[]);
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.body = BodyState::Unreadable;
        let page = page("Rota", vec![view]);
        assert!(
            page.contains("This message could not be displayed"),
            "{page}"
        );
        assert!(page.contains("href=\"mailrs:source/m/1\""), "{page}");
        assert_eq!(source_of("mailrs:source/m/1"), Some("m/1"));
        assert_eq!(source_of("mailrs:source/"), None);
        assert_eq!(source_of("mailrs:receipt/send/m1"), None);
    }

    #[test]
    fn deceptive_links_get_a_warning_outside_the_messages_styles() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.sanitized = Some(Sanitized {
            html: "<a href=\"https://evil.example\">https://bank.example</a>",
            paints: true,
            history: None,
            styled: true,
        });
        let page = page("Rota", vec![view]);
        let warning = page
            .find("class=\"link-warning\"")
            .expect("a deceptive link warns the reader");
        assert!(warning < page.find("<template shadowrootmode").unwrap());
        assert!(page.contains("Check the destination before opening them."));
    }

    #[test]
    fn the_sender_warning_comes_before_the_one_about_links() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let warned = crate::sender_warning::Warned {
            address: "ann@example.com".into(),
            name: "Ann".into(),
            doubt: crate::sender_warning::Warning::Unconfirmed,
        };
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.sanitized = Some(Sanitized {
            html: "<a href=\"https://evil.example\">https://bank.example</a>",
            paints: true,
            history: None,
            styled: true,
        });
        view.warning = Some(sender::Note {
            bare: false,
            warned: &warned,
            known: false,
        });
        let page = page("Rota", vec![view]);
        let at = |class| page.find(class).expect("the note is on the page");
        assert!(at("class=\"sender-warning\"") < at("class=\"link-warning\""));
    }

    #[test]
    fn ordinary_links_have_a_preview_without_a_phishing_warning() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody::default();
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.sanitized = Some(Sanitized {
            html: "<a href=\"https://example.com/read\">Read more</a>",
            paints: true,
            history: None,
            styled: true,
        });
        let page = page("Reading", vec![view]);
        assert!(page.contains("id=\"mailrs-link-preview\""));
        assert!(!page.contains("class=\"link-warning\""));
    }

    #[test]
    fn the_receipt_card_names_who_would_hear_and_offers_both_answers() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hi".into()),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.receipt = Some(Receipt::Asked {
            to: "ann@example.com",
            working: false,
        });
        let page = page("Rota", vec![view]);
        assert!(page.contains("Read receipt requested"), "{page}");
        assert!(
            page.contains("Sending a receipt tells ann@example.com that you opened this message."),
            "{page}"
        );
        let send = page
            .find("href=\"mailrs:receipt/send/m1\"")
            .expect("Send Receipt");
        let decline = page
            .find("href=\"mailrs:receipt/decline/m1\"")
            .expect("Don't Send");
        assert!(send < decline, "Send Receipt comes first");
    }

    #[test]
    fn a_receipt_card_at_work_has_nothing_to_press() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hi".into()),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.receipt = Some(Receipt::Asked {
            to: "ann@example.com",
            working: true,
        });
        let page = page("Rota", vec![view]);
        assert!(!page.contains("mailrs:receipt/"), "{page}");
        assert!(page.contains("aria-disabled=\"true\""), "{page}");
    }

    /// Mail styles its own shadow host (`:host{position:relative;top:-110px}`)
    /// and could paint over the receipt card or the sender row, with a
    /// click landing on what it hides. A frame of the page's own around
    /// every host clips what it paints.
    #[test]
    fn every_html_body_sits_in_a_frame_mail_cannot_style() {
        let one = meta("m1", "Ann", &[]);
        let body = MessageBody {
            html: Some("<p>Hi</p>".into()),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.sanitized = Some(Sanitized {
            html: "<p>Hi</p>",
            paints: false,
            history: None,
            styled: true,
        });
        let page = page("Hi", vec![view]);
        let hosts = page.matches("<div class=\"body html").count();
        assert_eq!(hosts, 1, "{page}");
        assert_eq!(
            page.matches("<div class=\"body-frame\"><div class=\"body html")
                .count(),
            hosts,
            "{page}"
        );
        assert!(page.contains(".body-frame{contain:paint"), "{page}");
    }

    #[test]
    fn a_receipt_answer_names_its_message() {
        let one = meta("m/1", "Ann", &[]);
        let body = MessageBody {
            text: Some("Hi".into()),
            ..MessageBody::default()
        };
        let no_thumbs = HashMap::new();
        let mut view = receipt_view(&one, &body, &no_thumbs);
        view.receipt = Some(Receipt::Asked {
            to: "ann@example.com",
            working: false,
        });
        let page = page("Rota", vec![view]);
        assert!(page.contains("href=\"mailrs:receipt/send/m/1\""), "{page}");
        assert_eq!(
            receipt::answer_of("mailrs:receipt/send/m/1"),
            Some(("m/1", true))
        );
        assert_eq!(
            receipt::answer_of("mailrs:receipt/decline/m1"),
            Some(("m1", false))
        );
        assert_eq!(receipt::answer_of("mailrs:receipt/send/"), None);
        assert_eq!(receipt::answer_of("mailrs:receipt/send"), None);
    }
}
