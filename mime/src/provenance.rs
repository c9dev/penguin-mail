//! Where a message actually came from, read off its headers.
//!
//! The From line is whatever the sender typed. These three are not: the
//! domain that handed the message to the recipient's server, the domain
//! whose key signed it, and whether the last hop was encrypted. Gmail
//! shows the same three when you open the details of a message, and they
//! are what tells a real invoice from one that only looks like it came
//! from the same company.

use mailrs_domain::{Authentication, Hop, Provenance};

/// Reads the three lines the details panel shows from a message's
/// headers. `header` answers a header's first value, unfolded, or `None`.
/// Every one of the three is absent for plenty of real mail, and absent is
/// an answer.
pub fn provenance(header: impl Fn(&str) -> Option<String>) -> Provenance {
    let authentication = header("Authentication-Results").unwrap_or_default();
    Provenance {
        delivered_to: None,
        reply_to: None,
        mailed_by: mailed_by(header("Return-Path").as_deref(), &authentication),
        signed_by: signed_by(header("DKIM-Signature").as_deref(), &authentication),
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
        .filter(|clause| clause.trim_start().starts_with("dkim=pass"))
        .filter_map(|clause| {
            value_after(clause, "header.d=").or_else(|| {
                let signer = value_after(clause, "header.i=")?;
                signer
                    .rsplit_once('@')
                    .map(|(_, domain)| domain.to_string())
            })
        })
        .map(|domain| domain.trim_end_matches('.').to_ascii_lowercase())
        .collect();
    let verdict = |name: &str| {
        let clause = lead
            .into_iter()
            .chain(header.split(';').skip(1))
            .map(str::trim_start)
            .find_map(|clause| clause.strip_prefix(name))?;
        match clause.split_whitespace().next()? {
            "pass" => Some(true),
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
        dmarc: verdict("dmarc="),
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
    value_after(authentication, "smtp.mailfrom=").and_then(|from| domain_of(&from))
}

/// The domain whose key signed the message: the `d=` of its DKIM
/// signature, or the one the recipient's server says passed.
fn signed_by(dkim: Option<&str>, authentication: &str) -> Option<String> {
    // `dkim=pass header.d=example.com` is the checked answer, so it wins
    // over a signature header that may not have verified.
    if let Some(domain) = value_after(authentication, "header.d=") {
        return Some(domain.to_ascii_lowercase());
    }
    let tags = dkim?;
    tags.split(';')
        .map(str::trim)
        .find_map(|tag| tag.strip_prefix("d="))
        .map(|domain| domain.trim().to_ascii_lowercase())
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
    fn the_checked_dkim_domain_beats_the_signature_header() {
        let header = "v=1; a=rsa-sha256; c=relaxed/relaxed; d=forged.example; s=k1";
        // The signature claims one domain; the server says another passed.
        assert_eq!(
            signed_by(
                Some(header),
                "mx.google.com; dkim=pass header.d=real.example"
            ),
            Some("real.example".into())
        );
        // With nothing checked, the signature is all there is.
        assert_eq!(signed_by(Some(header), ""), Some("forged.example".into()));
        assert_eq!(signed_by(None, ""), None);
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
}
