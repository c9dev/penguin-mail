//! Which sign-in the server offers, and the header values each one sends.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::{Credentials, EwsError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// `WWW-Authenticate: NTLM`.
    Ntlm,
    /// `Negotiate` carrying a raw NTLM token instead of Kerberos.
    NegotiateNtlm,
    /// `Basic`, over TLS only.
    Basic,
}

impl Scheme {
    pub(crate) fn header_name(self) -> &'static str {
        match self {
            Scheme::Ntlm => "NTLM",
            Scheme::NegotiateNtlm => "Negotiate",
            Scheme::Basic => "Basic",
        }
    }
}

fn scheme_of(value: &str) -> &str {
    value.split_whitespace().next().unwrap_or("")
}

/// NTLM first, then Negotiate, then Basic. Basic over `http://` is an error
/// that says so, because the password would travel unencrypted.
pub(crate) fn choose(offered: &[String], https: bool) -> Result<Scheme, EwsError> {
    let has = |name: &str| {
        offered
            .iter()
            .any(|v| scheme_of(v).eq_ignore_ascii_case(name))
    };
    if has("NTLM") {
        Ok(Scheme::Ntlm)
    } else if has("Negotiate") {
        Ok(Scheme::NegotiateNtlm)
    } else if has("Basic") {
        if https {
            Ok(Scheme::Basic)
        } else {
            Err(EwsError::InsecureBasic)
        }
    } else {
        Err(EwsError::BadAnswer(
            "the server offers no sign-in this client uses".into(),
        ))
    }
}

/// The token after the scheme name in the server's answer, decoded.
pub(crate) fn token_of(offered: &[String], scheme: Scheme) -> Option<Vec<u8>> {
    offered.iter().find_map(|v| {
        let mut words = v.split_whitespace();
        if !words.next()?.eq_ignore_ascii_case(scheme.header_name()) {
            return None;
        }
        STANDARD.decode(words.next()?).ok()
    })
}

pub(crate) fn authorization(scheme: Scheme, token: &[u8]) -> String {
    format!("{} {}", scheme.header_name(), STANDARD.encode(token))
}

pub(crate) fn basic(creds: &Credentials) -> String {
    authorization(
        Scheme::Basic,
        format!("{}:{}", creds.user_name, creds.password).as_bytes(),
    )
}
