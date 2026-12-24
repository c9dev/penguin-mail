//! Links in the model's words. A reply can carry an address a message put
//! into it, so a link opens only when the app's own checks find nothing
//! wrong with it, and it says which site it goes to.

use crate::link_safety;

/// How a window shows a link of a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyLink {
    /// The address a click opens, or none for a link that stays text.
    pub address: Option<String>,
    /// What follows the words: the site a link goes to, or the whole
    /// address of one that stays text. Empty when the words say it already.
    pub after: String,
}

/// A link to `address` under `words`. Only a web or mail address can open,
/// and only one with nothing wrong with it; any other address is printed as
/// text, so the person sees where it goes.
pub fn reply_link(address: &str, words: &str) -> ReplyLink {
    match link_safety::inspect(address, words) {
        Some(link) if link.concern.is_none() => {
            let plain = words.trim().trim_end_matches('/');
            let same = [address, link.address.as_str()]
                .iter()
                .any(|a| a.trim_end_matches('/').trim_start_matches("mailto:") == plain);
            ReplyLink {
                after: match same {
                    true => String::new(),
                    false => format!(" ({})", link.site),
                },
                address: Some(link.address),
            }
        }
        Some(link) => ReplyLink {
            after: format!(" ({})", link.address),
            address: None,
        },
        None => ReplyLink {
            after: format!(" ({})", super::show_marks(address)),
            address: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_opens_and_names_its_site_unless_the_words_do() {
        let link = reply_link("https://docs.example.com/a", "the guide");
        assert_eq!(link.address.as_deref(), Some("https://docs.example.com/a"));
        assert_eq!(link.after, " (example.com)");
        let same = reply_link("https://example.com/", "https://example.com");
        assert!(same.address.is_some());
        assert_eq!(same.after, "");
        assert_eq!(reply_link("mailto:ann@example.com", "ann@example.com").after, "");
    }

    #[test]
    fn a_link_that_poses_as_another_site_stays_text() {
        let posing = reply_link("https://evil.example/login", "bank.com");
        assert_eq!(posing.address, None);
        assert_eq!(posing.after, " (https://evil.example/login)");
        let other = reply_link("file:///etc/passwd", "notes");
        assert_eq!(other.address, None);
        assert_eq!(other.after, " (file:///etc/passwd)");
        // A character nobody sees is spelled out, so it cannot hide a part.
        let hidden = reply_link("file:///notes\u{202e}txt", "notes");
        assert_eq!(hidden.address, None);
        assert!(!hidden.after.contains('\u{202e}'), "{}", hidden.after);
    }
}
