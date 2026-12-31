//! Where a message actually came from, read off its headers.
//!
//! The From line is whatever the sender typed. These three are not: the
//! domain that handed the message to the recipient's server, the domain
//! whose key signed it, and whether the last hop was encrypted. Gmail
//! shows the same three when you open the details of a message, and they
//! are what tells a real invoice from one that only looks like it came
//! from the same company.

use std::borrow::Cow;

use mailrs_domain::{Authentication, Hop, Provenance};

/// Reads the three lines the details panel shows from a message's
/// headers. `header` answers a header's first value, unfolded, or `None`.
/// Every one of the three is absent for plenty of real mail, and absent is
/// an answer.
pub fn provenance(header: impl Fn(&str) -> Option<String>) -> Provenance {
    let authentication = header("Authentication-Results").unwrap_or_default();
    let any = |names: &[&str]| Some(names.iter().any(|name| header(name).is_some()));
    Provenance {
        list: any(&["List-Id", "List-Post", "List-Unsubscribe"]),
        forwarded: any(&["Resent-From", "X-Forwarded-For", "X-Forwarded-To"]),
        delivered_to: None,
        reply_to: None,
        mailed_by: mailed_by(header("Return-Path").as_deref(), &authentication),
        signed_by: signed_by(&authentication),
        encrypted: encrypted(header("Received").as_deref()),
        authentication: Some(authentication_of(&authentication)),
        hops: Vec::new(),
    }
}

/// How many `Received` lines are kept. Gmail writes a couple of its own
/// below the one that names `mx.google.com`, and Exchange many.
const HOPS: usize = 8;

/// The newest `Received` lines in wire order, which is topmost first.
pub fn hops(headers: &[(String, String)]) -> Vec<Hop> {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Received"))
        .take(HOPS)
        .filter_map(|(_, value)| {
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            let lower = value.to_ascii_lowercase();
            let by = lower.split(" by ").nth(1)?.split_whitespace().next()?;
            Some(Hop {
                by: by.trim_end_matches('.').to_string(),
                tls: encrypted(Some(&value)),
            })
        })
        .collect()
}

/// The server that wrote an `Authentication-Results` header and the
/// domains whose DKIM it says passed. A `dkim=fail` clause names no one,
/// and a domain only counts inside the clause that says `dkim=pass`: its
/// `header.d`, or the part after the `@` of its `header.i`, which is all
/// Gmail writes. The header opens with the authserv-id, except Microsoft's,
/// which opens with the first result and so has no server.
fn authentication_of(header: &str) -> Authentication {
    let written = header;
    let (header, trusted) = without_asides(header);
    let mut clauses = header.split(';');
    let first = clauses.next().unwrap_or_default();
    let token = first.split_whitespace().next().unwrap_or_default();
    let (server, lead) = match token.is_empty() || token.contains('=') {
        true => (None, Some(first)),
        false => (Some(token.to_ascii_lowercase()), None),
    };
    let dkim: Vec<String> = lead
        .into_iter()
        .chain(clauses)
        .filter(|clause| trusted && clause.trim_start().starts_with("dkim=pass"))
        .filter_map(|clause| {
            value_after(clause, "header.d=").or_else(|| {
                let signer = value_after(clause, "header.i=")?;
                signer
                    .rsplit_once('@')
                    .map(|(_, domain)| domain.to_string())
            })
        })
        .map(|domain| domain.trim_end_matches('.').to_ascii_lowercase())
        // Written in quotes, so blanked out.
        .filter(|domain| !domain.contains('_'))
        .collect();
    let verdict = |name: &str| {
        let clause = lead
            .into_iter()
            .chain(header.split(';').skip(1))
            .map(str::trim_start)
            .find_map(|clause| clause.strip_prefix(name))?;
        match clause.split_whitespace().next()? {
            "pass" => trusted.then_some(true),
            "fail" | "softfail" => Some(false),
            _ => None,
        }
    };
    let dkim_failed = dkim.is_empty() && verdict("dkim=") == Some(false);
    Authentication {
        server,
        dkim,
        dkim_failed,
        spf: verdict("spf="),
        // A failure counts wherever it stands: a sender gains nothing by
        // writing one, and much by hiding one.
        dmarc: match written
            .split(';')
            .any(|c| c.trim_start().starts_with("dmarc=fail"))
        {
            true => Some(false),
            false => verdict("dmarc="),
        },
    }
}

/// `header` with the insides of quotes and comments blanked out, and
/// whether that can be trusted. They hold what the sender picked, such as
/// the address `"x;dmarc=pass"@evil.example`, and say nothing of a check.
///
/// By the grammar a quote means nothing inside a comment, and a server that
/// copies a quoted address into one leaves no telling where it ends. Then,
/// and when a quote or comment stays open, the header comes back as
/// written, and only its failures count.
fn without_asides(header: &str) -> (Cow<'_, str>, bool) {
    if !header.contains(['"', '(']) {
        return (Cow::Borrowed(header), true);
    }
    let (mut quoted, mut escaped, mut comments) = (false, false, 0usize);
    let mut out = String::with_capacity(header.len());
    for c in header.chars() {
        let inside = quoted || comments > 0;
        match c {
            '"' if comments > 0 => return (Cow::Borrowed(header), false),
            _ if escaped => escaped = false,
            '\\' if inside => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => comments += 1,
            ')' if !quoted => comments = comments.saturating_sub(1),
            _ => {}
        }
        out.push(match inside || quoted || comments > 0 {
            true => '_',
            false => c,
        });
    }
    match quoted || comments > 0 {
        true => (Cow::Borrowed(header), false),
        false => (Cow::Owned(out), true),
    }
}

/// The domain that handed the message over. The envelope sender says it
/// outright; failing that, the domain SPF checked.
fn mailed_by(return_path: Option<&str>, authentication: &str) -> Option<String> {
    let envelope = return_path
        .map(|path| path.trim().trim_start_matches('<').trim_end_matches('>'))
        .filter(|path| !path.is_empty());
    if let Some(domain) = envelope.and_then(domain_of) {
        return Some(domain);
    }
    // `spf=pass ... smtp.mailfrom=bounce@example.com`
    let (authentication, trusted) = without_asides(authentication);
    value_after(&authentication, "smtp.mailfrom=")
        .filter(|_| trusted)
        .and_then(|from| domain_of(&from))
}

/// The domain whose key signed the message, as the recipient's server
/// says it checked: the first `dkim=pass` clause. The signature header is
/// the sender's own claim, so with no verdict there is no signer.
fn signed_by(authentication: &str) -> Option<String> {
    authentication_of(authentication).dkim.into_iter().next()
}

/// Whether the last hop used TLS. `Received` records how the server took
/// the message: ESMTPS and ESMTPSA are the TLS ones, and a parenthesized
/// `using TLSv1.3` says so outright.
fn encrypted(received: Option<&str>) -> Option<bool> {
    let received = received?;
    let lower = received.to_ascii_lowercase();
    if lower.contains("using tls") || lower.contains("version=tls") {
        return Some(true);
    }
    let with = lower
        .split_whitespace()
        .skip_while(|word| *word != "with")
        .nth(1)?;
    // `esmtps`, `esmtpsa`, and Google's and Microsoft's `smtps`. Plain
    // `smtp`, `esmtp` and `esmtpa` are not. Anything else (HTTPS, mapi,
    // LMTP: a server handing mail to itself) says nothing about TLS.
    let with = with.trim_start_matches("utf8");
    match with {
        w if w.starts_with("esmtps") || w.starts_with("smtps") => Some(true),
        "smtp" | "esmtp" | "esmtpa" => Some(false),
        _ => None,
    }
}

/// The part of an address after the `@`, lower case.
fn domain_of(address: &str) -> Option<String> {
    let (_, domain) = address.rsplit_once('@')?;
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    (!domain.is_empty() && domain.contains('.')).then_some(domain)
}

/// The word after `key` in a header, up to the next space or semicolon.
fn value_after(header: &str, key: &str) -> Option<String> {
    let at = header.find(key)? + key.len();
    let rest = &header[at..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ';')
        .unwrap_or(rest.len());
    let found = rest[..end].trim();
    (!found.is_empty()).then(|| found.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_dkim_pass_clause_names_a_signer() {
        let header = "mx.google.com;\n dkim=pass header.i=@tap.pt header.s=s1 header.d=tap.pt;\n \
                      dkim=fail header.d=other.example; spf=pass smtp.mailfrom=a@b.example";
        let auth = authentication_of(header);
        assert_eq!(auth.server.as_deref(), Some("mx.google.com"));
        assert_eq!(auth.dkim, ["tap.pt"]);
        let failed = authentication_of("mx.google.com; dkim=fail header.d=tap.pt");
        assert!(failed.dkim.is_empty());
        let nothing = authentication_of("");
        assert_eq!((nothing.server, nothing.dkim.len()), (None, 0));
    }

    #[test]
    fn gmails_header_names_its_signer_by_header_i() {
        let gmail = "mx.google.com; dkim=pass header.i=@example.com header.s=s1 header.b=AbCd; \
                     spf=pass (google.com: domain of x@example.com designates 1.2.3.4 as permitted \
                     sender) smtp.mailfrom=x@example.com; dmarc=pass (p=REJECT sp=REJECT dis=NONE) \
                     header.from=example.com";
        let auth = authentication_of(gmail);
        assert_eq!(
            (auth.server.as_deref(), auth.dkim),
            (Some("mx.google.com"), vec!["example.com".to_string()])
        );
    }

    #[test]
    fn microsofts_header_has_no_server_and_fastmails_names_messagingengine() {
        let microsoft = "spf=pass (sender IP is 1.2.3.4) smtp.mailfrom=example.com; dkim=pass \
                         (signature was verified) header.d=example.com;dmarc=pass action=none \
                         header.from=example.com;compauth=pass reason=100";
        let auth = authentication_of(microsoft);
        assert_eq!(
            (auth.server, auth.dkim),
            (None, vec!["example.com".to_string()])
        );
        let dkim_first = authentication_of("dkim=pass header.d=example.com; spf=pass");
        assert_eq!(
            (dkim_first.server, dkim_first.dkim),
            (None, vec!["example.com".to_string()])
        );
        let fastmail = "mx6.messagingengine.com; dkim=pass (2048-bit rsa key sha256) header.d=example.com \
                        header.i=@example.com header.b=Zm9v header.a=rsa-sha256 header.s=s1 x-bits=2048; \
                        spf=pass smtp.mailfrom=x@example.com";
        let auth = authentication_of(fastmail);
        assert_eq!(
            (auth.server.as_deref(), auth.dkim),
            (
                Some("mx6.messagingengine.com"),
                vec!["example.com".to_string()]
            )
        );
    }

    #[test]
    fn the_envelope_sender_names_who_mailed_it() {
        assert_eq!(
            mailed_by(Some("<cf-bounce@notify.cloudflare.com>"), ""),
            Some("notify.cloudflare.com".into())
        );
        // Angle brackets are optional, and the case does not matter.
        assert_eq!(
            mailed_by(Some("Bounce@Example.COM"), ""),
            Some("example.com".into())
        );
    }

    #[test]
    fn spf_names_who_mailed_it_when_there_is_no_envelope_sender() {
        let authentication = "mx.google.com; spf=pass (google.com: domain of \
                              bounce@mail.example.org designates 1.2.3.4) \
                              smtp.mailfrom=bounce@mail.example.org";
        assert_eq!(
            mailed_by(None, authentication),
            Some("mail.example.org".into())
        );
        // An empty envelope sender is a bounce, and says nothing.
        assert_eq!(mailed_by(Some("<>"), ""), None);
    }

    #[test]
    fn only_a_checked_dkim_pass_names_the_signer() {
        // The signature header says paypal.com; nobody checked it.
        assert_eq!(signed_by(""), None);
        for failed in [
            "mx.google.com; dkim=fail header.i=@paypal.com",
            "mx.google.com; dkim=fail header.d=paypal.com",
        ] {
            assert_eq!(signed_by(failed), None, "{failed}");
        }
        assert_eq!(
            signed_by("mx.google.com; dkim=pass header.d=real.example"),
            Some("real.example".into())
        );
    }

    #[test]
    fn a_forged_signature_header_with_no_verdict_shows_no_signer() {
        let p = provenance(|name| {
            (name == "DKIM-Signature").then(|| "v=1; d=paypal.com; s=k1".to_string())
        });
        assert_eq!(p.signed_by, None);
    }

    #[test]
    fn received_says_whether_the_last_hop_was_encrypted() {
        assert_eq!(
            encrypted(Some(
                "from mail.example.com by mx.google.com with ESMTPS id 4"
            )),
            Some(true)
        );
        assert_eq!(
            encrypted(Some("from a by b with ESMTPSA id 7 (version=TLS1_3)")),
            Some(true)
        );
        assert_eq!(
            encrypted(Some("from a by b with ESMTP id 9")),
            Some(false),
            "plain ESMTP is not TLS"
        );
        assert_eq!(
            encrypted(Some("by mx.example (Postfix) id 3 (using TLSv1.3)")),
            Some(true)
        );
        assert_eq!(encrypted(None), None);
        assert_eq!(
            encrypted(Some(
                "from a by b with HTTPS; Mon, 30 Nov 2026 12:00:04 +0000"
            )),
            None,
            "a protocol that is not mail transport says nothing"
        );
    }

    #[test]
    fn a_domain_needs_a_dot_and_something_before_it() {
        assert_eq!(domain_of("someone@example.com"), Some("example.com".into()));
        assert_eq!(domain_of("someone@localhost"), None);
        assert_eq!(domain_of("someone@"), None);
        assert_eq!(domain_of("nobody"), None);
        assert_eq!(domain_of("a@example.com."), Some("example.com".into()));
    }

    /// The local part of an address is the sender's to pick, quotes and
    /// semicolons included, and a server copies it into its own header.
    #[test]
    fn a_result_written_inside_an_address_says_nothing() {
        let read = authentication_of(
            "mx.example; spf=pass (domain of \"x;dkim=pass header.d=bank.example;dmarc=pass y\"@evil.example \
             says (so; dmarc=pass)) smtp.mailfrom=\"a;dmarc=pass\"@evil.example; dmarc=fail header.from=bank.example",
        );
        assert_eq!(read.server.as_deref(), Some("mx.example"));
        assert!(read.dkim.is_empty(), "{:?}", read.dkim);
        assert_eq!(read.spf, None);
        assert_eq!(read.dmarc, Some(false));
    }

    /// An odd quote or bracket must not hide what comes after it.
    #[test]
    fn a_failure_after_an_open_quote_still_counts_and_a_pass_does_not() {
        for lead in [
            "spf=pass smtp.mailfrom=a\"b@evil.example; dkim=none",
            "spf=pass smtp.helo=a(b",
        ] {
            let read = |verdict| {
                authentication_of(&format!(
                    "mx.example; {lead}; dmarc={verdict} header.from=b.example"
                ))
            };
            assert_eq!(read("fail").dmarc, Some(false), "{lead}");
            assert_eq!(read("pass").dmarc, None, "{lead}");
        }
        let stripped = r#"mx.example; spf=pass (domain of "a");dkim=pass header.d=b.example;dmarc=pass ("b"@evil.example ok) smtp.mailfrom=evil.example; dmarc=none"#;
        assert_eq!(authentication_of(stripped).dmarc, None);
        assert!(authentication_of(stripped).dkim.is_empty());
        // Read as the grammar has it, the quoted words here end the comment.
        for forged in [
            r#"mx.example; spf=pass (domain of "x);dkim=pass header.d=b.example;dmarc=pass \"y"@evil.example ok) smtp.mailfrom="x);dkim=pass \"y"@evil.example; dmarc=fail header.from=b.example"#,
            r#"mx.example; spf=pass smtp.mailfrom=";dmarc=pass x"y"@evil.example; dmarc=fail header.from=b.example"#,
            r#"mx.example; spf=pass smtp.mailfrom=a"b@evil.example; dmarc=fail header.from=b.example; dkim=pass header.i=x"y@evil.example"#,
        ] {
            let read = authentication_of(forged);
            assert_eq!(read.dmarc, Some(false), "{forged}");
            assert!(!read.dkim.contains(&"b.example".to_string()), "{forged}");
        }
        let gmail = "mx.google.com; dkim=pass header.i=@b.example header.s=s; spf=pass (google.com: domain of \
                     a@b.example designates 1.2.3.4 as permitted sender) smtp.mailfrom=a@b.example; \
                     dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=b.example";
        assert_eq!(authentication_of(gmail).dmarc, Some(true));
        assert_eq!(authentication_of(gmail).dkim, ["b.example"]);
    }

    #[test]
    fn a_domain_written_inside_an_address_signs_and_mails_nothing() {
        let signed =
            "mx.example; dkim=pass header.i=\"x header.d=bank.example y\"@evil.example header.s=s";
        assert_eq!(signed_by(signed).as_deref(), Some("evil.example"));
        let mailed = "mx.example; spf=pass (domain of \"x smtp.mailfrom=a@bank.example y\"@evil.example) smtp.mailfrom=z@evil.example";
        assert_eq!(mailed_by(None, mailed), None);
    }

    #[test]
    fn list_and_forwarding_headers_are_noted() {
        let read = |name: &'static str| {
            let read = provenance(move |asked| (asked == name).then(|| "<x@y.example>".into()));
            (read.list, read.forwarded)
        };
        assert_eq!(read("List-Id"), (Some(true), Some(false)));
        assert_eq!(read("List-Post"), (Some(true), Some(false)));
        assert_eq!(read("List-Unsubscribe"), (Some(true), Some(false)));
        assert_eq!(read("Resent-From"), (Some(false), Some(true)));
        assert_eq!(read("X-Forwarded-For"), (Some(false), Some(true)));
        assert_eq!(read("X-Forwarded-To"), (Some(false), Some(true)));
        assert_eq!(read("Subject"), (Some(false), Some(false)));
    }
}
