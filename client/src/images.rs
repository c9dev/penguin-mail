//! Who may load remote images.
//!
//! A remote image is a beacon: fetching it tells the sender the mail was
//! opened, from this address, at this minute. So nothing loads until the
//! reader says so, and this module holds the rule that decides whether
//! they already have.
//!
//! An entry names one address, or a whole domain. A domain entry covers
//! that domain and anything under it, which is what a mailing list needs,
//! and nothing else. Getting that comparison wrong hands the beacon to
//! whoever registers a lookalike, so it is written out here in one place
//! and tested from both sides.

use mailrs_domain::translate::{fill, gettext};
use mailrs_store::image_senders::ImageSender;

use crate::settings::RemoteImages;

/// Whether a conversation from these senders may load remote images:
/// always, when the person said so, or else when every sender is on the
/// list. Every sender has to be allowed, because the page carries one
/// policy for the whole conversation: one unknown sender in a thread
/// would otherwise load on the strength of the others.
pub fn allowed_for(remote: RemoteImages, list: &[ImageSender], senders: &[String]) -> bool {
    if remote == RemoteImages::Always {
        return true;
    }
    !senders.is_empty()
        && senders
            .iter()
            .all(|from| allowed(list, Some(from.as_str())))
}

/// Whether `from` may load remote images, given the whole list.
pub fn allowed(list: &[ImageSender], from: Option<&str>) -> bool {
    let Some(address) = from.map(str::trim).filter(|a| !a.is_empty()) else {
        return false;
    };
    let address = address.to_lowercase();
    let domain = domain_of(&address);
    list.iter().any(|entry| {
        if entry.whole_domain {
            domain.is_some_and(|domain| covers(&entry.sender, domain))
        } else {
            entry.sender == address
        }
    })
}

/// The domain half of an address, lower case. None when the address has no
/// `@`, or nothing after it.
pub fn domain_of(address: &str) -> Option<&str> {
    let (_, domain) = address.rsplit_once('@')?;
    let domain = domain.trim_end_matches('.');
    (!domain.is_empty()).then_some(domain)
}

/// Whether an entry for `rule` covers mail from `domain`: the same domain,
/// or one under it. `example.com` covers `mail.example.com` and refuses
/// both `notexample.com` and `example.com.evil.net`.
fn covers(rule: &str, domain: &str) -> bool {
    if rule == domain {
        return true;
    }
    domain
        .strip_suffix(rule)
        .is_some_and(|prefix| prefix.ends_with('.'))
}

/// What the person is asked once the images of a thread are loaded for
/// good, or when they choose Always Load Images: the sender, and the
/// sender's domain when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remember {
    /// The toast's question, "Always load images from {sender}?".
    pub line: String,
    pub sender: String,
    /// The domain, when the address has one to offer.
    pub domain: Option<String>,
    /// The dialog's heading and what it says under it.
    pub heading: String,
    pub body: String,
    /// The two answers' titles: "From {sender}", "From Anyone at {domain}".
    pub from_sender: String,
    pub from_domain: Option<String>,
}

/// The offer for mail from `from`: what to ask and how, whether or not
/// the sender is already on the list.
pub fn remember(from: &str) -> Remember {
    let domain = domain_of(from).map(str::to_string);
    Remember {
        line: fill(
            &gettext("Always load images from {sender}?"),
            &[("sender", from)],
        ),
        sender: from.to_string(),
        heading: gettext("Always Load Images?"),
        body: gettext("Loading a remote image tells the sender when you opened their mail."),
        from_sender: fill(&gettext("From {sender}"), &[("sender", from)]),
        from_domain: domain
            .as_deref()
            .map(|domain| fill(&gettext("From Anyone at {domain}"), &[("domain", domain)])),
        domain,
    }
}

/// The offer a one-time load makes: none when the newest sender names
/// nobody or is already allowed.
pub fn offer_after_load(newest: Option<&str>, list: &[ImageSender]) -> Option<Remember> {
    let from = newest?;
    (!allowed(list, Some(from))).then(|| remember(from))
}

/// What is said once a sender is remembered. `whole_domain` says `name`
/// is a domain.
pub fn remembered_line(name: &str, whole_domain: bool) -> String {
    if whole_domain {
        fill(
            &gettext("Images from anyone at {domain} will load from now on"),
            &[("domain", name)],
        )
    } else {
        fill(
            &gettext("Images from {sender} will load from now on"),
            &[("sender", name)],
        )
    }
}

/// Said when the message names no sender to remember.
pub fn no_sender_line() -> String {
    gettext("This message has no sender to remember.")
}

/// Said when remembering a sender failed.
pub fn failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not remember that sender: {reason}"),
        &[("reason", reason)],
    )
}

/// The names of the senders a question about several of them lists, with
/// "Unknown Sender" for a message that names none.
pub fn sender_names(senders: &[String]) -> Vec<String> {
    senders
        .iter()
        .map(|sender| {
            if sender.is_empty() {
                gettext("Unknown Sender")
            } else {
                sender.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(sender: &str) -> ImageSender {
        ImageSender {
            sender: sender.into(),
            whole_domain: false,
            allowed_at: 0,
        }
    }

    fn domain(sender: &str) -> ImageSender {
        ImageSender {
            sender: sender.into(),
            whole_domain: true,
            allowed_at: 0,
        }
    }

    #[test]
    fn an_allowed_address_loads_and_another_does_not() {
        let list = [address("ann@example.com")];
        assert!(allowed(&list, Some("ann@example.com")));
        assert!(!allowed(&list, Some("bob@example.com")));
        assert!(!allowed(&list, Some("ann@other.com")));
    }

    #[test]
    fn capitals_do_not_change_the_answer() {
        let list = [address("ann@example.com")];
        assert!(allowed(&list, Some("Ann@Example.COM")));
        assert!(allowed(&[domain("example.com")], Some("ANN@EXAMPLE.COM")));
    }

    #[test]
    fn a_message_with_no_sender_loads_nothing() {
        let list = [address("ann@example.com"), domain("example.com")];
        assert!(!allowed(&list, None));
        assert!(!allowed(&list, Some("")));
        assert!(!allowed(&list, Some("   ")));
    }

    #[test]
    fn a_domain_covers_what_is_under_it_and_nothing_beside_it() {
        let list = [domain("example.com")];
        assert!(allowed(&list, Some("news@example.com")));
        assert!(allowed(&list, Some("news@mail.example.com")));
        assert!(allowed(&list, Some("news@a.b.example.com")));
        // The cases that would hand the beacon to a stranger.
        assert!(!allowed(&list, Some("news@notexample.com")));
        assert!(!allowed(&list, Some("news@example.com.evil.net")));
        assert!(!allowed(&list, Some("news@evil.net")));
        assert!(!allowed(&list, Some("news@xexample.com")));
        // A domain entry is not an address entry.
        assert!(!allowed(&list, Some("example.com")));
    }

    #[test]
    fn an_address_entry_covers_only_that_address() {
        let list = [address("news@example.com")];
        assert!(!allowed(&list, Some("news@mail.example.com")));
        assert!(!allowed(&list, Some("other@example.com")));
    }

    #[test]
    fn a_trailing_dot_is_the_same_domain() {
        // A fully qualified name ends in a dot. It is the same host.
        assert!(allowed(&[domain("example.com")], Some("news@example.com.")));
        assert_eq!(domain_of("news@example.com."), Some("example.com"));
        assert_eq!(domain_of("nobody"), None);
        assert_eq!(domain_of("nobody@"), None);
    }

    #[test]
    fn a_conversation_loads_only_when_every_sender_may_or_the_person_said_always() {
        let list = [address("news@example.com")];
        let both = ["news@example.com".to_string(), "bob@other.example".into()];
        assert!(allowed_for(RemoteImages::Ask, &list, &both[..1]));
        assert!(!allowed_for(RemoteImages::Ask, &list, &both));
        assert!(!allowed_for(RemoteImages::Ask, &list, &[]));
        assert!(allowed_for(RemoteImages::Always, &[], &both));
        assert!(allowed_for(RemoteImages::Always, &[], &[]));
    }

    #[test]
    fn the_domain_choice_shows_only_for_a_domain_with_a_name() {
        let offer = remember("ann@example.com");
        assert_eq!(offer.domain.as_deref(), Some("example.com"));
        assert_eq!(
            offer.from_domain.as_deref(),
            Some("From Anyone at example.com")
        );
        assert_eq!(offer.from_sender, "From ann@example.com");
        assert_eq!(offer.line, "Always load images from ann@example.com?");
        let none = remember("no-at-sign");
        assert_eq!(none.domain, None);
        assert_eq!(none.from_domain, None);
        assert_eq!(remember("ann@").domain, None);
    }

    #[test]
    fn a_one_time_load_offers_only_a_sender_not_yet_allowed() {
        let list = vec![address("ann@example.com")];
        assert!(offer_after_load(Some("ann@example.com"), &list).is_none());
        assert!(offer_after_load(None, &list).is_none());
        let offered = offer_after_load(Some("bob@example.com"), &list).unwrap();
        assert_eq!(offered.sender, "bob@example.com");
    }

    #[test]
    fn what_is_said_names_the_address_or_the_domain() {
        assert_eq!(
            remembered_line("ann@example.com", false),
            "Images from ann@example.com will load from now on"
        );
        assert_eq!(
            remembered_line("example.com", true),
            "Images from anyone at example.com will load from now on"
        );
        assert_eq!(
            sender_names(&["a@b.c".into(), String::new()]),
            ["a@b.c", "Unknown Sender"]
        );
    }
}
