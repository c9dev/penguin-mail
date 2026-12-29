//! Accepting one server certificate the system does not trust.
//!
//! Every account connection builds its rustls config here. The platform
//! verifier decides first. When it refuses a certificate, the handshake
//! fails with a [`CertIssue`] that carries the certificate the server
//! showed and the reason, so the app can put the facts in front of the
//! person. A person who accepts pins that exact certificate (the SHA-256
//! of its DER) for that host and port. A pinned certificate passes with
//! the handshake signature checks still running. Any other certificate on
//! a pinned server fails again, with the pinned fingerprint attached.

#[cfg(target_os = "linux")]
pub mod sandbox;

use std::error::Error;
use std::fmt;
use std::sync::{Arc, RwLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, OtherError, SignatureScheme};
use sha2::{Digest, Sha256};
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::{FromDer, X509Certificate};

/// The SHA-256 of a certificate's DER.
pub type Fingerprint = [u8; 32];

/// One accepted certificate: the server it was seen on and its fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub host: String,
    pub port: u16,
    pub sha256: Fingerprint,
}

/// Every pin of every account. A connection looks its host and port up
/// here, so no call site has to carry the pins of its account. A server
/// reached by two accounts shares the pins of both.
// shortcut: pins are not tied to an account in memory, so a pin of one
// account passes for another account on the same host and port. Same
// server, same exact certificate; tie it to the account if that changes.
static PINS: RwLock<Vec<Pin>> = RwLock::new(Vec::new());

/// Replaces every pin, as the app does at start and after an account goes.
pub fn set_pins(pins: Vec<Pin>) {
    *PINS.write().unwrap_or_else(|e| e.into_inner()) = pins;
}

/// Adds `pin` unless it is there already.
pub fn add_pin(pin: Pin) {
    let mut pins = PINS.write().unwrap_or_else(|e| e.into_inner());
    if !pins.contains(&pin) {
        pins.push(pin);
    }
}

fn pinned_for(host: &str, port: u16) -> Vec<Fingerprint> {
    let pins = PINS.read().unwrap_or_else(|e| e.into_inner());
    pins.iter()
        .filter(|pin| pin.port == port && pin.host.eq_ignore_ascii_case(host))
        .map(|pin| pin.sha256)
        .collect()
}

/// The fingerprint of a certificate's DER.
pub fn fingerprint(der: &[u8]) -> Fingerprint {
    Sha256::digest(der).into()
}

/// A fingerprint as 64 lowercase hex digits, the form the store keeps.
pub fn to_hex(sha256: &Fingerprint) -> String {
    sha256.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The fingerprint from [`to_hex`], or `None` if the text is not one.
pub fn from_hex(text: &str) -> Option<Fingerprint> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// A fingerprint in groups of four uppercase digits, to read aloud.
pub fn grouped(sha256: &Fingerprint) -> String {
    let hex = to_hex(sha256).to_uppercase();
    hex.as_bytes()
        .chunks(4)
        .map(|group| std::str::from_utf8(group).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why the system refused a certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// No trusted authority issued it, which includes a self-signed one.
    UnknownIssuer,
    /// It does not cover the name the client asked for.
    NotValidForName,
    Expired,
    NotYetValid,
    /// Any other refusal, in rustls's words.
    Other(String),
}

/// A certificate the system refused, with what the person needs to decide.
/// It is the error of a failed handshake; [`issue_in`] finds it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertIssue {
    pub host: String,
    pub port: u16,
    /// The certificate the server showed, in DER.
    pub der: Vec<u8>,
    pub reason: Reason,
    /// The fingerprint accepted for this server before, when the server
    /// now shows another certificate.
    pub pinned: Option<Fingerprint>,
}

impl fmt::Display for CertIssue {
    // Never the certificate: the fingerprint says which one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match &self.reason {
            Reason::UnknownIssuer => "no trusted authority issued it".to_string(),
            Reason::NotValidForName => "it does not cover the server's name".into(),
            Reason::Expired => "it has expired".into(),
            Reason::NotYetValid => "it is not valid yet".into(),
            Reason::Other(text) => text.clone(),
        };
        write!(
            f,
            "the certificate of {}:{} (SHA-256 {}) is not trusted: {what}",
            self.host,
            self.port,
            to_hex(&self.fingerprint())
        )?;
        if self.pinned.is_some() {
            write!(f, "; it changed since it was accepted")?;
        }
        Ok(())
    }
}

impl Error for CertIssue {}

impl CertIssue {
    pub fn fingerprint(&self) -> Fingerprint {
        fingerprint(&self.der)
    }

    /// The pin that accepts this certificate.
    pub fn pin(&self) -> Pin {
        Pin {
            host: self.host.clone(),
            port: self.port,
            sha256: self.fingerprint(),
        }
    }

    /// Whether the certificate names the server that showed it. One that
    /// does not is most often a web host's own.
    pub fn is_for_its_host(&self) -> bool {
        self.details().is_some_and(|d| d.covers(&self.host))
    }

    /// The names, issuer and dates in the certificate, or `None` if its
    /// DER does not parse.
    pub fn details(&self) -> Option<Details> {
        let (_, cert) = X509Certificate::from_der(&self.der).ok()?;
        let mut names = Vec::new();
        if let Ok(Some(san)) = cert.subject_alternative_name() {
            for name in &san.value.general_names {
                match name {
                    GeneralName::DNSName(dns) => names.push((*dns).to_string()),
                    GeneralName::IPAddress(raw) => {
                        if let Some(ip) = ip_text(raw) {
                            names.push(ip);
                        }
                    }
                    _ => {}
                }
            }
        }
        // A certificate without alternative names is matched by its common
        // name by nothing current, so it is shown only as the subject.
        let subject = cert.subject().to_string();
        let issuer = cert.issuer().to_string();
        Some(Details {
            names,
            self_signed: subject == issuer,
            subject,
            issuer,
            not_before: cert.validity().not_before.timestamp(),
            not_after: cert.validity().not_after.timestamp(),
        })
    }
}

fn ip_text(raw: &[u8]) -> Option<String> {
    match raw.len() {
        4 => Some(std::net::Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]).to_string()),
        16 => Some(std::net::Ipv6Addr::from(<[u8; 16]>::try_from(raw).ok()?).to_string()),
        _ => None,
    }
}

/// What a certificate says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    /// The DNS names and addresses it covers.
    pub names: Vec<String>,
    pub subject: String,
    pub issuer: String,
    pub self_signed: bool,
    /// Seconds since the Unix epoch.
    pub not_before: i64,
    pub not_after: i64,
}

impl Details {
    /// Whether one of the names covers `host`, with a `*.` wildcard
    /// standing for exactly one label.
    pub fn covers(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.names.iter().any(|name| {
            let name = name.to_ascii_lowercase();
            match name.strip_prefix("*.") {
                Some(rest) => host
                    .split_once('.')
                    .is_some_and(|(label, tail)| !label.is_empty() && tail == rest),
                None => name == host,
            }
        })
    }
}

/// The certificate issue inside a failed handshake or request, found
/// through the error's causes and the I/O error tokio-rustls wraps rustls's
/// error in.
pub fn issue_in(err: &(dyn Error + 'static)) -> Option<Arc<CertIssue>> {
    let mut at: Option<&(dyn Error + 'static)> = Some(err);
    while let Some(err) = at {
        if let Some(rustls::Error::InvalidCertificate(CertificateError::Other(other))) =
            err.downcast_ref::<rustls::Error>()
            && let Some(issue) = other.0.downcast_ref::<CertIssue>()
        {
            return Some(Arc::new(issue.clone()));
        }
        if let Some(inner) = err
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            && let Some(found) = issue_in(inner)
        {
            return Some(found);
        }
        at = err.source();
    }
    None
}

/// The platform verifier plus the pins for the host and port reached.
struct Pinned {
    port: u16,
    /// One more certificate to take, whoever accepted it or not.
    shown: Option<Fingerprint>,
    fallback: Arc<dyn ServerCertVerifier>,
}

impl fmt::Debug for Pinned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pinned").finish_non_exhaustive()
    }
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let host = server_name.to_str().into_owned();
        let pinned = pinned_for(&host, self.port);
        let seen = fingerprint(end_entity);
        if pinned.contains(&seen) || self.shown == Some(seen) {
            return Ok(ServerCertVerified::assertion());
        }
        let refused = match self.fallback.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Err(rustls::Error::InvalidCertificate(why)) => why,
            other => return other,
        };
        let reason = match refused {
            CertificateError::UnknownIssuer => Reason::UnknownIssuer,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                Reason::NotValidForName
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => Reason::Expired,
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                Reason::NotYetValid
            }
            other => Reason::Other(format!("{other:?}")),
        };
        let issue = CertIssue {
            host,
            port: self.port,
            der: end_entity.as_ref().to_vec(),
            reason,
            pinned: pinned.first().copied(),
        };
        Err(rustls::Error::InvalidCertificate(CertificateError::Other(
            OtherError(Arc::new(issue)),
        )))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.fallback.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.fallback.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.fallback.supported_verify_schemes()
    }
}

/// TLS 1.2 and 1.3 for a connection to `port` on any host: the platform's
/// roots and the host name, or an accepted pin.
pub fn client_config(port: u16) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let fallback = Arc::new(rustls_platform_verifier::Verifier::new(provider.clone())?);
    with_fallback(provider, port, None, fallback)
}

/// [`client_config`] that also takes the certificate in `issue`, which
/// nobody accepted. It is for asking a server what it is and nothing more:
/// no password, token or address of the person may go over it.
pub fn client_config_to_ask(issue: &CertIssue) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let fallback = Arc::new(rustls_platform_verifier::Verifier::new(provider.clone())?);
    with_fallback(provider, issue.port, Some(issue.fingerprint()), fallback)
}

pub(crate) fn with_fallback(
    provider: Arc<rustls::crypto::CryptoProvider>,
    port: u16,
    shown: Option<Fingerprint>,
    fallback: Arc<dyn ServerCertVerifier>,
) -> Result<ClientConfig, rustls::Error> {
    Ok(ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::DEFAULT_VERSIONS)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned {
            port,
            shown,
            fallback,
        }))
        .with_no_client_auth())
}

#[cfg(test)]
mod tests;
