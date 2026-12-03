//! TLS for ManageSieve: a plain connection, STARTTLS, then TLS 1.2 or 1.3
//! with the platform's roots and the host name checked, or one certificate
//! the person accepted. Nothing is sent in the clear but STARTTLS.

use std::sync::Arc;

use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::client::SieveError;

pub(crate) async fn handshake(
    host: &str,
    port: u16,
    tcp: TcpStream,
) -> Result<TlsStream<TcpStream>, SieveError> {
    let config =
        mailrs_tls::client_config(port).map_err(|err| SieveError::Tls(err.to_string()))?;
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| SieveError::Tls(format!("{host} is not a host name")))?;
    TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|err| match mailrs_tls::issue_in(&err) {
            Some(issue) => SieveError::Certificate(issue),
            None => SieveError::Tls(err.to_string()),
        })
}
