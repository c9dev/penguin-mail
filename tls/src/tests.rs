use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::*;

/// A platform verifier that refuses everything with one error.
#[derive(Debug)]
struct Refuses(CertificateError);

impl ServerCertVerifier for Refuses {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Err(rustls::Error::InvalidCertificate(self.0.clone()))
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ECDSA_NISTP256_SHA256]
    }
}

fn self_signed(names: &[&str]) -> (CertificateDer<'static>, Vec<u8>) {
    let made =
        rcgen::generate_simple_self_signed(names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
            .expect("a self-signed certificate");
    (made.cert.der().clone(), made.signing_key.serialize_der())
}

fn verify(
    port: u16,
    refusal: CertificateError,
    der: &CertificateDer<'_>,
) -> Result<(), rustls::Error> {
    let verifier = Pinned {
        port,
        shown: None,
        fallback: Arc::new(Refuses(refusal)),
    };
    verifier
        .verify_server_cert(
            der,
            &[],
            &ServerName::try_from("mail.example.test").unwrap(),
            &[],
            UnixTime::now(),
        )
        .map(|_| ())
}

#[test]
fn a_certificate_nobody_accepted_fails_with_it_and_the_reason() {
    let (der, _) = self_signed(&["mail.example.test"]);
    let err = verify(40101, CertificateError::UnknownIssuer, &der).unwrap_err();
    let issue = issue_in(&err).expect("the issue rides in the error");
    assert_eq!(issue.reason, Reason::UnknownIssuer);
    assert_eq!(issue.der, der.as_ref());
    assert_eq!(
        (issue.host.as_str(), issue.port),
        ("mail.example.test", 40101)
    );
    assert_eq!(issue.pinned, None);
}

#[test]
fn the_exact_certificate_accepted_for_the_server_passes() {
    let (der, _) = self_signed(&["mail.example.test"]);
    add_pin(Pin {
        host: "mail.example.test".into(),
        port: 40102,
        sha256: fingerprint(&der),
    });
    assert!(verify(40102, CertificateError::UnknownIssuer, &der).is_ok());
}

#[test]
fn a_pin_for_another_port_does_not_pass() {
    let (der, _) = self_signed(&["mail.example.test"]);
    add_pin(Pin {
        host: "mail.example.test".into(),
        port: 40103,
        sha256: fingerprint(&der),
    });
    assert!(verify(40104, CertificateError::UnknownIssuer, &der).is_err());
}

#[test]
fn another_certificate_on_a_pinned_server_fails_as_changed() {
    let (old, _) = self_signed(&["mail.example.test"]);
    let (new, _) = self_signed(&["mail.example.test"]);
    add_pin(Pin {
        host: "mail.example.test".into(),
        port: 40105,
        sha256: fingerprint(&old),
    });
    let err = verify(40105, CertificateError::UnknownIssuer, &new).unwrap_err();
    let issue = issue_in(&err).unwrap();
    assert_eq!(issue.pinned, Some(fingerprint(&old)));
    assert_eq!(issue.der, new.as_ref());
}

#[test]
fn each_refusal_gets_its_reason() {
    let (der, _) = self_signed(&["mail.example.test"]);
    let reason = |refusal| {
        issue_in(&verify(40106, refusal, &der).unwrap_err())
            .unwrap()
            .reason
            .clone()
    };
    assert_eq!(
        reason(CertificateError::NotValidForName),
        Reason::NotValidForName
    );
    assert_eq!(reason(CertificateError::Expired), Reason::Expired);
    assert_eq!(reason(CertificateError::NotValidYet), Reason::NotYetValid);
    assert!(matches!(
        reason(CertificateError::BadSignature),
        Reason::Other(_)
    ));
}

#[test]
fn the_error_text_names_the_fingerprint_and_never_the_certificate() {
    let (der, _) = self_signed(&["mail.example.test"]);
    let err = verify(40107, CertificateError::UnknownIssuer, &der).unwrap_err();
    let text = issue_in(&err).unwrap().to_string();
    assert!(text.contains(&to_hex(&fingerprint(&der))));
    assert!(text.len() < 300, "{text}");
}

#[test]
fn a_fingerprint_survives_its_hex_form_and_reads_in_fours() {
    let print = fingerprint(b"a certificate");
    assert_eq!(from_hex(&to_hex(&print)), Some(print));
    assert_eq!(from_hex("zz"), None);
    assert_eq!(from_hex(&"g".repeat(64)), None);
    let said = grouped(&print);
    assert_eq!(said.split(' ').count(), 16);
    assert!(said.split(' ').all(|group| group.len() == 4));
}

#[test]
fn the_details_hold_names_issuer_and_dates() {
    let (der, _) = self_signed(&["mail.example.test", "*.example.test"]);
    let issue = CertIssue {
        host: "mail.example.test".into(),
        port: 993,
        der: der.as_ref().to_vec(),
        reason: Reason::UnknownIssuer,
        pinned: None,
    };
    let details = issue.details().expect("the DER parses");
    assert!(details.names.contains(&"mail.example.test".to_string()));
    assert!(details.self_signed);
    assert!(details.not_before < details.not_after);
    assert!(details.covers("mail.example.test"));
    assert!(details.covers("imap.example.test"));
    assert!(!details.covers("a.b.example.test"));
    assert!(!details.covers("other.test"));
}

#[test]
fn garbage_has_no_details() {
    let issue = CertIssue {
        host: "h".into(),
        port: 1,
        der: vec![1, 2, 3],
        reason: Reason::Expired,
        pinned: None,
    };
    assert_eq!(issue.details(), None);
}

/// A TLS server on a free port that shows `cert` to one client and says hi.
async fn serve(cert: CertificateDer<'static>, key: Vec<u8>) -> u16 {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(tcp).await {
                    let _ = tls.write_all(b"hi").await;
                    let _ = tls.shutdown().await;
                }
            });
        }
    });
    port
}

async fn dial(port: u16) -> std::io::Result<String> {
    let config = client_config(port).unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", port)).await?;
    let mut tls = TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await?;
    let mut said = String::new();
    tls.read_to_string(&mut said).await.ok();
    Ok(said)
}

#[tokio::test]
async fn a_self_signed_server_is_refused_until_its_certificate_is_accepted() {
    let (cert, key) = self_signed(&["localhost"]);
    let port = serve(cert.clone(), key).await;

    let err = dial(port).await.unwrap_err();
    let issue = issue_in(&err).expect("the handshake error carries the issue");
    assert_eq!(issue.reason, Reason::UnknownIssuer);
    assert_eq!(issue.der, cert.as_ref());

    add_pin(issue.pin());
    assert_eq!(dial(port).await.unwrap(), "hi");
}

#[tokio::test]
async fn a_new_certificate_on_an_accepted_server_asks_again() {
    let (cert, key) = self_signed(&["localhost"]);
    let port = serve(cert.clone(), key).await;
    add_pin(Pin {
        host: "localhost".into(),
        port,
        sha256: fingerprint(&cert),
    });
    assert_eq!(dial(port).await.unwrap(), "hi");

    let (other, other_key) = self_signed(&["localhost"]);
    let again = serve(other.clone(), other_key).await;
    // The same name on the other server's port: pin that port to the old one.
    add_pin(Pin {
        host: "localhost".into(),
        port: again,
        sha256: fingerprint(&cert),
    });
    let issue = issue_in(&dial(again).await.unwrap_err()).unwrap();
    assert_eq!(issue.pinned, Some(fingerprint(&cert)));
    assert_eq!(issue.der, other.as_ref());
}
