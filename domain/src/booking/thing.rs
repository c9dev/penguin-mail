//! What a reader of markup hands the mapping: a generic tree of
//! schema.org things, with every value still as the sender wrote it, and
//! the one type a link may have.

use serde::{Deserialize, Serialize};

/// The most characters of one text value.
pub const TEXT_LIMIT: usize = 512;
/// The most characters of one URL.
pub const URL_LIMIT: usize = 2048;

/// A link the card may offer: `https`, with a host, and no user or
/// password part. Only [`HttpsUrl::parse`] makes one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HttpsUrl(String);

impl HttpsUrl {
    pub fn parse(text: &str) -> Option<HttpsUrl> {
        let text = text.trim();
        if text.is_empty()
            || text.len() > URL_LIMIT
            || text.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        let rest = text
            .get(..8)
            .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
            .map(|_| &text[8..])?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains('@') {
            return None;
        }
        let host = authority
            .rsplit_once(':')
            .map_or(authority, |(host, port)| {
                match port.bytes().all(|b| b.is_ascii_digit()) {
                    true => host,
                    false => authority,
                }
            });
        let valid = !host.is_empty()
            && host.contains('.')
            && !host.starts_with(['.', '-'])
            && !host.ends_with('-')
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        valid.then(|| HttpsUrl(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn host(&self) -> &str {
        let rest = &self.0[8..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        authority.split(':').next().unwrap_or(authority)
    }
}

impl TryFrom<String> for HttpsUrl {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        HttpsUrl::parse(&text).ok_or("not an https link")
    }
}

impl From<HttpsUrl> for String {
    fn from(url: HttpsUrl) -> String {
        url.0
    }
}

/// A property's value: text, a link, or another thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Url(String),
    Thing(Thing),
}

/// One schema.org item: its types and its properties in the order read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thing {
    pub types: Vec<String>,
    pub props: Vec<(String, Value)>,
}

fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{00AD}')
}

/// A text value as a card may show it: trimmed, control characters out,
/// at most [`TEXT_LIMIT`] characters, never empty.
pub fn clean(text: &str) -> Option<String> {
    // Bidi controls and zero-width marks can make a name read as another
    // one, so they go; other control characters become spaces.
    let text: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.chars().take(TEXT_LIMIT).collect();
    (!text.is_empty()).then_some(text)
}

impl Thing {
    pub fn is(&self, kind: &str) -> bool {
        self.types.iter().any(|t| t == kind)
    }

    /// Whether the thing has any of these types.
    pub fn is_any(&self, kinds: &[&str]) -> bool {
        kinds.iter().any(|k| self.is(k))
    }

    pub fn values<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
        let name = name.to_string();
        self.props
            .iter()
            .filter(move |(n, _)| *n == name)
            .map(|(_, v)| v)
    }

    /// The first text under any of `names`, cleaned. A thing's own `name`
    /// stands in for it when only a thing was given.
    pub fn text(&self, names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| {
            self.values(name).find_map(|value| match value {
                Value::Text(text) => clean(text),
                Value::Thing(thing) => thing.text(&["name"]),
                Value::Url(_) => None,
            })
        })
    }

    pub fn thing<'a>(&'a self, names: &[&str]) -> Option<&'a Thing> {
        names.iter().find_map(|name| {
            self.values(name).find_map(|value| match value {
                Value::Thing(thing) => Some(thing),
                _ => None,
            })
        })
    }

    pub fn things<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a Thing> + use<'a> {
        self.values(name).filter_map(|value| match value {
            Value::Thing(thing) => Some(thing),
            _ => None,
        })
    }

    /// The first https link under any of `names`.
    pub fn link(&self, names: &[&str]) -> Option<HttpsUrl> {
        names.iter().find_map(|name| {
            self.values(name).find_map(|value| match value {
                Value::Url(url) | Value::Text(url) => HttpsUrl::parse(url),
                Value::Thing(thing) => thing.link(&["url"]),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_with_a_host_and_no_user_is_a_link() {
        for good in [
            "https://example.com/manage?x=1",
            "HTTPS://Example.com",
            "https://example.com:8443/a",
        ] {
            assert!(HttpsUrl::parse(good).is_some(), "{good}");
        }
        for bad in [
            "http://example.com",
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://user:pw@example.com/",
            "https://user@example.com/",
            "https:///path",
            "https://localhost/",
            "https://exa mple.com/",
            "https://example.com/\u{7}",
            "https://ex%41mple.com/",
            "//example.com/",
            "",
        ] {
            assert!(HttpsUrl::parse(bad).is_none(), "{bad}");
        }
        let long = format!("https://example.com/{}", "a".repeat(URL_LIMIT));
        assert!(HttpsUrl::parse(&long).is_none());
    }

    #[test]
    fn a_link_names_its_host() {
        let url = HttpsUrl::parse("https://check.in.example.com:8443/a?b=c").unwrap();
        assert_eq!(url.host(), "check.in.example.com");
    }

    #[test]
    fn a_stored_link_that_is_not_https_does_not_load() {
        assert!(serde_json::from_str::<HttpsUrl>("\"http://example.com\"").is_err());
        assert!(serde_json::from_str::<HttpsUrl>("\"https://example.com\"").is_ok());
    }

    #[test]
    fn text_loses_control_characters_and_stops_at_the_limit() {
        assert_eq!(
            clean("  Dana\u{0}\u{7}  Reyes\n"),
            Some("Dana Reyes".into())
        );
        assert_eq!(clean("\u{1}\u{2}"), None);
        assert_eq!(
            clean("Pay\u{202E}lap\u{2066}al\u{200B}"),
            Some("Paylapal".into()),
            "bidi and zero-width marks go"
        );
        assert_eq!(
            clean(&"x".repeat(2000)).map(|t| t.chars().count()),
            Some(TEXT_LIMIT)
        );
    }
}
