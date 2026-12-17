//! What a message's own headers let the list say about its transport and
//! its sender, read from whole mails the way the sync reads them. The
//! `code-*` fixtures carry real Gmail, Microsoft and Fastmail
//! `Authentication-Results` shapes; the `security` ones add `Received`
//! lines, whose shapes are the ones those providers write.

use mailrs_domain::Provider;
use mailrs_domain::booking::Receiver;
use mailrs_domain::security::{Dkim, Level, Security, assess};

fn read(dir: &str, name: &str) -> (mailrs_domain::MessageBody, String) {
    let raw = std::fs::read(format!(
        "{}/tests/fixtures/{dir}/{name}.eml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|err| panic!("{name}: {err}"));
    let from = mailrs_mime::summary(&raw).from.expect("a sender").email;
    (mailrs_mime::read(&raw), from)
}

fn security(dir: &str, name: &str, provider: Provider, host: Option<&str>) -> Security {
    let (body, from) = read(dir, name);
    assess(&Receiver { provider, host }, &from, &body.provenance)
}

fn gmail(name: &str) -> Security {
    security("security", name, Provider::Gmail, None)
}

const ALL_PASS: Security = Security {
    tls: Some(true),
    dkim: Some(Dkim::Aligned),
    spf: Some(true),
    dmarc: Some(true),
};

#[test]
fn gmails_header_and_its_smtps_hop_give_every_check() {
    let found = gmail("gmail-external");
    assert_eq!(found, ALL_PASS);
    assert_eq!(found.level(), Some(Level::Full));
}

#[test]
fn a_gmail_to_gmail_mail_has_no_tls_answer_and_still_passes_the_rest() {
    let found = gmail("gmail-internal");
    assert_eq!(found.tls, None);
    assert_eq!(found.level(), Some(Level::Full));
}

#[test]
fn gmails_real_utf8smtps_hop_and_two_dkim_signers_read_as_aligned_tls() {
    // As an account of the owner's received it: two signatures, one the
    // sender's own subdomain, and a `dara` clause the parser leaves alone.
    assert_eq!(gmail("gmail-mailgun"), ALL_PASS);
}

#[test]
fn a_hop_the_sender_wrote_below_googles_does_not_make_the_mail_encrypted() {
    assert_eq!(gmail("gmail-forged-hop").tls, Some(false));
}

#[test]
fn microsofts_https_hop_says_nothing_and_the_smtp_hop_below_it_says_tls() {
    let found = security("security", "microsoft", Provider::Microsoft, None);
    assert_eq!(found, ALL_PASS);
}

#[test]
fn exchange_tells_about_the_senders_hop_only_at_its_front_door() {
    // The inner hops all say TLS; the front door says nothing, so TLS stays
    // unknown instead of borrowing the inner hops' answer.
    let found = security(
        "security",
        "microsoft-plain-front-door",
        Provider::Microsoft,
        None,
    );
    assert_eq!(found.tls, None);
    assert_eq!(found.level(), Some(Level::Full));
}

#[test]
fn an_imap_servers_own_plain_hop_is_not_encrypted_and_a_foreign_signer_is_not_aligned() {
    let found = security(
        "security",
        "postfix-plain",
        Provider::Imap,
        Some("imap.example.net"),
    );
    assert_eq!(found.tls, Some(false));
    assert_eq!(found.dkim, Some(Dkim::Other));
    assert_eq!(found.level(), Some(Level::Partial));
}

#[test]
fn a_header_and_a_hop_from_another_server_count_for_nothing() {
    let found = security(
        "security",
        "postfix-plain",
        Provider::Imap,
        Some("imap.other.org"),
    );
    assert_eq!(found, Security::default());
    assert_eq!(found.level(), None);
    let spoofed = security("bookings", "code-spoofed-server", Provider::Gmail, None);
    assert_eq!(spoofed, Security::default());
}

#[test]
fn failed_checks_the_server_reports_make_a_warning() {
    let found = gmail("failed");
    assert_eq!(found.dkim, Some(Dkim::Failed));
    assert_eq!((found.spf, found.dmarc), (Some(false), Some(false)));
    assert_eq!(found.level(), Some(Level::Warning));
}

#[test]
fn only_the_topmost_header_counts_so_a_pass_forged_below_it_does_not() {
    let found = security("bookings", "code-forged-below", Provider::Gmail, None);
    assert_eq!(found.dkim, None);
    assert_eq!((found.spf, found.dmarc), (Some(false), Some(false)));
    let microsoft = security(
        "bookings",
        "code-microsoft-forged-below",
        Provider::Microsoft,
        None,
    );
    assert_eq!(microsoft.dkim, None);
    assert_eq!(microsoft.level(), Some(Level::Warning));
}

#[test]
fn each_providers_real_header_gives_its_checks_on_its_own_account() {
    for (name, provider, host) in [
        ("code-signed", Provider::Gmail, None),
        ("code-microsoft", Provider::Microsoft, None),
        ("code-microsoft-keyless", Provider::Microsoft, None),
        ("code-fastmail", Provider::Jmap, Some("api.fastmail.com")),
    ] {
        let found = security("bookings", name, provider, host);
        assert_eq!(found.dkim, Some(Dkim::Aligned), "{name}");
        assert_eq!(found.spf, Some(true), "{name}");
        // Fastmail's header carries no DMARC verdict.
        assert_eq!(found.dmarc.is_some(), name != "code-fastmail", "{name}");
    }
}
