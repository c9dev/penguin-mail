//! The words of the certificate review: what the person reads before
//! accepting one certificate from one server.

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountState};
use mailrs_tls::{CertIssue, Reason, grouped};

/// What the dialog shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub heading: String,
    pub body: String,
    /// Label, value and whether the value is a fingerprint, in reading
    /// order.
    pub rows: Vec<(String, String, bool)>,
}

/// The review of `issue`, with the dates as `date` writes them.
pub fn review(issue: &CertIssue, date: impl Fn(i64) -> String) -> Review {
    let server = format!("{}:{}", issue.host, issue.port);
    let details = issue.details();
    let changed = issue.pinned.is_some();
    let (heading, body) = if changed {
        (
            gettext("This Server’s Certificate Changed"),
            fill(
                &gettext(
                    "{server} shows a different certificate from the one you accepted. A server shows a new one when it renews its certificate. Someone between you and the server could also have put theirs in its place, and could then read your mail. Check the fingerprint with whoever runs the server before you accept it.",
                ),
                &[("server", &server)],
            ),
        )
    } else {
        (
            gettext("Review This Certificate"),
            fill(
                &gettext(
                    "{server} shows a certificate your computer does not trust. If it is not your server’s certificate, someone between you and the server could read your mail. Check the fingerprint with whoever runs the server before you accept it.",
                ),
                &[("server", &server)],
            ),
        )
    };
    // The body names the server; the rows read, in this order, why the
    // certificate was refused and which one it is, then what it says.
    let mut rows = Vec::new();
    let mut why = match &issue.reason {
        Reason::UnknownIssuer => {
            gettext("No authority your computer trusts issued it, or the server signed it itself.")
        }
        Reason::NotValidForName => fill(
            &gettext("It does not cover the name {host}."),
            &[("host", &issue.host)],
        ),
        Reason::Expired => gettext("It has expired."),
        Reason::NotYetValid => gettext("It is not valid yet."),
        Reason::Other(_) => gettext("Your computer refused it."),
    };
    // A certificate the system refused for its issuer may also name
    // another server; say so too.
    if let Some(details) = &details
        && issue.reason == Reason::UnknownIssuer
        && !details.covers(&issue.host)
    {
        why = format!(
            "{why} {}",
            fill(
                &gettext("It does not cover the name {host}."),
                &[("host", &issue.host)],
            )
        );
    }
    rows.push((gettext("Why it was refused"), why, false));
    if let Some(old) = &issue.pinned {
        rows.push((gettext("Fingerprint you accepted"), grouped(old), true));
        rows.push((
            gettext("Fingerprint now (SHA-256)"),
            grouped(&issue.fingerprint()),
            true,
        ));
    } else {
        rows.push((
            gettext("Fingerprint (SHA-256)"),
            grouped(&issue.fingerprint()),
            true,
        ));
    }
    if let Some(details) = &details {
        if !details.names.is_empty() {
            rows.push((gettext("Names it covers"), details.names.join(", "), false));
        }
        let issuer = if details.self_signed {
            fill(
                &gettext("{issuer} (the server signed it itself)"),
                &[("issuer", &details.issuer)],
            )
        } else {
            details.issuer.clone()
        };
        rows.push((gettext("Issued by"), issuer, false));
        rows.push((
            gettext("Valid"),
            fill(
                &gettext("{from} to {to}"),
                &[
                    ("from", &date(details.not_before)),
                    ("to", &date(details.not_after)),
                ],
            ),
            false,
        ));
    }
    Review {
        heading,
        body,
        rows,
    }
}

/// Whether any part of `account` waits for a certificate review.
pub fn waits(account: &Account) -> bool {
    account.state == AccountState::NeedsCertificate
        || mailrs_sync::certificate::waits_beside_mail(account.id)
}

/// The line under an account's name while it waits for a review.
pub fn waiting_line() -> String {
    gettext("Review the server’s certificate to keep syncing")
}

/// The text of the account's banner.
pub fn banner_title(address: &str) -> String {
    fill(
        &gettext("{address} needs you to review its server’s certificate."),
        &[("address", address)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(names: &[&str], host: &str, reason: Reason) -> CertIssue {
        let made = rcgen::generate_simple_self_signed(
            names.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
        )
        .unwrap();
        CertIssue {
            host: host.into(),
            port: 993,
            der: made.cert.der().as_ref().to_vec(),
            reason,
            pinned: None,
        }
    }

    fn value<'a>(shown: &'a Review, label: &str) -> Option<&'a str> {
        shown
            .rows
            .iter()
            .find(|(l, _, _)| l == label)
            .map(|(_, v, _)| v.as_str())
    }

    #[test]
    fn the_review_shows_the_server_the_names_the_issuer_and_the_fingerprint() {
        let found = issue(
            &["mail.mynet.test"],
            "mail.mynet.test",
            Reason::UnknownIssuer,
        );
        let shown = review(&found, |_| "1 Jan 2026".into());
        assert!(shown.body.starts_with("mail.mynet.test:993 shows"));
        assert_eq!(value(&shown, "Names it covers"), Some("mail.mynet.test"));
        assert!(
            value(&shown, "Issued by")
                .unwrap()
                .contains("signed it itself")
        );
        assert_eq!(value(&shown, "Valid"), Some("1 Jan 2026 to 1 Jan 2026"));
        assert_eq!(
            value(&shown, "Fingerprint (SHA-256)"),
            Some(grouped(&found.fingerprint()).as_str())
        );
        assert_eq!(shown.heading, "Review This Certificate");
    }

    #[test]
    fn a_name_mismatch_says_which_name_the_certificate_lacks() {
        let found = issue(
            &["mail.mynet.test"],
            "ex-server.mynet.local",
            Reason::UnknownIssuer,
        );
        let shown = review(&found, |_| String::new());
        assert!(
            value(&shown, "Why it was refused")
                .unwrap()
                .contains("ex-server.mynet.local")
        );
    }

    #[test]
    fn a_changed_certificate_shows_the_old_fingerprint_and_the_new() {
        let mut found = issue(
            &["mail.mynet.test"],
            "mail.mynet.test",
            Reason::UnknownIssuer,
        );
        found.pinned = Some([7; 32]);
        let shown = review(&found, |_| String::new());
        assert_eq!(shown.heading, "This Server’s Certificate Changed");
        assert_eq!(
            value(&shown, "Fingerprint you accepted"),
            Some(grouped(&[7; 32]).as_str())
        );
        assert!(value(&shown, "Fingerprint now (SHA-256)").is_some());
    }

    #[test]
    fn a_certificate_that_does_not_parse_still_shows_its_fingerprint() {
        let found = CertIssue {
            host: "h".into(),
            port: 1,
            der: vec![1, 2, 3],
            reason: Reason::Expired,
            pinned: None,
        };
        let shown = review(&found, |_| String::new());
        assert_eq!(value(&shown, "Why it was refused"), Some("It has expired."));
        assert!(value(&shown, "Fingerprint (SHA-256)").is_some());
    }
}
