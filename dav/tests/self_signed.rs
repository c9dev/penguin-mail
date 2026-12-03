//! A CalDAV server with a self-signed certificate: the request fails with
//! the certificate until the person accepts it, then reaches the server.

use std::sync::Arc;

use mailrs_dav::{DavApi, DavClient, DavError, Kind, Login};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

async fn serve() -> (u16, Vec<u8>) {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let der = made.cert.der().as_ref().to_vec();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![made.cert.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der())),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(tcp).await {
                    let _ = tls
                        .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    let _ = tls.shutdown().await;
                }
            });
        }
    });
    (port, der)
}

#[tokio::test]
async fn an_untrusted_certificate_fails_with_it_until_accepted() {
    let (port, der) = serve().await;
    let client = DavClient::new(
        &format!("https://localhost:{port}/"),
        Kind::Calendar,
        Login::new("me", "pw"),
    )
    .unwrap();

    let Err(DavError::Certificate(issue)) = client.homes().await else {
        panic!("expected the certificate to be refused");
    };
    assert_eq!(issue.der, der);

    mailrs_tls::add_pin(issue.pin());
    // Past the handshake the server answers 401.
    assert!(matches!(
        client.homes().await,
        Err(DavError::Unauthorized)
    ));
}
