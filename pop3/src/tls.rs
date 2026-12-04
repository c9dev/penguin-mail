//! TLS for POP3: TLS 1.2 or 1.3 with the platform's roots and the host
//! name checked, or one certificate the person accepted, over TCP or over
//! a connection that just answered STLS.

use std::sync::Arc;

use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::Pop3Error;

pub(crate) async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    host: &str,
    port: u16,
    stream: S,
) -> Result<TlsStream<S>, Pop3Error> {
    let failed = |detail: String| Pop3Error::Tls {
        host: host.to_string(),
        detail,
    };
    let config = mailrs_tls::client_config(port).map_err(|err| failed(err.to_string()))?;
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| failed(format!("{host} is not a host name")))?;
    TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(|err| match mailrs_tls::issue_in(&err) {
            Some(issue) => Pop3Error::Certificate(issue),
            None => failed(err.to_string()),
        })
}
