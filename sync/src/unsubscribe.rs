//! Leaving a mailing list: reading a `List-Unsubscribe` header, choosing
//! how to leave, and making the one-click request. The Unsubscribe button
//! and the assistant both end here. Sending a request by mail needs the
//! app's composer, and opening a page needs a browser, so for those two
//! this hands back what the caller has left to do.

use mailrs_domain::AccountId;
use mailrs_mime::html::html_to_text;
use mailrs_store::unsubscribes::{self, How};

use crate::{Accounts, MailActions, SyncError};

/// How to unsubscribe, best first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsubscribe {
    /// RFC 8058: POST `List-Unsubscribe=One-Click` to this https URL.
    OneClick(String),
    /// Open the sender's unsubscribe page.
    Page(String),
    /// Send a message to this address.
    Email {
        to: String,
        subject: String,
        body: String,
    },
    /// Open the unsubscribe page a link in the message body points at.
    BodyLink(String),
}

/// Words a link uses when it takes the reader off a list, in the
/// languages Penguin Mail is translated into. They match what a sender
/// wrote, not what Penguin Mail says, so they stay here rather than in the
/// po files. All lower case.
const LEAVING: &[&str] = &[
    "unsubscribe",
    "opt out",
    "opt-out",
    "manage preferences",
    "email preferences",
    // Portuguese
    "cancelar subscrição",
    "anular subscrição",
    "deixar de receber",
    "cancelar inscrição",
    "descadastrar",
    // German
    "abbestellen",
    "abmelden",
    "austragen",
    // Spanish
    "darse de baja",
    "darte de baja",
    "cancelar suscripción",
    "anular suscripción",
    // French
    "désabonner",
    "désinscri",
    // Italian
    "disiscriviti",
    "annulla l'iscrizione",
    "cancella l'iscrizione",
    // Polish
    "wypisz się",
    "zrezygnuj z subskrypcji",
    // Romanian
    "dezabona",
    // Turkish
    "abonelikten çık",
    // Indonesian
    "berhenti berlangganan",
    // Vietnamese
    "hủy đăng ký",
    // Greek
    "κατάργηση εγγραφής",
    // Russian and Ukrainian
    "отписаться",
    "відписатися",
    // Japanese
    "配信停止",
    "購読解除",
    // Korean
    "수신거부",
    "수신 거부",
    "구독 취소",
    // Chinese
    "退订",
    "退訂",
    "取消订阅",
    "取消訂閱",
];

/// The longest subject a request keeps from the header, in characters.
pub const MOST_SUBJECT: usize = 200;

/// The longest body a request keeps from the header, in characters.
pub const MOST_BODY: usize = 1000;

/// The best way the header offers, if any. A page comes before a mail
/// request: senders answer a page and often ignore the mail.
pub fn choose(header: &str, one_click: bool) -> Option<Unsubscribe> {
    let links: Vec<&str> = header
        .split(',')
        .filter_map(|part| {
            let part = part.trim();
            part.strip_prefix('<')
                .and_then(|p| p.strip_suffix('>'))
                .map(str::trim)
        })
        .collect();
    let web = links.iter().find(|l| web_link(l)).map(|l| l.to_string());
    // The automatic POST goes only over https.
    if one_click
        && let Some(url) = web
            .as_ref()
            .filter(|u| u.to_ascii_lowercase().starts_with("https://"))
    {
        return Some(Unsubscribe::OneClick(url.clone()));
    }
    if let Some(url) = web {
        return Some(Unsubscribe::Page(url));
    }
    let mailto = links.iter().find_map(|l| strip_prefix_ci(l, "mailto:"))?;
    mail_request(mailto)
}

/// Whether `link` is a web address a request can go to: http or https,
/// with a host, and no whitespace. A sender's template can leave stray
/// words inside the link, and a request to that never leaves the
/// computer, so such a link counts as none and the next way out wins.
fn web_link(link: &str) -> bool {
    !link.chars().any(|c| c.is_whitespace() || c.is_control())
        && url::Url::parse(link).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some_and(|h| !h.is_empty())
        })
}

/// The request a `mailto:` link describes, when it is one Penguin Mail
/// will send. It goes from the person's own account, so the link may name
/// one plain address and no other recipient; a link that names more, in
/// any spelling, gets no request at all. The subject and body come from
/// the sender, so each is kept only while it is short, and the subject
/// only as one line.
fn mail_request(mailto: &str) -> Option<Unsubscribe> {
    let (address, query) = mailto.split_once('?').unwrap_or((mailto, ""));
    let fields: Vec<(&str, String)> = query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((key, percent_decode(value)))
        })
        .collect();
    // RFC 6068 lets the query add recipients of its own.
    if fields.iter().any(|(key, _)| {
        ["to", "cc", "bcc"]
            .iter()
            .any(|named| key.eq_ignore_ascii_case(named))
    }) {
        return None;
    }
    let to = percent_decode(address);
    if !plain_address(&to) {
        return None;
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    let subject = field("subject")
        .map(one_line)
        .filter(|subject| !subject.is_empty() && subject.chars().count() <= MOST_SUBJECT)
        .unwrap_or_else(|| "unsubscribe".into());
    let body = field("body")
        .map(plain_text)
        .filter(|body| !body.trim().is_empty() && body.chars().count() <= MOST_BODY)
        .unwrap_or_else(|| "unsubscribe".into());
    Some(Unsubscribe::Email { to, subject, body })
}

/// Whether `text` is one bare address, `local@domain.tld`, with nothing a
/// mail program could read as a name, a comment, a second address or a
/// group. The local part takes RFC 5322's atom characters and dots; the
/// domain takes letters, digits, hyphens and at least one dot.
fn plain_address(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    let atom = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c);
    let labels: Vec<&str> = domain.split('.').collect();
    !local.is_empty()
        && local.chars().all(|c| atom(c) || c == '.')
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// `text` as one line: line breaks and other control characters become
/// spaces, and runs of spaces become one.
fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` without control characters other than line breaks and tabs,
/// with every line break as `\n`.
fn plain_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// The best way out of a list: what the header offers, else a link in
/// `html`, the newest message's body. The body comes last because a link
/// there can be anything the sender made it, while the header is a
/// promise.
pub fn choose_with_body(
    header: Option<&str>,
    one_click: bool,
    html: Option<&str>,
) -> Option<Unsubscribe> {
    header
        .and_then(|header| choose(header, one_click))
        .or_else(|| html.and_then(body_link).map(Unsubscribe::BodyLink))
}

/// How many bytes of a link's words are read. What reads as leaving a list
/// is a few words, and the cap keeps a mail of unclosed links from costing
/// one pass over the rest of the message for each.
const LINK_WORDS: usize = 300;

/// Where the words of the link that opened before `at` end in `lower`: at
/// the `</a` that closes it or the next `<a` that opens another, whichever
/// is first, and in any case within [`LINK_WORDS`] bytes.
fn link_words_end(lower: &str, at: usize) -> usize {
    let mut limit = (at + LINK_WORDS).min(lower.len());
    while !lower.is_char_boundary(limit) {
        limit -= 1;
    }
    let window = &lower[at..limit];
    let opens = window.match_indices("<a").map(|(i, _)| i).find(|i| {
        matches!(window[i + 2..].chars().next(), Some(c) if c.is_ascii_whitespace() || c == '>')
    });
    at + [window.find("</a"), opens]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(window.len())
}

/// The first web link in `html` whose text or description reads as
/// leaving a list.
///
/// The reader walks `<a>` tags rather than parsing the document, which is
/// what mail HTML allows: it is written by every marketing tool there is,
/// and it does not have to be well formed to show a link.
fn body_link(html: &str) -> Option<String> {
    // Tag and attribute names are ASCII, so lower-casing that way keeps
    // every position the same as in the original.
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<a") {
        let open = at + found;
        let mut after = lower[open + 2..].chars();
        at = open + 2;
        if !matches!(after.next(), Some(c) if c.is_ascii_whitespace() || c == '>') {
            continue;
        }
        let Some(shut) = lower[open..].find('>') else {
            break;
        };
        let tag = &html[open + 2..open + shut];
        at = open + shut + 1;
        let end = link_words_end(&lower, at);
        let Some(href) = attribute(tag, "href") else {
            continue;
        };
        // An address in a document carries entities, `&amp;` above all.
        // There is no markup in it left to strip.
        let href = html_to_text(&href);
        if !web_link(&href) {
            continue;
        }
        let text = html_to_text(&html[at..end]);
        let described = attribute(tag, "aria-label").unwrap_or_default();
        if reads_as_leaving(&text) || reads_as_leaving(&described) {
            return Some(href);
        }
    }
    None
}

/// Whether `text` says, in either language, that the link leaves a list.
fn reads_as_leaving(text: &str) -> bool {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.to_lowercase();
    LEAVING.iter().any(|word| words.contains(word))
}

/// The value of the `name` attribute in a tag's text, quoted or bare.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let lower = tag.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find(name) {
        let start = at + found;
        at = start + name.len();
        if start > 0 && !bytes[start - 1].is_ascii_whitespace() {
            continue;
        }
        let mut i = at;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        let quote = bytes.get(i).copied().filter(|b| *b == b'"' || *b == b'\'');
        let from = if quote.is_some() { i + 1 } else { i };
        let mut to = from;
        while let Some(byte) = bytes.get(to) {
            let ends = match quote {
                Some(q) => *byte == q,
                None => byte.is_ascii_whitespace(),
            };
            if ends {
                break;
            }
            to += 1;
        }
        return Some(tag[from..to].to_string());
    }
    None
}

/// What leaving a list leaves for the caller to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// The list took the request, and nothing is left to do.
    Done,
    /// Send this request from the account.
    Send {
        to: String,
        subject: String,
        body: String,
    },
    /// Open the sender's unsubscribe page in the browser.
    Open(String),
}

impl<A: Accounts> MailActions<A> {
    /// Leaves a mailing list the way `how` says, from the account. A
    /// one-click list hears from this at once; the other two ways come
    /// back as what the caller still has to do.
    pub async fn unsubscribe(
        &self,
        account_id: AccountId,
        how: Unsubscribe,
    ) -> Result<Leave, SyncError> {
        match how {
            Unsubscribe::OneClick(url) => {
                // The list's server takes the request, but only on behalf
                // of an account that is connected.
                self.accounts
                    .account(account_id)
                    .ok_or(SyncError::UnknownAccount(account_id))?;
                self.one_click.post(&url).await?;
                Ok(Leave::Done)
            }
            Unsubscribe::Email { to, subject, body } => Ok(Leave::Send { to, subject, body }),
            Unsubscribe::Page(url) | Unsubscribe::BodyLink(url) => Ok(Leave::Open(url)),
        }
    }

    /// Notes that the person left the list `sender` writes from, once the
    /// list has let go. The window and the assistant both call this, so
    /// a conversation from that sender stops offering Unsubscribe and the
    /// assistant can say when the list was left.
    pub async fn left(
        &self,
        account_id: AccountId,
        sender: &str,
        how: How,
    ) -> Result<(), SyncError> {
        let sender = sender.to_string();
        let at = crate::now_millis();
        self.db
            .write(move |c| unsubscribes::record(c, account_id, &sender, how, at))
            .await?;
        Ok(())
    }
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &text[prefix.len()..])
}

fn percent_decode(text: &str) -> String {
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
        // A `+` is itself in a mailto link (RFC 6068), as in
        // `list+leave@news.example`, unlike in a web form.
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: &str =
        "<mailto:leave@news.example?subject=Remove%20me>, <https://news.example/u/1>";

    #[test]
    fn one_click_wins_when_the_sender_supports_it() {
        assert_eq!(
            choose(BOTH, true),
            Some(Unsubscribe::OneClick("https://news.example/u/1".into()))
        );
    }

    #[test]
    fn a_page_comes_before_a_mail_request() {
        let header = "<mailto:leave@list.example?subject=bye>, <https://list.example/u/1>";
        assert_eq!(
            choose(header, false),
            Some(Unsubscribe::Page("https://list.example/u/1".into()))
        );
    }

    #[test]
    fn one_click_still_comes_first() {
        let header = "<mailto:leave@list.example>, <https://list.example/u/1>";
        assert_eq!(
            choose(header, true),
            Some(Unsubscribe::OneClick("https://list.example/u/1".into()))
        );
    }

    #[test]
    fn a_mail_request_is_all_a_header_without_a_page_offers() {
        assert_eq!(
            choose("<mailto:leave@news.example?subject=Remove%20me>", false),
            Some(Unsubscribe::Email {
                to: "leave@news.example".into(),
                subject: "Remove me".into(),
                body: "unsubscribe".into(),
            })
        );
        // The automatic POST goes only over https, so a plain link is a page.
        assert_eq!(
            choose("<http://plain.example/u>", true),
            Some(Unsubscribe::Page("http://plain.example/u".into()))
        );
        assert_eq!(choose("", false), None);
    }

    /// A request goes from the person's own account, so it may go to one
    /// address and no more, whichever way a header spells a second one.
    #[test]
    fn a_mail_request_goes_to_one_address_or_not_at_all() {
        for header in [
            "<mailto:a@list.example%2Cb@corp.example>",
            "<mailto:a@list.example%2cb@corp.example>",
            "<mailto:a@list.example;b@corp.example>",
            "<mailto:a@list.example%3Bb@corp.example>",
            "<mailto:a@list.example%20b@corp.example>",
            "<mailto:a@list.example%0Ab@corp.example>",
            "<mailto:Ann%20%3Ca@list.example%3E>",
            "<mailto:a@list.example?to=b@corp.example>",
            "<mailto:a@list.example?cc=b@corp.example>",
            "<mailto:a@list.example?BCC=b@corp.example>",
            "<mailto:a@b@list.example>",
            "<mailto:@list.example>",
            "<mailto:a@>",
            "<mailto:a@list>",
            "<mailto:a(note)@list.example>",
            "<mailto:\"a b\"@list.example>",
        ] {
            assert_eq!(choose(header, false), None, "{header}");
        }
    }

    #[test]
    fn a_plain_address_still_makes_a_request() {
        assert_eq!(
            choose("<mailto:list+leave.9f2@news.example.co.uk>", false),
            Some(Unsubscribe::Email {
                to: "list+leave.9f2@news.example.co.uk".into(),
                subject: "unsubscribe".into(),
                body: "unsubscribe".into(),
            })
        );
    }

    #[test]
    fn a_request_keeps_a_short_subject_and_body_and_drops_long_ones() {
        let long = "x".repeat(MOST_SUBJECT + 1);
        let header =
            format!("<mailto:leave@news.example?subject={long}&body=Remove%20me%0Aplease>");
        assert_eq!(
            choose(&header, false),
            Some(Unsubscribe::Email {
                to: "leave@news.example".into(),
                subject: "unsubscribe".into(),
                body: "Remove me\nplease".into(),
            })
        );
        let long = "y".repeat(MOST_BODY + 1);
        let header = format!("<mailto:leave@news.example?subject=Bye&body={long}>");
        assert_eq!(
            choose(&header, false),
            Some(Unsubscribe::Email {
                to: "leave@news.example".into(),
                subject: "Bye".into(),
                body: "unsubscribe".into(),
            })
        );
    }

    #[test]
    fn a_request_subject_is_one_line_of_text() {
        let header = "<mailto:leave@news.example?subject=Bye%0D%0ABcc:%20x@y.example%07>";
        assert_eq!(
            choose(header, false),
            Some(Unsubscribe::Email {
                to: "leave@news.example".into(),
                subject: "Bye Bcc: x@y.example".into(),
                body: "unsubscribe".into(),
            })
        );
    }

    /// A sender's template can leave stray words inside the link. A
    /// request to that never leaves the computer, so the header's next
    /// link wins, and with none the body's.
    #[test]
    fn a_broken_header_link_is_skipped() {
        let broken = "<https:// String does not contain 'Sub' or 'SUB'www.news.example/u?id=1>";
        assert_eq!(choose(broken, true), None);
        assert_eq!(
            choose(&format!("{broken}, <https://news.example/u/1>"), true),
            Some(Unsubscribe::OneClick("https://news.example/u/1".into()))
        );
        assert_eq!(
            choose(&format!("{broken}, <mailto:leave@news.example>"), true),
            Some(Unsubscribe::Email {
                to: "leave@news.example".into(),
                subject: "unsubscribe".into(),
                body: "unsubscribe".into(),
            })
        );
        let html = r#"<a href="https://news.example/out?u=9">Unsubscribe</a>"#;
        assert_eq!(
            choose_with_body(Some(broken), true, Some(html)),
            Some(Unsubscribe::BodyLink("https://news.example/out?u=9".into()))
        );
        for header in ["<https://>", "<http://news.example/u /1>"] {
            assert_eq!(choose(header, true), None, "{header}");
        }
    }

    /// A mail made of links that never close used to cost one pass over the
    /// rest of the message per link, so a megabyte froze the window.
    #[test]
    fn a_body_of_unclosed_links_is_searched_in_one_pass() {
        let html = "<a href=http://a>".repeat(50_000);
        let started = std::time::Instant::now();
        assert_eq!(choose_with_body(None, false, Some(&html)), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_words_of_a_link_stop_at_the_next_link() {
        let html = format!(
            "<a href=\"http://x.example/a\">Shop <a href=\"http://x.example/out\">Unsubscribe</a> {}",
            "z".repeat(1000)
        );
        assert_eq!(
            choose_with_body(None, false, Some(&html)),
            Some(Unsubscribe::BodyLink("http://x.example/out".into()))
        );
    }

    #[test]
    fn a_broken_body_link_is_skipped() {
        let html = r#"<a href="https:// oops www.news.example/out">Unsubscribe</a>
            <a href="https://news.example/out?u=9">Opt out</a>"#;
        assert_eq!(
            choose_with_body(None, false, Some(html)),
            Some(Unsubscribe::BodyLink("https://news.example/out?u=9".into()))
        );
    }

    #[test]
    fn a_body_link_can_read_as_leaving_in_german() {
        for words in ["Newsletter abbestellen", "Hier abmelden"] {
            let html = format!(r#"<a href="https://news.example/out?u=9">{words}</a>"#);
            assert_eq!(
                choose_with_body(None, false, Some(&html)),
                Some(Unsubscribe::BodyLink("https://news.example/out?u=9".into())),
                "{words}"
            );
        }
    }

    #[test]
    fn a_body_link_is_the_last_resort() {
        let html = r#"<p>Hi</p><a href="https://shop.example/out?u=9">Cancelar subscrição</a>"#;
        assert_eq!(
            choose_with_body(None, false, Some(html)),
            Some(Unsubscribe::BodyLink("https://shop.example/out?u=9".into()))
        );
        let header = "<mailto:leave@list.example>";
        assert!(matches!(
            choose_with_body(Some(header), false, Some(html)),
            Some(Unsubscribe::Email { .. })
        ));
    }

    #[test]
    fn a_body_link_needs_words_that_read_as_leaving() {
        let html = r#"<a href="https://shop.example/sale">See the sale</a>"#;
        assert_eq!(choose_with_body(None, false, Some(html)), None);
        let aria = r#"<a aria-label="Unsubscribe" href="https://x.example/o">✕</a>"#;
        assert!(matches!(
            choose_with_body(None, false, Some(aria)),
            Some(Unsubscribe::BodyLink(_))
        ));
    }

    #[test]
    fn a_body_link_has_to_be_a_web_link() {
        let mailto = r#"<a href="mailto:leave@shop.example">Unsubscribe</a>"#;
        assert_eq!(choose_with_body(None, false, Some(mailto)), None);
        let last = r##"<a href="#top">Opt out</a>
            <a href="HTTPS://shop.example/o?a=1&amp;b=2"><img alt=""> Manage preferences </a>"##;
        assert_eq!(
            choose_with_body(None, false, Some(last)),
            Some(Unsubscribe::BodyLink(
                "HTTPS://shop.example/o?a=1&b=2".into()
            ))
        );
    }

    /// Each translated language finds its own unsubscribe link.
    #[test]
    fn a_body_link_can_read_as_leaving_in_each_translated_language() {
        for words in [
            "Darse de baja",
            "Se désabonner",
            "Disiscriviti",
            "Wypisz się",
            "Dezabonare",
            "Abonelikten çık",
            "Berhenti berlangganan",
            "Hủy đăng ký",
            "Κατάργηση εγγραφής",
            "Отписаться",
            "Відписатися",
            "配信停止はこちら",
            "수신거부",
            "退订",
            "取消訂閱",
        ] {
            let html = format!(r#"<a href="https://news.example/out?u=9">{words}</a>"#);
            assert_eq!(
                choose_with_body(None, false, Some(&html)),
                Some(Unsubscribe::BodyLink("https://news.example/out?u=9".into())),
                "{words}"
            );
        }
    }
}
