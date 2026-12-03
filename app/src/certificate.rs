//! The words of the certificate review: what the person reads before
//! accepting one certificate from one server.

use mailrs_domain::translate::{fill, gettext};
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
    let mut rows = vec![(gettext("Server"), server, false)];
    let mut why = match &issue.reason {
        Reason::UnknownIssuer => gettext(
            "No authority your computer trusts issued it, or the server signed it itself.",
        ),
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
    Review {
        heading,
        body,
        rows,
    }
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
