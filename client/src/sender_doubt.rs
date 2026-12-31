//! Whether a sender is probably not who they seem, worked out from what is
//! already on this computer. No store, no network: the caller says who the
//! person knows, and gets at most one reason to warn about.

use std::ops::Range;

use mailrs_domain::EpochMillis;
use mailrs_domain::alike::{Domain, name_key, skeleton};
use mailrs_domain::booking::registrable;
use mailrs_store::contacts::is_automated;

/// An address that has been writing this long is no longer a stranger
/// using a known name.
const WRITING_LONG: EpochMillis = 30 * 24 * 60 * 60 * 1000;

/// Words of a display name that name a desk rather than a person, without
/// the ones that are also surnames (Sales, Help).
const ROLES: &[&str] = &[
    "accounts",
    "admin",
    "apoio",
    "assistance",
    "assistenza",
    "atencion",
    "atendimento",
    "billing",
    "desk",
    "equipa",
    "equipe",
    "equipo",
    "faturacao",
    "facturacion",
    "helpdesk",
    "info",
    "kundendienst",
    "kundenservice",
    "office",
    "service",
    "services",
    "soporte",
    "suporte",
    "support",
    "team",
];

/// Whether a display name is a desk's: "Customer Support", "Billing Team".
pub fn is_role_name(name: &str) -> bool {
    name_key(name).is_some_and(|key| {
        key.split(' ')
            .any(|word| ROLES.iter().any(|role| skeleton(role) == word))
    })
}

/// The bytes of `sender` that differ from `known`, to mark in a warning.
pub fn differing(sender: &str, known: &str) -> Range<usize> {
    let same = |a: &mut dyn Iterator<Item = (char, char)>| {
        a.take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .collect::<Vec<_>>()
    };
    let head: usize = same(&mut sender.chars().zip(known.chars())).iter().sum();
    let tail: usize = same(
        &mut sender[head..]
            .chars()
            .rev()
            .zip(known[head..].chars().rev()),
    )
    .iter()
    .sum();
    let end = sender.len() - tail;
    if head < end {
        return head..end;
    }
    let before = sender[..head].chars().next_back().map_or(0, char::len_utf8);
    head - before..head
}

/// One received message's sender. The person's own sent mail, drafts and
/// queued mail are not judged, so never asked about.
pub struct Sender<'a> {
    pub email: &'a str,
    /// The display name, as the message writes it.
    pub name: &'a str,
    /// When this message was written.
    pub date: EpochMillis,
    /// An address the person wrote to, holds in a contact list, owns, or
    /// marked with I Know This Address.
    pub trusted: bool,
    pub dmarc: Option<bool>,
    /// Came through a mailing list.
    pub list: bool,
    /// Forwarded on by a server or a person.
    pub forwarded: bool,
    /// The earliest message from this address before this one.
    pub first_seen: Option<EpochMillis>,
}

/// What the person knows that bears on one sender.
#[derive(Default)]
pub struct Known<'a> {
    /// The domains of the person's own addresses.
    pub own: &'a [Domain],
    /// Domains the person wrote to and got mail from, the only others an
    /// imitation is looked for: one only written to is often a typing slip.
    pub imitable: &'a [Domain],
    /// The sender's domain is one the person writes to or holds in a
    /// contact list.
    pub domain_known: bool,
    /// The person has written to the sender's domain.
    pub domain_written: bool,
    /// The addresses of known people whose [`name_key`] is the sender's,
    /// the one to show first.
    pub namesakes: &'a [&'a str],
    /// Whether the store can have seen all of the person's mail.
    pub whole_history: bool,
}

/// Why a sender is in doubt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doubt {
    /// The domain only reads like `known`, one the person writes to, or
    /// one of their own.
    Lookalike { known: String, own: bool },
    /// The sender's own domain says this is not from it.
    Unconfirmed,
    /// The name of a known person, who writes from `known`.
    KnownName {
        known: String,
        /// Whether no earlier message from the address is stored. `None` when
        /// the person's older mail is not all here to tell.
        first_message: Option<bool>,
    },
}

/// The first reason to warn about `sender`, if any.
pub fn judge(sender: &Sender<'_>, known: &Known<'_>) -> Option<Doubt> {
    let email = sender.email.trim().to_lowercase();
    if !sender.trusted
        && !known.domain_known
        // As written: some capitals pass for Latin ones, their small letters not.
        && let Some(from) = Domain::of(sender.email.trim())
        && !known.own.iter().any(|own| own.name() == from.name())
    {
        let alike = |domains: &[Domain]| {
            domains
                .iter()
                .find(|domain| from.reads_like(domain))
                .map(|domain| domain.name().to_string())
        };
        let found = alike(known.own)
            .map(|name| (name, true))
            .or_else(|| alike(known.imitable).map(|name| (name, false)));
        if let Some((known, own)) = found {
            return Some(Doubt::Lookalike { known, own });
        }
    }
    // Lists and forwarders break the check for harmless reasons.
    if sender.dmarc == Some(false) && !sender.list && !sender.forwarded {
        return Some(Doubt::Unconfirmed);
    }
    let namesake = *known.namesakes.first()?;
    // Anyone can have an address at a shared provider, so neither an
    // automated-looking one there nor the person's own domain says much.
    let from = registrable(&email);
    let shared = from
        .as_ref()
        // shortcut: "shared" is the account setup table, which misses most
        // ISPs, so a namesake under one ISP passes. List ISPs if it happens.
        .is_some_and(|from| mailrs_discover::listed_domains().any(|domain| domain == from));
    if sender.trusted
        || sender.list
        || is_role_name(sender.name)
        // GitHub, Google Drive and others send under a person's name.
        || is_automated(&email) && !shared
        || sender
            .first_seen
            .is_some_and(|first| sender.date.saturating_sub(first) >= WRITING_LONG)
    {
        return None;
    }
    // A colleague's other address is under the person's own domain, one they
    // write to, or the known one's.
    let own = Domain::of(&email)
        .is_some_and(|from| known.own.iter().any(|own| own.name() == from.name()));
    if !shared
        && (own
            || known.domain_written
            || known
                .namesakes
                .iter()
                .any(|namesake| registrable(namesake) == from))
    {
        return None;
    }
    Some(Doubt::KnownName {
        known: namesake.to_string(),
        first_message: known.whole_history.then(|| sender.first_seen.is_none()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: EpochMillis = 24 * 60 * 60 * 1000;

    fn domain(address: &str) -> Domain {
        Domain::of(address).expect("a domain")
    }

    fn sender(email: &str) -> Sender<'_> {
        Sender {
            email,
            name: "Rita Alves",
            date: 1_000 * DAY,
            trusted: false,
            dmarc: None,
            list: false,
            forwarded: false,
            first_seen: None,
        }
    }

    /// The judgment of a new address when `known` has been written to and
    /// has written back.
    fn against(sender: &Sender<'_>, known: &[&str], namesakes: &[&str]) -> Option<Doubt> {
        let imitable: Vec<Domain> = known.iter().map(|k| domain(k)).collect();
        let written = Domain::of(sender.email)
            .is_some_and(|from| imitable.iter().any(|d| d.name() == from.name()));
        judge(
            sender,
            &Known {
                imitable: &imitable,
                domain_known: written,
                domain_written: written,
                namesakes,
                ..Known::default()
            },
        )
    }

    fn lookalike(from: &str, known: &str) -> bool {
        matches!(
            against(&sender(from), &[known], &[]),
            Some(Doubt::Lookalike { .. })
        )
    }

    #[test]
    fn a_domain_that_reads_like_a_known_one_is_a_lookalike() {
        for (from, known) in [
            ("a@harb0rbooks.example", "b@harborbooks.example"),
            ("a@paypa1.com", "paypal.com"),
            ("a@rnicrosoft.com", "microsoft.com"),
            ("a@vvikipedia.org", "wikipedia.org"),
            // Cyrillic a, р and е, written out and as punycode.
            ("a@\u{0440}\u{0430}ypal.com", "paypal.com"),
            ("a@xn--80ak6aa92e.com", "apple.com"),
            ("a@mail.examp1e.co.uk", "example.co.uk"),
            // One edit, in a name of seven letters or more.
            ("a@harborbook.com", "harborbooks.com"),
            ("a@harborboosk.com", "harborbooks.com"),
            ("a@harborbocks.com", "harborbooks.com"),
        ] {
            assert!(lookalike(from, known), "{from} against {known}");
        }
    }

    #[test]
    fn other_domains_are_not_lookalikes() {
        for (from, known) in [
            ("a@harborbooks.example", "harborbooks.example"),
            ("a@shop.harborbooks.com", "harborbooks.com"),
            // The same name under another suffix.
            ("a@harborbooks.pt", "harborbooks.com"),
            ("a@harborbooks.co", "harborbooks.com"),
            // One edit, in a short name.
            ("a@ensom.com", "enson.com"),
            ("a@unrelated.com", "harborbooks.com"),
            ("a@localhost", "harborbooks.com"),
            ("nobody", "harborbooks.com"),
        ] {
            assert!(!lookalike(from, known), "{from} against {known}");
        }
    }

    #[test]
    fn a_known_domain_is_never_a_lookalike_of_another_known_one() {
        let known = ["paypal.com", "paypa1.com"];
        assert_eq!(against(&sender("a@paypa1.com"), &known, &[]), None);
    }

    #[test]
    fn the_letters_that_differ_are_marked() {
        for (from, known, marked) in [
            ("harb0rbooks.example", "harborbooks.example", "0"),
            ("rnicrosoft.com", "microsoft.com", "rn"),
            ("harborboosk.com", "harborbooks.com", "sk"),
            // Nothing added to mark: the letter before the gap.
            ("harborboks.com", "harborbooks.com", "o"),
            ("\u{0440}aypal.com", "paypal.com", "\u{0440}"),
        ] {
            assert_eq!(&from[differing(from, known)], marked, "{from}");
        }
    }

    #[test]
    fn a_failed_check_is_said_but_not_of_lists_or_forwards() {
        let failed = |list, forwarded, trusted| {
            judge(
                &Sender {
                    dmarc: Some(false),
                    list,
                    forwarded,
                    trusted,
                    ..sender("a@bank.example")
                },
                &Known::default(),
            )
        };
        assert_eq!(failed(false, false, false), Some(Doubt::Unconfirmed));
        // A known or own address can be forged too.
        assert_eq!(failed(false, false, true), Some(Doubt::Unconfirmed));
        assert_eq!(failed(true, false, false), None);
        assert_eq!(failed(false, true, false), None);
        assert_eq!(judge(&sender("a@bank.example"), &Known::default()), None);
    }

    #[test]
    fn a_known_name_at_another_address_is_said() {
        let judged = |email: &str, namesake: &str, first_seen: Option<EpochMillis>| {
            judge(
                &Sender {
                    first_seen,
                    ..sender(email)
                },
                &Known {
                    namesakes: &[namesake],
                    whole_history: true,
                    ..Known::default()
                },
            )
        };
        let known = "rita@example.org";
        let other = "rita.office@mailbox.org";
        assert_eq!(
            judged(other, known, None),
            Some(Doubt::KnownName {
                known: known.into(),
                first_message: Some(true)
            })
        );
        assert_eq!(
            judged(other, known, Some(971 * DAY)),
            Some(Doubt::KnownName {
                known: known.into(),
                first_message: Some(false)
            })
        );
        assert_eq!(judged(other, known, Some(970 * DAY)), None);
        // A colleague's second address at the same company.
        assert_eq!(judged("r.alves@example.org", known, None), None);
        // Anyone can have an address at a shared provider.
        assert!(judged("rita2@gmail.com", "rita@gmail.com", None).is_some());
        assert_eq!(judged("noreply@drive.example", known, None), None);
    }

    /// The name rule's answer to `email` under `name`, a namesake of which
    /// writes from `rita@example.org`.
    fn namesake_of(email: &str, name: &str, own: &[&str]) -> Option<Doubt> {
        let own: Vec<Domain> = own.iter().map(|a| domain(a)).collect();
        judge(
            &Sender {
                name,
                ..sender(email)
            },
            &Known {
                own: &own,
                namesakes: &["rita@example.org"],
                ..Known::default()
            },
        )
    }

    #[test]
    fn an_automated_address_anyone_can_make_is_still_asked_about() {
        assert!(namesake_of("rita.noreply@gmail.com", "Rita Alves", &[]).is_some());
        assert_eq!(
            namesake_of("noreply@drive.example", "Rita Alves", &[]),
            None
        );
    }

    #[test]
    fn a_role_is_not_a_person() {
        for name in [
            "Customer Support",
            "Support Team",
            "Help Desk",
            "Billing Department",
            "Equipa Fernwood",
            "Atención al cliente, Soporte",
        ] {
            assert_eq!(namesake_of("x@other.example", name, &[]), None, "{name}");
        }
        // Surnames that are also words.
        for name in ["Maria Sales", "Tom Help", "Rita Alves"] {
            assert!(
                namesake_of("x@other.example", name, &[]).is_some(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_colleague_on_the_persons_own_domain_is_not_asked_about() {
        let own = ["dana@fernwood.example", "dana@gmail.com"];
        assert_eq!(
            namesake_of("rita@fernwood.example", "Rita Alves", &own),
            None
        );
        assert!(namesake_of("rita.a@gmail.com", "Rita Alves", &own).is_some());
    }

    #[test]
    fn without_all_the_mail_no_first_message_is_claimed() {
        assert_eq!(
            namesake_of("x@other.example", "Rita Alves", &[]),
            Some(Doubt::KnownName {
                known: "rita@example.org".into(),
                first_message: None
            })
        );
    }

    #[test]
    fn a_trusted_sender_or_a_list_is_not_asked_about_their_name() {
        for (trusted, list) in [(true, false), (false, true)] {
            let sender = Sender {
                trusted,
                list,
                ..sender("rita@other.example")
            };
            assert_eq!(against(&sender, &[], &["rita@example.org"]), None);
        }
    }

    #[test]
    fn a_trusted_sender_is_not_a_lookalike() {
        let sender = Sender {
            trusted: true,
            ..sender("a@harb0rbooks.example")
        };
        assert_eq!(against(&sender, &["harborbooks.example"], &[]), None);
    }

    #[test]
    fn the_first_rule_that_holds_gives_the_one_warning() {
        let sender = Sender {
            dmarc: Some(false),
            ..sender("a@harb0rbooks.example")
        };
        assert_eq!(
            against(
                &sender,
                &["harborbooks.example"],
                &["b@harborbooks.example"]
            ),
            Some(Doubt::Lookalike {
                known: "harborbooks.example".into(),
                own: false
            })
        );
    }

    #[test]
    fn an_imitation_of_an_own_domain_says_it_is_own() {
        let own = [domain("dana@harborbooks.example")];
        assert_eq!(
            judge(
                &sender("dana@harb0rbooks.example"),
                &Known {
                    own: &own,
                    ..Known::default()
                }
            ),
            Some(Doubt::Lookalike {
                known: "harborbooks.example".into(),
                own: true
            })
        );
    }

    #[test]
    fn a_domain_only_written_to_is_neither_imitated_nor_an_imitation() {
        // Written to by mistake: the real domain is not its lookalike.
        let typo = Known {
            domain_known: false,
            ..Known::default()
        };
        assert_eq!(judge(&sender("a@harborbooks.example"), &typo), None);
    }

    #[test]
    fn a_namesake_at_a_company_the_person_writes_to_is_not_said() {
        let at = |email: &str| {
            judge(
                &sender(email),
                &Known {
                    domain_known: true,
                    domain_written: true,
                    namesakes: &["rita@example.org"],
                    ..Known::default()
                },
            )
        };
        assert_eq!(at("rita@harborbooks.example"), None);
        assert!(at("rita@gmail.com").is_some());
    }
}
