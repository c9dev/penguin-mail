//! One kept-alive HTTP/1.1 connection to the server, signed in. NTLM
//! authenticates a connection, not a request, so a pooled client cannot be
//! trusted to keep it: each account owns its connection and nothing else
//! uses it.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::client::conn::http1::SendRequest;
use hyper::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HOST, WWW_AUTHENTICATE};
use hyper::{HeaderMap, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use url::Url;

use crate::auth::{self, Scheme};
use crate::{Credentials, EwsError, ntlm};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// A call fails when the upload of its body, or the answer's next frame,
/// makes no progress for this long. A slow line that keeps moving is not
/// cut off, however long the whole call takes.
const IDLE_LIMIT: Duration = Duration::from_secs(60);
/// The wait between the end of the upload and the first byte of the
/// answer, while the server works on the request.
const ANSWER_WAIT: Duration = Duration::from_secs(120);
/// The size of the pieces a request body goes out in. hyper asks for the
/// next piece once the socket took the last, so each ask shows progress.
const CHUNK: usize = 64 * 1024;
/// A mailbox item as MIME in base64 inside SOAP; larger answers are refused.
const MAX_ANSWER: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub url: String,
}

impl Endpoint {
    /// A bare host or `host:port` becomes `https://host/EWS/Exchange.asmx`,
    /// and a URL without a path gets `/EWS/Exchange.asmx`. `http://` is
    /// refused unless the host is `localhost` or `127.0.0.1`.
    pub fn from_input(input: &str) -> Result<Endpoint, EwsError> {
        let bad = || EwsError::BadUrl(input.trim().to_owned());
        let text = input.trim();
        if text.is_empty() {
            return Err(bad());
        }
        let with_scheme = if text.contains("://") {
            text.to_owned()
        } else {
            format!("https://{text}")
        };
        let mut url = Url::parse(&with_scheme).map_err(|_| bad())?;
        let host = url.host_str().ok_or_else(bad)?.to_owned();
        if !url.username().is_empty() || url.password().is_some() {
            return Err(bad());
        }
        match url.scheme() {
            "https" => {}
            "http" if host == "localhost" || host == "127.0.0.1" => {}
            _ => return Err(bad()),
        }
        if url.path() == "/" || url.path().is_empty() {
            url.set_path("/EWS/Exchange.asmx");
        }
        url.set_fragment(None);
        Ok(Endpoint { url: url.into() })
    }

    fn parsed(&self) -> Result<Url, EwsError> {
        Url::parse(&self.url).map_err(|_| EwsError::BadUrl(self.url.clone()))
    }

    pub fn is_https(&self) -> bool {
        self.url.starts_with("https://")
    }

    /// The host without a port, and the port with the scheme's default.
    pub fn host_port(&self) -> Result<(String, u16), EwsError> {
        let url = self.parsed()?;
        let host = url
            .host_str()
            .ok_or_else(|| EwsError::BadUrl(self.url.clone()))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| EwsError::BadUrl(self.url.clone()))?;
        Ok((host.to_owned(), port))
    }
}

trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

type Sender = SendRequest<Upload>;

/// How far the server has taken a request's body.
struct Progress {
    /// When hyper last asked for a piece.
    last: Instant,
    /// Whether the whole body has been handed to hyper.
    done: bool,
}

/// A request body that goes out in pieces and notes when each is asked for.
struct Upload {
    data: Bytes,
    progress: Arc<Mutex<Progress>>,
}

impl Body for Upload {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let this = self.get_mut();
        if this.data.is_empty() {
            return Poll::Ready(None);
        }
        let piece = this.data.split_to(this.data.len().min(CHUNK));
        let mut progress = this
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        progress.last = Instant::now();
        progress.done = this.data.is_empty();
        Poll::Ready(Some(Ok(Frame::data(piece))))
    }

    fn is_end_stream(&self) -> bool {
        self.data.is_empty()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.data.len() as u64)
    }
}

/// Waits for `answer` while the request's `progress` shows the upload
/// moving, or, once the body is out, for the server to begin its answer.
/// `None` when either wait runs out.
async fn watching<T>(answer: impl Future<Output = T>, progress: &Mutex<Progress>) -> Option<T> {
    let due = || {
        let progress = progress.lock().unwrap_or_else(PoisonError::into_inner);
        progress.last
            + if progress.done {
                ANSWER_WAIT
            } else {
                IDLE_LIMIT
            }
    };
    tokio::pin!(answer);
    loop {
        tokio::select! {
            out = &mut answer => return Some(out),
            () = tokio::time::sleep_until(due()) => {
                if Instant::now() >= due() {
                    return None;
                }
            }
        }
    }
}

pub struct Connection {
    endpoint: Endpoint,
    creds: Credentials,
    sender: Sender,
    scheme: Scheme,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("endpoint", &self.endpoint)
            .field("scheme", &self.scheme)
            .finish_non_exhaustive()
    }
}

/// How a call failed: before the server could have acted on it (a dead
/// connection, a 401), where one sign-in and one retry is safe, or not.
enum Attempt {
    Retry(EwsError),
    Fail(EwsError),
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

fn network(err: impl std::fmt::Display) -> EwsError {
    EwsError::Network(err.to_string())
}

/// Opens the transport: TCP, then TLS for `https://`. The peer certificate's
/// DER comes back for the channel binding.
async fn open(endpoint: &Endpoint) -> Result<(Sender, Option<Vec<u8>>), EwsError> {
    let (host, port) = endpoint.host_port()?;
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| EwsError::Network("the server did not answer in time".into()))?
        .map_err(network)?;
    let _ = tcp.set_nodelay(true);
    let (io, cert): (Box<dyn Io>, Option<Vec<u8>>) = if endpoint.is_https() {
        let config = mailrs_tls::client_config(port).map_err(|e| EwsError::Tls(e.to_string()))?;
        let name = ServerName::try_from(host.clone()).map_err(|_| EwsError::BadUrl(host))?;
        let tls = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(|e| match mailrs_tls::issue_in(&e) {
                Some(issue) => EwsError::Certificate(issue),
                None => EwsError::Tls(e.to_string()),
            })?;
        let cert = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|chain| chain.first())
            .map(|c| c.as_ref().to_vec());
        (Box::new(tls), cert)
    } else {
        (Box::new(tcp), None)
    };
    let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .map_err(network)?;
    // The driver ends when the sender is dropped or the server closes.
    tokio::spawn(async move {
        let _ = conn.await;
    });
    Ok((sender, cert))
}

async fn exchange(
    sender: &mut Sender,
    endpoint: &Endpoint,
    authorization: Option<&str>,
    body: Bytes,
) -> Result<Answer, Attempt> {
    let url = endpoint.parsed().map_err(Attempt::Fail)?;
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    };
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    // Exchange answers 411 to a POST without a length, even an empty one.
    let mut request = Request::post(target)
        .header(HOST, host)
        .header(CONTENT_LENGTH, body.len())
        .header(CONTENT_TYPE, "text/xml; charset=utf-8");
    if let Some(value) = authorization {
        request = request.header(AUTHORIZATION, value);
    }
    let progress = Arc::new(Mutex::new(Progress {
        last: Instant::now(),
        done: body.is_empty(),
    }));
    let request = request
        .body(Upload {
            data: body,
            progress: Arc::clone(&progress),
        })
        .map_err(|e| Attempt::Fail(network(e)))?;
    let timed_out =
        || Attempt::Fail(EwsError::Network("the server did not answer in time".into()));
    tokio::time::timeout(IDLE_LIMIT, sender.ready())
        .await
        .map_err(|_| timed_out())?
        .map_err(|e| Attempt::Retry(network(e)))?;
    let response = watching(sender.try_send_request(request), &progress)
        .await
        .ok_or_else(timed_out)?;
    let response = match response {
        Ok(response) => response,
        // `message` comes back only when the request never left.
        Err(e) if e.message().is_some() => return Err(Attempt::Retry(network(e.error()))),
        Err(e) => return Err(Attempt::Fail(network(e.error()))),
    };
    let (parts, body) = response.into_parts();
    let mut answer = Limited::new(body, MAX_ANSWER);
    let mut bytes = Vec::new();
    while let Some(frame) = tokio::time::timeout(IDLE_LIMIT, answer.frame())
        .await
        .map_err(|_| timed_out())?
    {
        let frame = frame.map_err(|e| Attempt::Fail(network(e)))?;
        if let Some(data) = frame.data_ref() {
            bytes.extend_from_slice(data);
        }
    }
    Ok(Answer {
        status: parts.status,
        headers: parts.headers,
        body: Bytes::from(bytes),
    })
}

fn offered(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned))
        .collect()
}

fn into_error(attempt: Attempt) -> EwsError {
    match attempt {
        Attempt::Retry(e) | Attempt::Fail(e) => e,
    }
}

/// Opens a connection and signs in on it: an empty POST to read the
/// schemes, then the NTLM handshake on that same connection (or one Basic
/// request). Any answer but 401 to the last request means the server took
/// the sign-in.
pub async fn connect(endpoint: &Endpoint, creds: Credentials) -> Result<Connection, EwsError> {
    let (mut sender, cert) = open(endpoint).await?;
    let first = exchange(&mut sender, endpoint, None, Bytes::new())
        .await
        .map_err(into_error)?;
    if first.status != StatusCode::UNAUTHORIZED {
        return Err(EwsError::BadAnswer(format!(
            "HTTP {} where the server should ask for a sign-in",
            first.status.as_u16()
        )));
    }
    let scheme = auth::choose(&offered(&first.headers), endpoint.is_https())?;
    let last = match scheme {
        Scheme::Basic => exchange(
            &mut sender,
            endpoint,
            Some(&auth::basic(&creds)),
            Bytes::new(),
        )
        .await
        .map_err(into_error)?,
        Scheme::Ntlm | Scheme::NegotiateNtlm => {
            let negotiate = ntlm::negotiate_message();
            let step = exchange(
                &mut sender,
                endpoint,
                Some(&auth::authorization(scheme, &negotiate)),
                Bytes::new(),
            )
            .await
            .map_err(into_error)?;
            let challenge = auth::token_of(&offered(&step.headers), scheme)
                .filter(|_| step.status == StatusCode::UNAUTHORIZED)
                .ok_or_else(|| EwsError::BadAnswer("the server sent no NTLM challenge".into()))?;
            let challenge = ntlm::parse_challenge(&challenge)?;
            let (host, _) = endpoint.host_port()?;
            let channel = cert.as_deref().map(ntlm::channel_binding);
            let message = ntlm::authenticate_message(
                &creds,
                &challenge,
                &negotiate,
                channel.as_ref(),
                &format!("HTTP/{host}"),
                rand::random(),
                ntlm::filetime_now(),
            );
            exchange(
                &mut sender,
                endpoint,
                Some(&auth::authorization(scheme, &message)),
                Bytes::new(),
            )
            .await
            .map_err(into_error)?
        }
    };
    if last.status == StatusCode::UNAUTHORIZED {
        return Err(EwsError::Unauthorized);
    }
    Ok(Connection {
        endpoint: endpoint.clone(),
        creds,
        sender,
        scheme,
    })
}

impl Connection {
    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    async fn once(&mut self, body: Bytes) -> Result<String, Attempt> {
        let basic = (self.scheme == Scheme::Basic).then(|| auth::basic(&self.creds));
        let answer = exchange(&mut self.sender, &self.endpoint, basic.as_deref(), body).await?;
        match answer.status {
            StatusCode::UNAUTHORIZED => Err(Attempt::Retry(EwsError::Unauthorized)),
            // A SOAP fault comes as 500 with an XML body the caller reads.
            StatusCode::OK | StatusCode::INTERNAL_SERVER_ERROR => {
                String::from_utf8(answer.body.to_vec()).map_err(|_| {
                    Attempt::Fail(EwsError::BadAnswer("the answer is not UTF-8".into()))
                })
            }
            other => Err(Attempt::Fail(EwsError::Network(format!(
                "HTTP {}",
                other.as_u16()
            )))),
        }
    }

    /// Posts a SOAP envelope and returns the answer's text. When the server
    /// dropped the connection or answers 401, it signs in again once and
    /// retries once, without asking the person for the password. A call that
    /// may have reached the server is never sent twice.
    pub async fn post(&mut self, soap: String) -> Result<String, EwsError> {
        let body = Bytes::from(soap);
        match self.once(body.clone()).await {
            Err(Attempt::Retry(why)) => {
                tracing::debug!("exchange connection reset ({why}); signing in again");
                *self = connect(&self.endpoint, self.creds.clone()).await?;
                self.once(body).await.map_err(into_error)
            }
            other => other.map_err(into_error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload() -> Mutex<Progress> {
        Mutex::new(Progress {
            last: Instant::now(),
            done: false,
        })
    }

    fn moved(progress: &Mutex<Progress>, done: bool) {
        let mut progress = progress.lock().unwrap();
        progress.last = Instant::now();
        progress.done = done;
    }

    /// Five minutes of upload, a piece every ten seconds, and the answer
    /// ten seconds after the last. One limit on the whole call cut this off.
    #[tokio::test(start_paused = true)]
    async fn an_upload_that_keeps_moving_is_never_cut_off() {
        let progress = upload();
        let sending = async {
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                moved(&progress, false);
            }
            moved(&progress, true);
        };
        let answer = async {
            tokio::time::sleep(Duration::from_secs(310)).await;
            "answered"
        };
        let (got, ()) = tokio::join!(watching(answer, &progress), sending);
        assert_eq!(got, Some("answered"));
    }

    #[tokio::test(start_paused = true)]
    async fn an_upload_that_stops_moving_ends_after_the_idle_limit() {
        let progress = upload();
        let started = Instant::now();
        let sending = async {
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                moved(&progress, false);
            }
        };
        let (got, ()) = tokio::join!(watching(std::future::pending::<()>(), &progress), sending);
        assert_eq!(got, None);
        assert_eq!(started.elapsed(), Duration::from_secs(30) + IDLE_LIMIT);
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_never_answers_ends_after_the_answer_wait() {
        let progress = upload();
        let started = Instant::now();
        moved(&progress, true);
        let got = watching(std::future::pending::<()>(), &progress).await;
        assert_eq!(got, None);
        assert_eq!(started.elapsed(), ANSWER_WAIT);
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_within_the_wait_after_the_upload_is_taken() {
        let progress = upload();
        moved(&progress, true);
        let answer = async {
            tokio::time::sleep(ANSWER_WAIT - Duration::from_secs(1)).await;
        };
        assert_eq!(watching(answer, &progress).await, Some(()));
    }
}
