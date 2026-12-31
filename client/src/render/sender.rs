//! The warning above a message whose sender is probably not who they seem,
//! and the line that takes its place once the reader says they know the
//! address. Its buttons are `mailrs:` links, which mail cannot write: the
//! sanitizer keeps no such address.

use std::fmt::Write;
use std::ops::Range;

use crate::press::action::Action;
use mailrs_domain::alike::{Domain, is_hidden};
use mailrs_domain::translate::{fill, gettext};

use super::escape;
use crate::link_safety::visible;
use crate::sender_doubt::differing;
use crate::sender_warning::{Warned, Warning};

/// Characters of a name, a mailbox and a domain that are shown.
const NAME: usize = 60;
const LOCAL: usize = 40;
const HOST: usize = 60;

/// What one article says about its sender.
#[derive(Debug, Clone, Copy)]
pub struct Note<'a> {
    pub warned: &'a Warned,
    /// The reader has just said they know the address.
    pub known: bool,
    /// The page has no handler for the warning's links, so it shows the
    /// words alone.
    pub bare: bool,
}

/// What a link of the warning asks the window to do.
pub fn action_of(uri: &str) -> Option<Action> {
    let (what, id) = uri.strip_prefix("mailrs:sender/")?.split_once('/')?;
    if id.is_empty() {
        return None;
    }
    let message_id = id.to_string();
    Some(match what {
        "junk" => Action::MoveToJunk,
        "know" => Action::KnowSender {
            message_id,
            known: true,
        },
        "undo" => Action::KnowSender {
            message_id,
            known: false,
        },
        _ => return None,
    })
}

/// The first `most` characters, and a mark when there were more.
fn head(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// Text a sender chose, as it is safe to show: hidden and direction
/// changing characters spelled out, and set apart from the sentence's own
/// direction.
fn shown(text: &str) -> String {
    escape(&visible(text))
}

/// An address cut at a sane length, keeping the end of its domain, which
/// says whose it is. `mark` is a range of bytes of the domain to set off.
fn address(local: &str, host: &str, mark: Option<Range<usize>>) -> String {
    let cut = host
        .char_indices()
        .rev()
        .nth(HOST - 1)
        .map_or(0, |(at, _)| at);
    let mut out = String::from("<bdi>");
    let _ = write!(out, "{}@", shown(&head(local, LOCAL)));
    if cut > 0 {
        out.push('…');
    }
    match mark.filter(|mark| mark.start >= cut && !mark.is_empty()) {
        Some(mark) => {
            let _ = write!(
                out,
                "{}<mark>{}</mark>{}",
                shown(&host[cut..mark.start]),
                shown(&host[mark.clone()]),
                shown(&host[mark.end..]),
            );
        }
        None => out.push_str(&shown(&host[cut..])),
    }
    out.push_str("</bdi>");
    out
}

/// `whole` as the warning shows it.
fn plain_address(whole: &str) -> String {
    match whole.rsplit_once('@') {
        Some((local, host)) => address(local, host, None),
        None => format!("<bdi>{}</bdi>", shown(&head(whole, HOST))),
    }
}

/// The sender's address with what differs from `domain` marked, and its
/// domain in its own letters rather than in punycode.
fn marked_address(whole: &str, domain: &str) -> String {
    let Some((local, host)) = whole.rsplit_once('@') else {
        return plain_address(whole);
    };
    // Decoding drops characters nobody sees, which are then worth showing.
    if host.chars().any(is_hidden) {
        return address(local, host, None);
    }
    let (read, _) = idna::domain_to_unicode(host);
    let mark = Domain::of(&read)
        .filter(|own| read.ends_with(own.name()))
        .map(|own| {
            let start = read.len() - own.name().len();
            let differs = differing(own.name(), domain);
            start + differs.start..start + differs.end
        });
    address(local, &read, mark)
}

/// The word a person is addressed by.
fn first_name(name: &str) -> &str {
    let given = name.split_once(',').map_or(name, |(_, given)| given);
    given.split_whitespace().next().unwrap_or(name)
}

fn title_and_words(warned: &Warned) -> (String, String) {
    let sender = &warned.address;
    let name = head(&warned.name, NAME);
    // The template is escaped first, so what goes into it keeps its markup.
    let says = |template: String, values: &[(&str, &str)]| fill(&escape(&template), values);
    match &warned.doubt {
        Warning::Lookalike { domain, known } => (
            escape(&gettext("This address only looks like one you know")),
            says(
                gettext("You write to {known}. This came from {address}."),
                &[
                    ("known", &plain_address(known)),
                    ("address", &marked_address(sender, domain)),
                ],
            ),
        ),
        Warning::OwnDomain { domain } => (
            escape(&gettext("This address only looks like one you know")),
            says(
                gettext("Your own address ends in @{domain}. This came from {address}."),
                &[
                    ("domain", &shown(domain)),
                    ("address", &marked_address(sender, domain)),
                ],
            ),
        ),
        Warning::Unconfirmed => (
            says(
                gettext("This may not be from {name}"),
                &[("name", &format!("<bdi>{}</bdi>", shown(&name)))],
            ),
            says(
                gettext(
                    "It says it came from {address}, but the check of the sender failed. \
                     Contact them in a way you already know before you reply or open a link.",
                ),
                &[("address", &plain_address(sender))],
            ),
        ),
        Warning::KnownName {
            known,
            first_message,
        } => {
            let words = match first_message {
                Some(true) => {
                    gettext("You know {name} at {known}. This is the first message from {address}.")
                }
                Some(false) => {
                    gettext("You know {name} at {known}. You have never written to {address}.")
                }
                // Older mail is not all here, so neither can be said.
                None => gettext("You know {name} at {known}. This came from {address}."),
            };
            (
                says(
                    gettext("This may not be the {name} you know"),
                    &[("name", &format!("<bdi>{}</bdi>", shown(&name)))],
                ),
                says(
                    words,
                    &[
                        (
                            "name",
                            &format!(
                                "<bdi>{}</bdi>",
                                shown(&head(first_name(&warned.name), NAME))
                            ),
                        ),
                        ("known", &plain_address(known)),
                        ("address", &plain_address(sender)),
                    ],
                ),
            )
        }
    }
}

/// The note for one article. `in_junk` hides Move to Junk, the message
/// being there already.
pub(crate) fn note(html: &mut String, message_id: &str, note: Note<'_>, in_junk: bool) {
    let id = escape(message_id);
    let button = |html: &mut String, what: &str, label: String| {
        let _ = write!(
            html,
            "<a role=\"button\" href=\"mailrs:sender/{what}/{id}\">{}</a>",
            escape(&label)
        );
    };
    if note.known {
        let _ = write!(
            html,
            "<p class=\"sender-known\" role=\"status\"><span>{}</span>",
            escape(&gettext("No more warnings for this address."))
        );
        if !note.bare {
            button(html, "undo", gettext("Undo"));
        }
        html.push_str("</p>");
        return;
    }
    let (title, words) = title_and_words(note.warned);
    let _ = write!(
        html,
        "<aside class=\"sender-warning\" role=\"note\"><strong>{title}</strong><p>{words}</p>"
    );
    // A failed check is about this message, so knowing the address says
    // nothing about it.
    let know = !matches!(note.warned.doubt, Warning::Unconfirmed);
    if !note.bare && (!in_junk || know) {
        html.push_str("<div class=\"acts\">");
        if !in_junk {
            button(html, "junk", gettext("Move to Junk"));
        }
        if know {
            button(html, "know", gettext("I Know This Address"));
        }
        html.push_str("</div>");
    }
    html.push_str("</aside>");
}

/// The note's styles, in the colours of the approved design.
pub(super) fn css(dark: bool) -> String {
    let caution = if dark { "#f8a13f" } else { "#9c4a00" };
    format!(
        ".sender-warning{{--doubt:{caution};margin:16px 0 18px;padding:12px 14px 14px;border-radius:10px;\
background:color-mix(in srgb,var(--doubt) 9%,var(--bg));border:1px solid var(--line);font-size:14px}}\
.sender-warning strong{{display:block;color:var(--doubt);font-size:15px}}\
.sender-warning p{{margin:3px 0 0;overflow-wrap:anywhere}}\
.sender-warning mark{{background:color-mix(in srgb,var(--doubt) 30%,transparent);color:inherit;border-radius:3px;font-weight:700}}\
.sender-warning .acts{{display:flex;flex-wrap:wrap;gap:8px;margin-top:12px}}\
.sender-warning a,.sender-known a{{display:inline-flex;align-items:center;min-height:36px;padding:0 14px;\
border-radius:8px;background:color-mix(in srgb,var(--fg) 10%,transparent);color:var(--fg);\
font-weight:600;font-size:14px;text-decoration:none}}\
.sender-warning a:hover,.sender-known a:hover{{background:color-mix(in srgb,var(--fg) 16%,transparent)}}\
.sender-warning a:active,.sender-known a:active{{background:color-mix(in srgb,var(--fg) 22%,transparent)}}\
.sender-warning a:focus-visible,.sender-known a:focus-visible{{outline:3px solid var(--accent);outline-offset:2px}}\
.sender-known{{display:flex;flex-wrap:wrap;align-items:center;gap:4px 12px;margin:16px 0 18px;color:var(--dim);font-size:14px}}\
@media (pointer:coarse){{.sender-warning a,.sender-known a{{min-height:44px}}}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warned(address: &str, name: &str, doubt: Warning) -> Warned {
        Warned {
            address: address.into(),
            name: name.into(),
            doubt,
        }
    }

    fn page(warned: &Warned, known: bool, in_junk: bool) -> String {
        let mut html = String::new();
        note(
            &mut html,
            "m1",
            Note {
                warned,
                known,
                bare: false,
            },
            in_junk,
        );
        html
    }

    fn lookalike(address: &str) -> Warned {
        warned(
            address,
            "Harbor Books",
            Warning::Lookalike {
                domain: "harborbooks.example".into(),
                known: "orders@harborbooks.example".into(),
            },
        )
    }

    #[test]
    fn a_lookalike_names_both_addresses_and_marks_what_differs() {
        let html = page(&lookalike("orders@harb0rbooks.example"), false, false);
        assert!(html.contains("This address only looks like one you know"));
        assert!(html.contains("orders@harborbooks.example"));
        assert!(
            html.contains("orders@harb<mark>0</mark>rbooks.example"),
            "{html}"
        );
        assert!(html.contains("href=\"mailrs:sender/junk/m1\""));
        assert!(html.contains("href=\"mailrs:sender/know/m1\""));
    }

    #[test]
    fn a_punycode_domain_is_shown_in_its_letters_with_them_marked() {
        let ascii = idna::domain_to_ascii("h\u{0430}rborbooks.example").unwrap();
        let html = page(&lookalike(&format!("a@{ascii}")), false, false);
        assert!(
            html.contains("h<mark>\u{0430}</mark>rborbooks.example"),
            "{html}"
        );
    }

    #[test]
    fn what_a_sender_wrote_is_escaped_shown_and_cut() {
        let name = format!("Rita <b>\u{202e}{}", "x".repeat(500));
        let html = page(
            &warned(
                &format!("{}@{}.example", "l".repeat(500), "d".repeat(500)),
                &name,
                Warning::Unconfirmed,
            ),
            false,
            false,
        );
        assert!(
            !html.contains("<b>") && !html.contains('\u{202e}'),
            "{html}"
        );
        assert!(html.contains("\\u{202e}"));
        assert!(html.len() < 1_000, "{}", html.len());
        assert!(html.contains("d.example"), "the end of the domain stays");
    }

    #[test]
    fn a_failed_check_offers_no_way_to_vouch_for_the_address() {
        let html = page(
            &warned(
                "security@alder-bank.example",
                "Alder Bank",
                Warning::Unconfirmed,
            ),
            false,
            false,
        );
        assert!(html.contains("This may not be from <bdi>Alder Bank</bdi>"));
        assert!(!html.contains("sender/know/"));
    }

    #[test]
    fn a_known_name_says_whether_this_is_the_first_message() {
        let told = |first_message| {
            page(
                &warned(
                    "rita.office@mailbox.example",
                    "Alves, Rita",
                    Warning::KnownName {
                        known: "rita@example.org".into(),
                        first_message,
                    },
                ),
                false,
                false,
            )
        };
        assert!(told(Some(true)).contains("You know <bdi>Rita</bdi> at"));
        assert!(told(Some(true)).contains("This is the first message from"));
        assert!(told(Some(false)).contains("You have never written to"));
        assert!(told(None).contains("This came from "));
    }

    #[test]
    fn junk_is_not_offered_in_junk_and_a_known_address_can_be_taken_back() {
        let warned = lookalike("orders@harb0rbooks.example");
        assert!(!page(&warned, false, true).contains("sender/junk/"));
        let done = page(&warned, true, false);
        assert!(done.contains("No more warnings for this address."));
        assert!(done.contains("href=\"mailrs:sender/undo/m1\""));
        assert!(!done.contains("sender-warning"));
    }

    #[test]
    fn a_page_with_no_handler_has_the_words_and_no_buttons() {
        let warned = lookalike("orders@harb0rbooks.example");
        for known in [false, true] {
            let mut html = String::new();
            let bare = true;
            note(
                &mut html,
                "m1",
                Note {
                    warned: &warned,
                    known,
                    bare,
                },
                false,
            );
            assert!(!html.contains("mailrs:sender/"), "{html}");
            assert!(!html.is_empty());
        }
    }

    #[test]
    fn only_the_warnings_own_links_are_read() {
        assert!(matches!(
            action_of("mailrs:sender/know/a/b"),
            Some(Action::KnowSender { message_id, known: true }) if message_id == "a/b"
        ));
        assert!(matches!(
            action_of("mailrs:sender/undo/m1"),
            Some(Action::KnowSender { known: false, .. })
        ));
        // The toolbar's Junk takes mail out again when the list open is
        // Junk, so the button has an action of its own.
        assert!(matches!(
            action_of("mailrs:sender/junk/m1"),
            Some(Action::MoveToJunk)
        ));
        assert!(action_of("mailrs:sender/other/m1").is_none());
        assert!(action_of("mailrs:sender/junk/").is_none());
        let mail = "<a href=\"mailrs:sender/know/m1\">x</a>";
        assert!(!crate::sanitize::sanitize_html(mail, None).contains("mailrs:"));
    }
}
