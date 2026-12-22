//! A fake Exchange server for tests: HTTPS on a free port with a throwaway
//! certificate, the sign-in a test chooses (it checks an NTLM answer by
//! recomputing it from the password, the MIC and the channel binding), and
//! SOAP answers by operation name from XML the test hands it. It records the
//! SOAP it received.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CONNECTION, WWW_AUTHENTICATE};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use crate::ntlm;

#[derive(Debug, Clone)]
pub struct Options {
    /// The schemes the 401 offers: `NTLM`, `Negotiate`, `Basic`.
    pub schemes: Vec<&'static str>,
    /// The user name as the client sends it, such as `MY\test`.
    pub login: &'static str,
    pub password: &'static str,
    /// Serve TLS. Without it the server speaks plain HTTP.
    pub tls: bool,
    /// Whether the server's target info carries a timestamp.
    pub timestamp: bool,
    /// Check the MIC, the target name and the channel binding too. Off, the
    /// server takes any client that proves the password, as a server without
    /// Extended Protection does.
    pub strict: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            schemes: vec!["NTLM"],
            login: "MY\\test",
            password: "Pässwörd€",
            tls: true,
            timestamp: true,
            strict: true,
        }
    }
}

#[derive(Default)]
struct State {
    answers: HashMap<String, VecDeque<String>>,
    requests: Vec<(String, String)>,
    logins: usize,
    connections: usize,
    /// SOAP requests left before a response closes its connection.
    close_after: Option<usize>,
    /// The next SOAP request is answered 401.
    unauthorize_next: bool,
    /// The next SOAP request is read and never answered, as a connection
    /// that died with the network.
    stall_next: bool,
}

pub struct FakeServer {
    addr: SocketAddr,
    cert: Vec<u8>,
    tls: bool,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct Conn {
    authed: bool,
    negotiate: Vec<u8>,
    challenge: Vec<u8>,
}

const SERVER_CHALLENGE: [u8; 8] = *b"01234567";

fn pair(id: u16, value: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
    out
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn challenge_message(timestamp: bool) -> Vec<u8> {
    let mut info = pair(2, &utf16("FAKE"));
    info.extend(pair(1, &utf16("SERVER")));
    if timestamp {
        info.extend(pair(7, &ntlm::filetime_now().to_le_bytes()));
    }
    info.extend(pair(0, &[]));
    let flags: u32 =
        0x1 | 0x4 | 0x200 | 0x8000 | 0x8_0000 | 0x80_0000 | 0x200_0000 | 0x2000_0000 | 0x8000_0000;
    let mut out = b"NTLMSSP\0".to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0, 56, 0, 0, 0]); // empty target name
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&SERVER_CHALLENGE);
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&(info.len() as u16).to_le_bytes());
    out.extend_from_slice(&(info.len() as u16).to_le_bytes());
    out.extend_from_slice(&56u32.to_le_bytes());
    out.extend_from_slice(&[10, 0, 0x61, 0x4a, 0, 0, 0, 15]);
    out.extend_from_slice(&info);
    out
}

fn field(bytes: &[u8], at: usize) -> Option<&[u8]> {
    let len = usize::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let off = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
    bytes.get(off..off + len)
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
}

/// Checks a type 3 message the way a server does: the NTLMv2 proof from the
/// password, the user and domain, the MIC, the target name and the channel
/// binding.
fn verify(
    message: &[u8],
    conn: &Conn,
    opts: &Options,
    cert: &[u8],
    host: &str,
) -> Result<(), String> {
    let bad = |why: &str| Err(why.to_string());
    if message.len() < 88 || &message[..8] != b"NTLMSSP\0" || message[8..12] != 3u32.to_le_bytes() {
        return bad("not a type 3 message");
    }
    let (Some(nt), Some(domain), Some(user)) =
        (field(message, 20), field(message, 28), field(message, 36))
    else {
        return bad("fields outside the message");
    };
    let (domain, user) = (decode_utf16(domain), decode_utf16(user));
    let (want_domain, want_user) = match opts.login.split_once('\\') {
        Some((d, u)) => (d, u),
        None => ("", opts.login),
    };
    if domain != want_domain || user != want_user {
        return bad("wrong user");
    }
    if nt.len() < 28 {
        return bad("short NT response");
    }
    let ntowf = ntlm::ntowf_v2(opts.password, want_user, want_domain);
    let temp = &nt[16..];
    let proof = ntlm::hmac_md5(&ntowf, &[&conn.challenge[24..32], temp]);
    if proof[..] != nt[..16] {
        return bad("wrong proof");
    }
    if !opts.strict {
        return Ok(());
    }
    // The MIC covers the three messages with its own field zeroed.
    let base_key = ntlm::hmac_md5(&ntowf, &[&proof]);
    let mut zeroed = message.to_vec();
    zeroed[72..88].fill(0);
    let mic = ntlm::hmac_md5(&base_key, &[&conn.negotiate, &conn.challenge, &zeroed]);
    if mic[..] != message[72..88] {
        return bad("wrong MIC");
    }
    // The target info the client echoed: flags, name and channel binding.
    let info = &temp[28..];
    let mut at = 0;
    let (mut flags, mut target, mut channel) = (None, None, None);
    while at + 4 <= info.len() {
        let id = u16::from_le_bytes([info[at], info[at + 1]]);
        let len = usize::from(u16::from_le_bytes([info[at + 2], info[at + 3]]));
        let Some(value) = info.get(at + 4..at + 4 + len) else {
            break;
        };
        match id {
            6 => flags = Some(value.to_vec()),
            9 => target = Some(decode_utf16(value)),
            10 => channel = Some(value.to_vec()),
            _ => {}
        }
        at += 4 + len;
    }
    if flags.as_deref().map(|f| f[0] & 2) != Some(2) {
        return bad("no MIC flag");
    }
    if target.as_deref() != Some(&format!("HTTP/{host}")) {
        return bad("wrong target name");
    }
    let expected = match opts.tls {
        true => ntlm::channel_binding(cert).to_vec(),
        false => vec![0; 16],
    };
    if channel.as_deref() != Some(expected.as_slice()) {
        return bad("wrong channel binding");
    }
    Ok(())
}

fn operation_of(body: &str) -> String {
    let Some(at) = body.find("Body>") else {
        return String::new();
    };
    let rest = &body[at + 5..];
    let Some(start) = rest.find('<') else {
        return String::new();
    };
    let name: String = rest[start + 1..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect();
    name.rsplit(':').next().unwrap_or_default().to_string()
}

fn text(status: StatusCode, body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    response
}

impl FakeServer {
    pub async fn start(opts: Options) -> FakeServer {
        let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()])
            .expect("a self-signed certificate");
        let tls = opts.tls;
        let cert = made.cert.der().clone();
        let key = made.signing_key.serialize_der();
        let acceptor = opts.tls.then(|| {
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("TLS versions")
                .with_no_client_auth()
                .with_single_cert(
                    vec![CertificateDer::from(cert.to_vec())],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
                )
                .expect("a certificate and its key");
            TlsAcceptor::from(Arc::new(config))
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let addr = listener.local_addr().expect("a local address");
        let state = Arc::new(Mutex::new(State::default()));
        let (shared, cert_der, opts) = (Arc::clone(&state), cert.to_vec(), Arc::new(opts));
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else {
                    return;
                };
                shared
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .connections += 1;
                let (acceptor, state, cert, opts) = (
                    acceptor.clone(),
                    Arc::clone(&shared),
                    cert_der.clone(),
                    Arc::clone(&opts),
                );
                tokio::spawn(async move {
                    let conn = Arc::new(Mutex::new(Conn::default()));
                    let service = service_fn(move |request| {
                        let (state, conn, cert, opts) = (
                            Arc::clone(&state),
                            Arc::clone(&conn),
                            cert.clone(),
                            Arc::clone(&opts),
                        );
                        async move {
                            Ok::<_, Infallible>(
                                handle(request, state, conn, cert, opts, addr).await,
                            )
                        }
                    });
                    let builder = hyper::server::conn::http1::Builder::new();
                    match acceptor {
                        Some(acceptor) => {
                            if let Ok(tls) = acceptor.accept(tcp).await {
                                let _ = builder.serve_connection(TokioIo::new(tls), service).await;
                            }
                        }
                        None => {
                            let _ = builder.serve_connection(TokioIo::new(tcp), service).await;
                        }
                    }
                });
            }
        });
        FakeServer {
            addr,
            cert: cert.to_vec(),
            tls,
            state,
        }
    }

    /// The EWS address, `https://127.0.0.1:<port>/EWS/Exchange.asmx`.
    pub fn url(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}/EWS/Exchange.asmx", self.addr)
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The certificate the server shows, DER.
    pub fn cert(&self) -> &[u8] {
        &self.cert
    }

    /// Makes the system's verifier accept this server's certificate.
    pub fn trust(&self) {
        mailrs_tls::add_pin(mailrs_tls::Pin {
            host: "127.0.0.1".into(),
            port: self.port(),
            sha256: mailrs_tls::fingerprint(&self.cert),
        });
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `operation` with `xml`. Several answers go out in order, the
    /// last one repeating.
    pub fn respond(&self, operation: &str, xml: impl Into<String>) {
        self.state()
            .answers
            .entry(operation.to_string())
            .or_default()
            .push_back(xml.into());
    }

    /// As [`respond`](Self::respond), for requests whose body holds `needle`,
    /// such as a folder's id. These answers go before the plain ones.
    pub fn respond_for(&self, operation: &str, needle: &str, xml: impl Into<String>) {
        self.respond(&format!("{operation}\u{0}{needle}"), xml);
    }

    /// Forgets the answers given for `operation`.
    pub fn clear(&self, operation: &str) {
        self.state().answers.remove(operation);
    }

    /// The SOAP bodies received so far, by operation name.
    pub fn requests(&self) -> Vec<(String, String)> {
        self.state().requests.clone()
    }

    pub fn requests_for(&self, operation: &str) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|(op, _)| op == operation)
            .map(|(_, body)| body)
            .collect()
    }

    /// Sign-ins the server took.
    pub fn logins(&self) -> usize {
        self.state().logins
    }

    pub fn connections(&self) -> usize {
        self.state().connections
    }

    /// The connection closes after the answer to the `n`th SOAP request
    /// from now.
    pub fn close_after(&self, n: usize) {
        self.state().close_after = Some(n);
    }

    /// The next SOAP request is never answered.
    pub fn stall_next(&self) {
        self.state().stall_next = true;
    }

    /// The next SOAP request gets a 401, as a server that forgot the sign-in.
    pub fn unauthorize_next(&self) {
        self.state().unauthorize_next = true;
    }
}

async fn handle(
    request: Request<Incoming>,
    state: Arc<Mutex<State>>,
    conn: Arc<Mutex<Conn>>,
    cert: Vec<u8>,
    opts: Arc<Options>,
    addr: SocketAddr,
) -> Response<Full<Bytes>> {
    let authorization = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    // Like IIS, refuse a POST that states no length.
    if !request
        .headers()
        .contains_key(hyper::header::CONTENT_LENGTH)
    {
        return text(StatusCode::LENGTH_REQUIRED, String::new());
    }
    let body = match request.into_body().collect().await {
        Ok(collected) => String::from_utf8_lossy(&collected.to_bytes()).into_owned(),
        Err(_) => String::new(),
    };
    let challenge_401 = |token: Option<String>| {
        let mut response = text(StatusCode::UNAUTHORIZED, String::new());
        match token {
            Some(token) => {
                response
                    .headers_mut()
                    .append(WWW_AUTHENTICATE, token.parse().expect("a header value"));
            }
            None => {
                for scheme in &opts.schemes {
                    response
                        .headers_mut()
                        .append(WWW_AUTHENTICATE, scheme.parse().expect("a header value"));
                }
            }
        }
        response
    };
    {
        let mut guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
        let forced = {
            let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
            let forced = st.unauthorize_next && !body.is_empty();
            if forced {
                st.unauthorize_next = false;
            }
            forced
        };
        if forced {
            guard.authed = false;
            return challenge_401(None);
        }
        if !guard.authed {
            let Some(header) = authorization else {
                return challenge_401(None);
            };
            let (scheme, token) = header.split_once(' ').unwrap_or((&header, ""));
            let bytes = STANDARD.decode(token.trim()).unwrap_or_default();
            match scheme.to_ascii_lowercase().as_str() {
                "basic" if opts.schemes.contains(&"Basic") => {
                    let want = format!("{}:{}", opts.login, opts.password);
                    if bytes != want.as_bytes() {
                        return challenge_401(None);
                    }
                    state.lock().unwrap_or_else(PoisonError::into_inner).logins += 1;
                    // Basic carries its header on every request.
                    guard.authed = false;
                }
                "ntlm" | "negotiate" => {
                    let name = if scheme.eq_ignore_ascii_case("ntlm") {
                        "NTLM"
                    } else {
                        "Negotiate"
                    };
                    if !opts.schemes.contains(&name) {
                        return challenge_401(None);
                    }
                    match bytes.get(8..12) {
                        Some([1, 0, 0, 0]) => {
                            let challenge = challenge_message(opts.timestamp);
                            guard.negotiate = bytes;
                            guard.challenge = challenge.clone();
                            return challenge_401(Some(format!(
                                "{name} {}",
                                STANDARD.encode(challenge)
                            )));
                        }
                        Some([3, 0, 0, 0]) => {
                            let host = addr.ip().to_string();
                            if let Err(why) = verify(&bytes, &guard, &opts, &cert, &host) {
                                tracing::debug!(why, "the fake server refused an NTLM answer");
                                return challenge_401(None);
                            }
                            guard.authed = true;
                            state.lock().unwrap_or_else(PoisonError::into_inner).logins += 1;
                        }
                        _ => return challenge_401(None),
                    }
                }
                _ => return challenge_401(None),
            }
        }
    }
    if body.is_empty() {
        return text(StatusCode::OK, String::new());
    }
    let operation = operation_of(&body);
    let stall = {
        let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
        st.requests.push((operation.clone(), body.clone()));
        std::mem::take(&mut st.stall_next)
    };
    if stall {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
    let (answer, close) = {
        let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
        let key = st
            .answers
            .keys()
            .find(|k| {
                k.split_once('\u{0}')
                    .is_some_and(|(op, needle)| op == operation && body.contains(needle))
            })
            .cloned()
            .unwrap_or_else(|| operation.clone());
        let answer = st.answers.get_mut(&key).and_then(|queue| {
            if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            }
        });
        let close = match st.close_after {
            Some(1) => {
                st.close_after = None;
                true
            }
            Some(n) => {
                st.close_after = Some(n - 1);
                false
            }
            None => false,
        };
        (answer, close)
    };
    let mut response = match answer {
        Some(xml) => text(StatusCode::OK, xml),
        None => text(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!(
                "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>no answer for {operation}</faultstring></s:Fault></s:Body></s:Envelope>"
            ),
        ),
    };
    if close {
        response
            .headers_mut()
            .insert(CONNECTION, "close".parse().expect("a header value"));
    }
    response
}
