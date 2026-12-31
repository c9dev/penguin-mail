//! The menu a link inside a message body opens, and the warning its hover
//! carries.
//!
//! A web link names its destination site, as the link preview does, and
//! offers to copy the address, plus a copy without tracking parameters when
//! it has any. A mail link offers to copy its address. [`entries`] decides
//! what the menu holds with no widget in sight.

use url::Url;

use crate::link_safety::{self, Concern};
use crate::trackers;
use mailrs_domain::translate::gettext;

/// What an item does with its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    CopyLink,
    CopyLinkWithoutTrackers,
    CopyAddress,
}

/// One item: its words, what it does and the text that gets.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub kind: Kind,
    pub text: String,
}

/// The heading and items for `href`, or nothing when it is no web or mail link.
pub fn entries(href: &str) -> Option<(String, Vec<Entry>)> {
    let href = href.trim();
    let url = Url::parse(href).ok()?;
    let entry = |label: String, kind, text: &str| Entry {
        label,
        kind,
        text: text.to_string(),
    };
    if url.scheme() == "mailto" {
        let address = mailto_address(&url)?;
        return Some((
            address.clone(),
            vec![entry(gettext("Copy Address"), Kind::CopyAddress, &address)],
        ));
    }
    let (site, clean) = trackers::web_link(&url)?;
    let mut items = vec![entry(gettext("Copy Link"), Kind::CopyLink, href)];
    if let Some(clean) = clean {
        items.push(entry(
            gettext("Copy Link Without Trackers"),
            Kind::CopyLinkWithoutTrackers,
            &clean,
        ));
    }
    Some((site.to_string(), items))
}

/// `raw` with its `%xx` escapes undone, or none when an escape is broken or
/// the bytes are not text.
pub fn unescape(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = raw.get(at + 1..at + 3)?;
            // `from_str_radix` takes a leading sign, which an escape never has.
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(pair, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn mailto_address(url: &Url) -> Option<String> {
    let decode = |raw: &str| {
        let text = unescape(raw)?;
        let text = text.trim();
        (!text.is_empty() && !link_safety::has_hidden(text)).then(|| text.to_owned())
    };
    decode(url.path()).or_else(|| {
        url.query()?.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            k.eq_ignore_ascii_case("to").then(|| decode(v)).flatten()
        })
    })
}

/// The link `href` is opened as: without its tracking parameters when the
/// preference asks for that and it has any.
pub fn opened(href: &str, strip_trackers: bool) -> String {
    strip_trackers
        .then(|| trackers::strip(href))
        .flatten()
        .unwrap_or_else(|| href.to_string())
}

/// Counts, for the Privacy page, a link that lost its tracking codes on
/// the way out. Nothing waits for it, so a busy store never holds the link
/// back, and a failure never stops it.
pub fn count_cleaned(core: &crate::core::Core) {
    let db = core.db.clone();
    core.spawn(async move {
        if let Err(err) = db.write(mailrs_store::privacy::link_cleaned).await {
            tracing::debug!(error = %err, "could not count a cleaned link");
        }
    });
}

/// What a hovered link shows: the site, the address, and why it looks
/// unsafe in words, or none when it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub site: String,
    pub address: String,
    pub reason: String,
}

/// The preview of `href` as `text` shows it, or none for a link with no
/// preview.
pub fn preview(href: &str, text: &str) -> Option<Preview> {
    let link = link_safety::inspect(href, text)?;
    let reason = match link.concern {
        Some(Concern::DifferentSite) => {
            gettext("The displayed address points to a different site.")
        }
        Some(Concern::Credentials) => {
            gettext("This address contains a username that can disguise the destination.")
        }
        Some(Concern::HiddenCharacters) => {
            gettext("This link contains hidden or direction-changing characters.")
        }
        None => String::new(),
    };
    Some(Preview {
        site: link.site,
        address: link.address,
        reason,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_escape_is_two_hex_digits_and_nothing_else() {
        assert_eq!(unescape("a%20b").as_deref(), Some("a b"));
        assert_eq!(unescape("%C3%A9").as_deref(), Some("\u{e9}"));
        // Rust's own radix parse takes a sign, which an escape never has.
        assert_eq!(unescape("%+1"), None);
        assert_eq!(unescape("%-1"), None);
        assert_eq!(unescape("%2"), None);
        assert_eq!(unescape("%zz"), None);
    }

    use super::*;

    fn labels(href: &str) -> Vec<String> {
        entries(href)
            .map(|(_, items)| items.into_iter().map(|item| item.label).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_web_link_names_its_site_and_offers_a_copy() {
        let (heading, _) = entries("https://www.example.com/read?id=1").unwrap();
        assert_eq!(heading, "example.com");
        assert_eq!(labels("https://www.example.com/read?id=1"), ["Copy Link"]);
    }

    #[test]
    fn a_tracked_link_also_offers_a_clean_copy() {
        let (_, items) = entries("https://example.com/read?id=1&utm_source=news").unwrap();
        assert_eq!(
            items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Copy Link", "Copy Link Without Trackers"]
        );
        assert_eq!(
            items[0].text,
            "https://example.com/read?id=1&utm_source=news"
        );
        assert_eq!(items[1].text, "https://example.com/read?id=1");
    }

    #[test]
    fn a_mail_link_copies_its_decoded_address_and_rejects_empty_or_control_chars() {
        let (heading, items) = entries("mailto:ann%40example.com?subject=Hi").unwrap();
        assert_eq!(heading, "ann@example.com");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Copy Address");
        assert_eq!(items[0].text, "ann@example.com");

        let (heading, items) = entries("mailto:?to=bob+news%40example.com&subject=Hi").unwrap();
        assert_eq!(heading, "bob+news@example.com");
        assert_eq!(items[0].text, "bob+news@example.com");

        let (heading, items) = entries("mailto:%20?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:%FF?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:?to=%FF&to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:%C3%28@example.com?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        assert!(entries("mailto:?subject=Hi").is_none());
        assert!(entries("mailto:%20").is_none());
        assert!(entries("mailto:%FF").is_none());
        assert!(entries("mailto:").is_none());
        assert!(entries("mailto:ann%0a@example.com").is_none());
    }

    #[test]
    fn ip_address_link_uses_full_host_as_heading() {
        let (heading, _) = entries("http://192.168.0.1/status").unwrap();
        assert_eq!(heading, "192.168.0.1");
    }

    #[test]
    fn a_percent_escaped_mailto_gives_its_address() {
        let (heading, _) = entries("mailto:ann%40example.com").unwrap();
        assert_eq!(heading, "ann@example.com");
        assert!(
            entries("mailto:ann%4").is_none(),
            "a broken escape gives none"
        );
        assert!(entries("mailto:ann%zz@example.com").is_none());
    }

    #[test]
    fn a_link_whose_text_names_another_site_warns() {
        let shown = preview("https://evil.example/login", "https://bank.example").unwrap();
        assert!(shown.address.contains("evil.example"));
        assert!(shown.reason.contains("different site"));
        let plain = preview("https://example.com/read", "Read more").unwrap();
        assert!(plain.reason.is_empty());
    }

    #[test]
    fn opening_a_tracked_link_strips_it_when_asked() {
        let tracked = "https://example.com/read?id=1&utm_source=news";
        assert_eq!(opened(tracked, true), "https://example.com/read?id=1");
        assert_eq!(opened(tracked, false), tracked);
        assert_eq!(opened("https://example.com/", true), "https://example.com/");
    }

    #[test]
    fn other_links_get_no_menu() {
        assert!(entries("javascript:alert(1)").is_none());
        assert!(entries("ftp://example.com/").is_none());
    }
}
