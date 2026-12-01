//! Which mail is worth reading for bookings, decided from what the store
//! already holds: the sender, the subject and the attachment names. No
//! body, no network, no model. A false hit costs one body read; a miss
//! costs a card, so the lists lean toward hits.

use crate::mailbox::Role;

/// Airlines, hotel chains, booking sites, large shops and carriers, one
/// registrable domain a line, sorted.
static SENDERS: &str = include_str!("senders.txt");
/// Subject phrases in English, Portuguese, Spanish, French, German and
/// Italian, folded: lower case, no accents, words split on anything else.
/// The last word of a phrase may be the start of a longer word.
static SUBJECTS: &str = include_str!("subjects.txt");

/// What `likely` reads of a message.
pub struct Meta<'a> {
    pub from: &'a str,
    pub subject: &'a str,
    /// The account's own addresses.
    pub own: &'a [String],
    /// The roles of the mailboxes the message sits in.
    pub roles: &'a [Role],
}

/// The registrable domain of an address, or of a bare host.
pub fn registrable(address: &str) -> Option<String> {
    let host = address.rsplit_once('@').map_or(address, |(_, host)| host);
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    psl::domain_str(&host).map(str::to_string)
}

/// Lower case, accents dropped, anything that is not a letter or a digit
/// a single space, with a space at each end so a phrase matches whole words.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push(' ');
    for c in text.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        };
        if plain == 'ß' {
            out.push_str("ss");
        } else if plain.is_alphanumeric() {
            out.push(plain);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

pub(crate) fn subject_hit(subject: &str) -> bool {
    let folded = fold(subject);
    // A phrase starts at a word and may end inside one, so "booking
    // confirm" hears "confirmation" and "confirmed".
    SUBJECTS
        .lines()
        .filter(|line| !line.is_empty())
        .any(|phrase| folded.contains(&format!(" {phrase}")))
        || super::account::cue_hit(&folded)
}

fn attachment_hit(name: &str) -> bool {
    let name = name.to_lowercase();
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    match extension {
        "pkpass" | "ics" | "ical" => true,
        "pdf" => ["boarding", "e-ticket", "eticket", "itinerary"]
            .iter()
            .any(|word| name.contains(word)),
        _ => false,
    }
}

/// Whether a file name is a boarding pass or a ticket a mail carries: a
/// `.pkpass`, or a PDF named for one.
pub fn is_boarding_file(name: &str) -> bool {
    let name = name.to_lowercase();
    name.ends_with(".pkpass")
        || (name.ends_with(".pdf")
            && ["boarding", "e-ticket", "eticket", "itinerary"]
                .iter()
                .any(|word| name.contains(word)))
}

/// Whether a message may hold a booking or account mail worth reading.
pub fn likely(meta: &Meta<'_>, attachments: &[&str]) -> bool {
    let excluded = [Role::Junk, Role::Trash, Role::Sent, Role::Drafts];
    if meta.roles.iter().any(|role| excluded.contains(role)) {
        return false;
    }
    if meta
        .own
        .iter()
        .any(|own| own.eq_ignore_ascii_case(meta.from))
    {
        return false;
    }
    registrable(meta.from).is_some_and(|domain| SENDERS.lines().any(|line| line == domain))
        || subject_hit(meta.subject)
        || attachments.iter().any(|name| attachment_hit(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta<'a>(from: &'a str, subject: &'a str) -> Meta<'a> {
        Meta {
            from,
            subject,
            own: &[],
            roles: &[Role::Inbox],
        }
    }

    #[test]
    fn the_sender_list_is_sorted_and_free_of_blanks() {
        let lines: Vec<&str> = SENDERS.lines().collect();
        assert!(lines.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        assert!(
            lines
                .iter()
                .all(|l| !l.is_empty() && l.contains('.') && *l == l.to_lowercase())
        );
    }

    #[test]
    fn every_subject_phrase_is_folded() {
        for phrase in SUBJECTS.lines() {
            assert_eq!(format!(" {phrase} "), fold(phrase), "{phrase}");
        }
    }

    #[test]
    fn bookings_and_orders_are_likely() {
        let hits = [
            ("noreply@mail.tap.pt", "Your trip"),
            ("hello@news.booking.com", "Newsletter"),
            ("a@b.example", "Booking confirmation #4821"),
            ("a@b.example", "A sua encomenda foi enviada"),
            ("a@b.example", "Cartão de embarque"),
            ("a@b.example", "Réservation confirmée"),
            ("a@b.example", "Ihre Buchungsbestätigung"),
            ("a@b.example", "Your verification code"),
            ("a@b.example", "Security alert: new sign-in on Linux"),
            ("a@b.example", "Out for delivery today"),
        ];
        for (from, subject) in hits {
            assert!(likely(&meta(from, subject), &[]), "{from} / {subject}");
        }
        assert!(likely(&meta("a@b.example", "Hi"), &["pass.pkpass"]));
        assert!(likely(&meta("a@b.example", "Hi"), &["Boarding-Pass.PDF"]));
    }

    #[test]
    fn ordinary_mail_is_not_likely() {
        let misses = [
            ("friend@gmail.com", "Dinner on Friday?"),
            ("news@substack.example", "This week in syntax and taxonomy"),
            ("boss@work.example", "Notes from the review"),
            ("mum@example.org", "Photos from the weekend"),
            (
                "list@dev.example",
                "[rust-lang] RFC discussion: tickets and logins",
            ),
        ];
        for (from, subject) in misses {
            assert!(
                !likely(&meta(from, subject), &["photo.jpg", "notes.pdf"]),
                "{from} / {subject}"
            );
        }
    }

    #[test]
    fn junk_sent_and_own_mail_are_excluded_first() {
        let mut m = meta("noreply@tap.pt", "Booking confirmation");
        m.roles = &[Role::Junk];
        assert!(!likely(&m, &[]));
        m.roles = &[Role::Sent, Role::Inbox];
        assert!(!likely(&m, &[]));
        let own = vec!["Me@Example.org".to_string()];
        let mine = Meta {
            from: "me@example.org",
            subject: "Booking confirmation",
            own: &own,
            roles: &[],
        };
        assert!(!likely(&mine, &[]));
    }

    #[test]
    fn a_pass_file_is_a_pkpass_or_a_pdf_named_for_one() {
        assert!(is_boarding_file("TP1352.PKPASS"));
        assert!(is_boarding_file("Boarding-Pass.pdf"));
        assert!(is_boarding_file("your e-ticket.pdf"));
        assert!(!is_boarding_file("invoice.pdf"));
        assert!(!is_boarding_file("boarding.png"));
    }
}
