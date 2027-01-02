//! The DAV calls Penguin Mail makes, typed, behind [`DavApi`], so tests
//! and the demo hand the adapters [`crate::fake::FakeDav`] in place of a
//! server. [`DavClient`] makes them over HTTPS with reqwest. The password
//! goes only to the context URL's own registrable domain: a redirect or a
//! home set elsewhere gets no credentials, and the request fails as
//! unauthorized. Every answer is read up to [`crate::MOST_BYTES`].

use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::EpochMillis;
use reqwest::{Method, StatusCode};
use url::Url;

use crate::ids::{canonical_href, path_of, wire_href};
use crate::xml::{self, Multistatus, body};
use crate::{DavError, MOST_BYTES, MOST_RESOURCE_BYTES, MULTIGET_BATCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Calendar,
    AddressBook,
}

#[derive(Clone)]
pub struct Login {
    pub user: String,
    pub password: String,
}

impl Login {
    pub fn new(user: impl Into<String>, password: impl Into<String>) -> Login {
        Login {
            user: user.into(),
            password: password.into(),
        }
    }
}

// The password never reaches a log line.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homes {
    pub principal: String,
    /// Every calendar home advertised by the principal, in server order.
    pub calendar_homes: Vec<String>,
    pub addressbook: Option<String>,
    /// The addresses the principal goes by in an invitation, as its
    /// `calendar-user-address-set` names them. Empty on a server that
    /// names none, such as one that does no scheduling.
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub href: String,
    pub kind: Kind,
    pub name: String,
    /// Lower-case `#rrggbb`.
    pub color: Option<String>,
    pub components: Vec<String>,
    pub can_write: bool,
    /// A VCALENDAR holding the collection's VTIMEZONE.
    pub timezone: Option<String>,
    /// The collection answers `sync-collection`.
    pub sync: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionState {
    pub sync_token: Option<String>,
    pub ctag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub href: String,
    pub etag: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub href: String,
    pub etag: String,
    pub body: String,
}

/// What a multiget returned: the resources, the hrefs of any left out for
/// passing [`MOST_RESOURCE_BYTES`], and those the server says it no longer
/// has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetch {
    pub found: Vec<Fetched>,
    pub too_large: Vec<String>,
    pub gone: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    pub changed: Vec<Member>,
    pub removed: Vec<String>,
    pub token: String,
    /// The server cut the answer short (507); ask again with `token`.
    pub more: bool,
}

/// An entity-tag in the one form kept and sent: quoted (RFC 9110 8.8.3).
/// Open-Xchange (mailbox.org) lists a bare `getetag` but quotes the `ETag`
/// of a PUT. A quoted or weak (`W/"x"`) tag stays as it is, so rows stored
/// by older versions in either form still work.
pub fn entity_tag(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') || raw.starts_with("W/\"") {
        raw.to_string()
    } else {
        format!("\"{raw}\"")
    }
}

/// Whether two entity-tags name the same version, whichever form each is in.
pub fn same_etag(a: &str, b: &str) -> bool {
    entity_tag(a) == entity_tag(b)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Precondition {
    /// `If-Match`: only while the resource still has this etag.
    Match(String),
    /// `If-None-Match: *`: only when nothing is there yet.
    NoneMatch,
}

/// The DAV calls, typed. `href`s may be paths or full URLs; the answer's
/// hrefs are the server's own, as it wrote them.
pub trait DavApi: Send + Sync + 'static {
    fn homes(&self) -> impl Future<Output = Result<Homes, DavError>> + Send;
    fn collections(
        &self,
        home: &str,
        kind: Kind,
    ) -> impl Future<Output = Result<Vec<Collection>, DavError>> + Send;
    fn state(
        &self,
        collection: &str,
    ) -> impl Future<Output = Result<CollectionState, DavError>> + Send;
    /// What changed since `token`; an empty token lists every member.
    fn sync(
        &self,
        collection: &str,
        token: &str,
    ) -> impl Future<Output = Result<Synced, DavError>> + Send;
    /// Every member's etag; for a calendar, only the events overlapping
    /// the range (`i64::MAX` as its end leaves the end open).
    fn members(
        &self,
        collection: &str,
        kind: Kind,
        range: Option<(EpochMillis, EpochMillis)>,
    ) -> impl Future<Output = Result<Vec<Member>, DavError>> + Send;
    /// Up to [`MULTIGET_BATCH`] members with their data; one gone is left out.
    fn fetch(
        &self,
        collection: &str,
        kind: Kind,
        hrefs: &[String],
    ) -> impl Future<Output = Result<Fetch, DavError>> + Send;
    fn get(&self, href: &str) -> impl Future<Output = Result<Fetched, DavError>> + Send;
    fn put(
        &self,
        href: &str,
        body: &str,
        kind: Kind,
        when: Precondition,
    ) -> impl Future<Output = Result<Option<String>, DavError>> + Send;
    /// As `put`, and the `Location` the server answered a create with. A
    /// server that stores the resource under a name of its own, as Google's
    /// CardDAV does, says where in it.
    fn put_at(
        &self,
        href: &str,
        body: &str,
        kind: Kind,
        when: Precondition,
    ) -> impl Future<Output = Result<(Option<String>, Option<String>), DavError>> + Send {
        async move {
            self.put(href, body, kind, when)
                .await
                .map(|etag| (etag, None))
        }
    }
    fn delete(
        &self,
        href: &str,
        etag: Option<&str>,
    ) -> impl Future<Output = Result<(), DavError>> + Send;
    fn find_uid(
        &self,
        collection: &str,
        uid: &str,
    ) -> impl Future<Output = Result<Option<Fetched>, DavError>> + Send;
    /// Whether the `DAV:` header answered at `at` lists
    /// `calendar-auto-schedule`, which means the server mails the
    /// organizer's reply itself when a PUT changes an attendee's PARTSTAT.
    /// `None` asks at the server's own address. RFC 6638 has a server say
    /// so on what takes part in scheduling, a calendar among them, and
    /// Nextcloud says it there and not at its address.
    fn auto_schedule(
        &self,
        at: Option<&str>,
    ) -> impl Future<Output = Result<bool, DavError>> + Send;
    fn host(&self) -> &str;
}

/// Whether `other` shares `host`'s registrable domain, so the account's
/// password may go there: iCloud serves the principal at caldav.icloud.com
/// and the calendars at p12-caldav.icloud.com.
pub fn same_site(host: &str, other: &str) -> bool {
    // The Public Suffix List reads an IP address as a domain name, so
    // 192.0.2.10 and 198.51.2.10 would both be "2.10". An address is a
    // site of its own.
    let is_ip = |h: &str| {
        h.trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok()
    };
    if is_ip(host) || is_ip(other) {
        return host.eq_ignore_ascii_case(other);
    }
    match (psl::domain_str(host), psl::domain_str(other)) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => host.eq_ignore_ascii_case(other),
    }
}

/// The host a server address names, in lower case, without the port or
/// a user name written into it. `None` for text that is no such address.
pub fn host_of(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

/// Whether two addresses name one server: the same scheme, host and port,
/// and the same path whatever slash it ends with. Two servers on one host,
/// at another port or under another path, are two. An address that does
/// not parse names no server.
pub fn same_address(a: &str, b: &str) -> bool {
    let server = |address: &str| {
        let url = Url::parse(address).ok()?;
        let path = url.path().trim_end_matches('/').to_string();
        Some((
            url.scheme().to_string(),
            url.host_str()?.to_ascii_lowercase(),
            url.port_or_known_default(),
            path,
        ))
    };
    matches!((server(a), server(b)), (Some(a), Some(b)) if a == b)
}

/// Whether the hosts of two addresses are on one site, as [`same_site`]
/// reads it. An address that does not parse, or has no host, shares
/// nothing.
pub fn shares_site(a: &str, b: &str) -> bool {
    let host = |address: &str| {
        Url::parse(address)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
    };
    match (host(a), host(b)) {
        (Some(a), Some(b)) => same_site(&a, &b),
        _ => false,
    }
}

/// Where a bearer token comes from, for an account that signs in with
/// OAuth. `refused` is the token the server just turned away: the source
/// hands back another one, refreshing only when it still holds that one,
/// so calls refused together share one refresh.
pub trait TokenSource: Send + Sync {
    fn token<'a>(
        &'a self,
        refused: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;

    /// The server refused the token handed out after a refusal too, so a
    /// fresh token does not help here. The source can stop handing out
    /// tokens for this server rather than refresh on every call.
    fn refused_again(&self) {}
}

pub struct DavClient {
    base: Url,
    /// Which well-known URL `homes` falls back on (RFC 6764).
    kind: Kind,
    login: Login,
    /// Set for an OAuth account: the token goes where the password would.
    bearer: Option<Arc<dyn TokenSource>>,
    /// See [`DavClient::with_sync_depth_one`].
    sync_depth_one: bool,
    http: reqwest::Client,
}

struct Answer {
    /// The URL that answered, after any redirect.
    url: Url,
    status: StatusCode,
    etag: Option<String>,
    retry_after: Option<Duration>,
    /// The `DAV` header, which lists what the server supports.
    dav: Option<String>,
    body: String,
}

const REQUEST_LIMIT: Duration = Duration::from_secs(30);

/// A failed request: a certificate the person may accept, or the network.
fn net(err: reqwest::Error) -> DavError {
    match mailrs_tls::issue_in(&err) {
        Some(issue) => DavError::Certificate(issue),
        None => DavError::Network(err.without_url().to_string()),
    }
}

/// `port` is the one a certificate may be accepted for; a client that signs
/// in with a bearer token has none and keeps the platform check alone.
fn http_client(https_only: bool, port: Option<u16>) -> Result<reqwest::Client, DavError> {
    let mut builder = reqwest::Client::builder();
    if let Some(port) = port {
        let config =
            mailrs_tls::client_config(port).map_err(|err| DavError::Network(err.to_string()))?;
        builder = builder.use_preconfigured_tls(config);
    }
    builder
        .https_only(https_only)
        // Redirects are followed by hand, so the password goes only
        // where `same_site` allows.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(REQUEST_LIMIT)
        // A ping while a request waits drops a connection that died
        // during a suspend, so the next request opens a new one rather
        // than timing out on the dead one.
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(15))
        .user_agent(concat!("Penguin Mail/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| DavError::Network(err.to_string()))
}

impl DavClient {
    pub fn new(context: &str, kind: Kind, login: Login) -> Result<DavClient, DavError> {
        let base = Url::parse(context).map_err(|err| DavError::Parse(err.to_string()))?;
        if base.scheme() != "https" {
            return Err(DavError::Forbidden(
                "Penguin Mail reaches calendar and contact servers over HTTPS only".into(),
            ));
        }
        let http = http_client(true, base.port_or_known_default())?;
        Ok(DavClient {
            base,
            kind,
            login,
            bearer: None,
            sync_depth_one: false,
            http,
        })
    }

    /// A client with no https check, for tests against a local mock
    /// server. It builds its own HTTP client, so it follows redirects by
    /// hand as `new` does and a test exercises the real credential rule.
    #[cfg(any(test, feature = "fake"))]
    pub fn over(base: Url, kind: Kind, login: Login) -> Result<DavClient, DavError> {
        let http = http_client(false, base.port_or_known_default())?;
        Ok(DavClient {
            base,
            kind,
            login,
            bearer: None,
            sync_depth_one: false,
            http,
        })
    }

    /// Sends `sync-collection` with `Depth: 1`. Google's CardDAV answers a
    /// request without it with a new token and no changes (seen live on
    /// 2026-11-28), while sabre/dav servers refuse any depth but 0.
    pub fn with_sync_depth_one(mut self) -> DavClient {
        self.sync_depth_one = true;
        self
    }

    /// Signs in with tokens from `source` in place of the password.
    pub fn with_bearer(mut self, source: Arc<dyn TokenSource>) -> DavClient {
        self.bearer = Some(source);
        // Google and Microsoft hosts never offer to accept a certificate.
        if let Ok(http) = http_client(self.base.scheme() == "https", None) {
            self.http = http;
        }
        self
    }

    /// Adds the credentials for a host of the account's own site: the
    /// bearer token when there is a source, else the password. Answers the
    /// token it sent, so a refusal can hand it back to the source.
    async fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        refused: Option<&str>,
    ) -> Result<(reqwest::RequestBuilder, Option<String>), DavError> {
        match &self.bearer {
            Some(source) => {
                let token = source.token(refused).await.map_err(DavError::Network)?;
                Ok((request.bearer_auth(&token), Some(token)))
            }
            None => Ok((
                request.basic_auth(&self.login.user, Some(&self.login.password)),
                None,
            )),
        }
    }

    /// Tells the token source that a fresh token was refused too.
    fn refused_again(&self) {
        if let Some(source) = &self.bearer {
            source.refused_again();
        }
    }

    fn url(&self, href: &str) -> Result<Url, DavError> {
        // The path is encoded here, once, from its canonical form: `join`
        // alone would leave a stray `?` or `#` to start a query.
        self.base
            .join(&wire_href(href))
            .map_err(|err| DavError::Parse(err.to_string()))
    }

    async fn send(
        &self,
        method: &str,
        href: &str,
        depth: Option<&str>,
        body: Option<String>,
        headers: &[(&str, String)],
    ) -> Result<Answer, DavError> {
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|err| DavError::Parse(err.to_string()))?;
        let mut url = self.url(href)?;
        let home = self.base.host_str().unwrap_or_default().to_string();
        // The token a 401 refused, once: a second refusal stands.
        let mut refused: Option<String> = None;
        let mut sent = None;
        for _ in 0..4 {
            let mut request = self.http.request(method.clone(), url.clone());
            let trusted = url.host_str().is_some_and(|h| same_site(&home, h));
            if trusted {
                (request, sent) = self.authorize(request, refused.as_deref()).await?;
            }
            if let Some(depth) = depth {
                request = request.header("Depth", depth);
            }
            for (name, value) in headers {
                request = request.header(*name, value);
            }
            if let Some(body) = &body {
                request = request
                    .header("Content-Type", "application/xml; charset=utf-8")
                    .body(body.clone());
            }
            let mut response = request.send().await.map_err(net)?;
            let status = response.status();
            // A bearer token may have expired: ask for a fresh one, once.
            if status == StatusCode::UNAUTHORIZED
                && trusted
                && refused.is_none()
                && let Some(token) = sent.take()
            {
                refused = Some(token);
                continue;
            }
            if status == StatusCode::UNAUTHORIZED && trusted && sent.is_some() {
                self.refused_again();
            }
            if status.is_redirection() {
                let Some(next) = response
                    .headers()
                    .get("Location")
                    .and_then(|l| l.to_str().ok())
                else {
                    return Err(DavError::Http {
                        status: status.as_u16(),
                        detail: "a redirect with nowhere to go".into(),
                    });
                };
                url = url
                    .join(next)
                    .map_err(|err| DavError::Parse(err.to_string()))?;
                continue;
            }
            let etag = response
                .headers()
                .get("ETag")
                .and_then(|e| e.to_str().ok())
                .map(entity_tag);
            let dav = response
                .headers()
                .get("DAV")
                .and_then(|d| d.to_str().ok())
                .map(str::to_string);
            let retry_after = response
                .headers()
                .get("Retry-After")
                .and_then(|r| r.to_str().ok())
                .and_then(|r| r.parse().ok())
                .map(Duration::from_secs);
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(net)? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() > MOST_BYTES {
                    return Err(DavError::TooLarge(MOST_BYTES));
                }
            }
            let answer = String::from_utf8_lossy(&bytes).into_owned();
            // For a report from a server that answers wrongly. A success's
            // body holds events and contacts, so only a failure's is logged.
            tracing::debug!(
                %method,
                %url,
                status = status.as_u16(),
                bytes = answer.len(),
                asked = body.as_deref().map(log_prefix),
                failure = (!status.is_success()).then(|| log_prefix(&answer)),
                "DAV answer"
            );
            let body = answer;
            return check(Answer {
                url,
                status,
                etag,
                retry_after,
                dav,
                body,
            });
        }
        Err(DavError::Http {
            status: 310,
            detail: "too many redirects".into(),
        })
    }

    async fn multistatus(
        &self,
        method: &str,
        href: &str,
        depth: &str,
        request: String,
    ) -> Result<Multistatus, DavError> {
        let answer = self
            .send(method, href, Some(depth), Some(request), &[])
            .await?;
        xml::parse_multistatus(&answer.body)
    }

    /// `href` from an answer given at `answered`. It stays as the server
    /// wrote it while that is the context URL's own origin, and becomes
    /// absolute when a redirect led to another host of the site.
    fn resolve(&self, answered: &Url, href: &str) -> String {
        match answered.origin() == self.base.origin() {
            true => href.to_string(),
            false => absolute(answered, href),
        }
    }

    /// The principal the server names at `href`.
    async fn principal_at(&self, href: &str) -> Result<String, DavError> {
        let answer = self
            .send(
                "PROPFIND",
                href,
                Some("0"),
                Some(body::principal().into()),
                &[],
            )
            .await?;
        let found = xml::parse_multistatus(&answer.body)?;
        let principal = found
            .responses
            .iter()
            .find_map(|r| r.props.principal.clone())
            .ok_or_else(|| DavError::Parse("the server named no principal".into()))?;
        Ok(self.resolve(&answer.url, &principal))
    }

    /// The principal at the context URL, or at the host's well-known URL
    /// for the client's kind when the context URL holds no DAV principal
    /// (RFC 6764 section 5). Fastmail's hosts and iCloud's contacts host
    /// answer 404 at their root, Zoho's 501 or 502, and GMX's CardDAV root
    /// sends a web page.
    async fn principal(&self) -> Result<String, DavError> {
        let context = path_of(self.base.as_str());
        let well_known = match self.kind {
            Kind::Calendar => "/.well-known/caldav",
            Kind::AddressBook => "/.well-known/carddav",
        };
        let first = match self.principal_at(&context).await {
            Err(err) if not_dav(&err) && !context.starts_with("/.well-known/") => err,
            other => return other,
        };
        match self.principal_at(well_known).await {
            Err(second) if not_dav(&second) => Err(first),
            other => other,
        }
    }
}

/// An answer that says the URL asked holds no DAV principal, as opposed
/// to a refused login, a busy server or a network failure.
fn not_dav(err: &DavError) -> bool {
    match err {
        DavError::NotFound | DavError::Parse(_) => true,
        DavError::Http { status, .. } => matches!(status, 300..=399 | 400 | 405 | 501 | 502),
        _ => false,
    }
}

/// `href` as an absolute URL, read against the URL that answered it.
/// The path is canonical (decoded), so the same resource has one string
/// whichever way the server spelled its escapes.
fn absolute(asked: &Url, href: &str) -> String {
    asked
        .join(&wire_href(href))
        .map(|url| canonical_href(url.as_str()))
        .unwrap_or_else(|_| canonical_href(href))
}

/// At most the first 2 KB of `text`, cut on a character boundary.
fn log_prefix(text: &str) -> &str {
    let mut end = text.len().min(2048);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// How much of a failed write's answer is kept to explain it.
const ERROR_BYTES: usize = 64 << 10;

/// The start of the body, at most `limit` bytes, read a chunk at a time
/// and abandoned once it is full.
async fn read_prefix(mut response: reqwest::Response, limit: usize) -> String {
    let mut bytes = Vec::new();
    while bytes.len() < limit {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            _ => break,
        }
    }
    bytes.truncate(limit);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn check(answer: Answer) -> Result<Answer, DavError> {
    let detail = |body: &str| body.chars().take(200).collect::<String>();
    match answer.status.as_u16() {
        200..=299 => Ok(answer),
        401 => Err(DavError::Unauthorized),
        403 | 409 if xml::precondition(&answer.body).as_deref() == Some("valid-sync-token") => {
            Err(DavError::InvalidSyncToken)
        }
        403 => Err(DavError::Forbidden(detail(&answer.body))),
        404 | 410 => Err(DavError::NotFound),
        409 | 412 => Err(DavError::Changed),
        429 | 503 => Err(DavError::Busy(answer.retry_after)),
        status => Err(DavError::Http {
            status,
            detail: detail(&answer.body),
        }),
    }
}

/// `#RRGGBBAA` or `#RRGGBB` as lower-case `#rrggbb`.
fn color(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix('#')?;
    (hex.len() >= 6 && hex[..6].bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex[..6].to_ascii_lowercase()))
}

impl DavApi for DavClient {
    async fn homes(&self) -> Result<Homes, DavError> {
        let principal = self.principal().await?;
        let answer = self
            .send(
                "PROPFIND",
                &principal,
                Some("0"),
                Some(body::homes().into()),
                &[],
            )
            .await?;
        let homes = xml::parse_multistatus(&answer.body)?;
        let props = homes
            .responses
            .first()
            .map(|r| r.props.clone())
            .unwrap_or_default();
        let resolve = |home: Option<String>| home.map(|h| self.resolve(&answer.url, &h));
        let mut seen = std::collections::HashSet::new();
        let calendar_homes = props
            .calendar_homes
            .into_iter()
            .map(|home| self.resolve(&answer.url, &home))
            .filter(|home| seen.insert(home.clone()))
            .collect();
        Ok(Homes {
            principal,
            calendar_homes,
            addressbook: resolve(props.addressbook_home),
            addresses: props.addresses,
        })
    }

    async fn collections(&self, home: &str, kind: Kind) -> Result<Vec<Collection>, DavError> {
        let found = self
            .multistatus("PROPFIND", home, "1", body::collections().into())
            .await?;
        let asked = self.url(home)?;
        let home_path = path_of(home);
        Ok(found
            .responses
            .into_iter()
            .filter(|r| path_of(&r.href) != home_path)
            .filter(|r| match kind {
                Kind::Calendar => {
                    r.props.is_calendar
                        && (r.props.components.is_empty()
                            || r.props.components.iter().any(|c| c == "VEVENT"))
                }
                Kind::AddressBook => r.props.is_addressbook,
            })
            .map(|r| {
                let name = r.props.displayname.clone().unwrap_or_else(|| {
                    path_of(&r.href)
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .to_string()
                });
                Collection {
                    href: absolute(&asked, &r.href),
                    kind,
                    name,
                    color: r.props.color.as_deref().and_then(color),
                    components: r.props.components,
                    can_write: r.props.can_write,
                    timezone: r.props.timezone,
                    sync: r.props.reports_sync,
                }
            })
            .collect())
    }

    async fn state(&self, collection: &str) -> Result<CollectionState, DavError> {
        let found = self
            .multistatus("PROPFIND", collection, "0", body::state().into())
            .await?;
        let props = found
            .responses
            .into_iter()
            .next()
            .map(|r| r.props)
            .unwrap_or_default();
        Ok(CollectionState {
            sync_token: props.sync_token,
            ctag: props.getctag,
        })
    }

    async fn sync(&self, collection: &str, token: &str) -> Result<Synced, DavError> {
        let answer = self
            .send(
                "REPORT",
                collection,
                self.sync_depth_one.then_some("1"),
                Some(body::sync_collection(token)),
                &[],
            )
            .await;
        let answer = match answer {
            // A server without the report answers 400, 403 or 501.
            Err(DavError::Http {
                status: 400 | 501, ..
            })
            | Err(DavError::Forbidden(_))
                if token.is_empty() =>
            {
                return Err(DavError::NoSyncCollection);
            }
            other => other?,
        };
        let found = xml::parse_multistatus(&answer.body)?;
        let asked = self.url(collection)?;
        let own = path_of(collection);
        let mut synced = Synced {
            token: found.sync_token.unwrap_or_default(),
            ..Synced::default()
        };
        for response in found.responses {
            if path_of(&response.href) == own {
                synced.more |= response.status == Some(507);
                continue;
            }
            let href = absolute(&asked, &response.href);
            match (response.status, response.props.etag) {
                (Some(404), _) => synced.removed.push(href),
                (_, Some(etag)) => synced.changed.push(Member { href, etag }),
                _ => {}
            }
        }
        Ok(synced)
    }

    async fn members(
        &self,
        collection: &str,
        kind: Kind,
        range: Option<(EpochMillis, EpochMillis)>,
    ) -> Result<Vec<Member>, DavError> {
        let found = match kind {
            Kind::Calendar => {
                self.multistatus("REPORT", collection, "1", body::calendar_query(range))
                    .await?
            }
            Kind::AddressBook => {
                self.multistatus("PROPFIND", collection, "1", body::members().into())
                    .await?
            }
        };
        let asked = self.url(collection)?;
        let own = path_of(collection);
        Ok(found
            .responses
            .into_iter()
            .filter(|r| path_of(&r.href) != own)
            .filter_map(|r| {
                Some(Member {
                    etag: r.props.etag?,
                    href: absolute(&asked, &r.href),
                })
            })
            .collect())
    }

    async fn fetch(
        &self,
        collection: &str,
        kind: Kind,
        hrefs: &[String],
    ) -> Result<Fetch, DavError> {
        let mut out = Fetch::default();
        let asked = self.url(collection)?;
        // Batches wait here, the first one on top.
        let mut pending: Vec<&[String]> = hrefs.chunks(MULTIGET_BATCH).rev().collect();
        while let Some(batch) = pending.pop() {
            let request = match kind {
                Kind::Calendar => body::calendar_multiget(batch),
                Kind::AddressBook => body::addressbook_multiget(batch),
            };
            let found = match self.multistatus("REPORT", collection, "1", request).await {
                // Fifty photos can pass the limit on one answer, and the next
                // read would ask the same fifty: ask for half each time, and
                // leave out the one resource that passes it alone.
                Err(DavError::TooLarge(_)) if batch.len() > 1 => {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    pending.push(second);
                    pending.push(first);
                    continue;
                }
                Err(DavError::TooLarge(_)) => {
                    out.too_large.push(absolute(&asked, &batch[0]));
                    continue;
                }
                other => other?,
            };
            for r in found.responses {
                if r.status == Some(404) {
                    out.gone.push(absolute(&asked, &r.href));
                    continue;
                }
                let Some(body) = r.props.calendar_data.or(r.props.address_data) else {
                    continue;
                };
                let href = absolute(&asked, &r.href);
                // One resource past the limit is left out, not the batch.
                if body.len() > MOST_RESOURCE_BYTES {
                    out.too_large.push(href);
                    continue;
                }
                out.found.push(Fetched {
                    etag: r.props.etag.unwrap_or_default(),
                    href,
                    body,
                });
            }
        }
        Ok(out)
    }

    async fn get(&self, href: &str) -> Result<Fetched, DavError> {
        let answer = self.send("GET", href, None, None, &[]).await?;
        if answer.body.len() > MOST_RESOURCE_BYTES {
            return Err(DavError::TooLarge(MOST_RESOURCE_BYTES));
        }
        Ok(Fetched {
            href: canonical_href(self.url(href)?.as_str()),
            etag: answer.etag.unwrap_or_default(),
            body: answer.body,
        })
    }

    async fn put(
        &self,
        href: &str,
        body: &str,
        kind: Kind,
        when: Precondition,
    ) -> Result<Option<String>, DavError> {
        self.put_at(href, body, kind, when)
            .await
            .map(|(etag, _)| etag)
    }

    async fn put_at(
        &self,
        href: &str,
        body: &str,
        kind: Kind,
        when: Precondition,
    ) -> Result<(Option<String>, Option<String>), DavError> {
        if body.len() > MOST_RESOURCE_BYTES {
            return Err(DavError::TooLarge(MOST_RESOURCE_BYTES));
        }
        let content_type = match kind {
            Kind::Calendar => "text/calendar; charset=utf-8",
            Kind::AddressBook => "text/vcard; charset=utf-8",
        };
        let mut headers = vec![("Content-Type", content_type.to_string())];
        match when {
            Precondition::Match(etag) => headers.push(("If-Match", entity_tag(&etag))),
            Precondition::NoneMatch => headers.push(("If-None-Match", "*".to_string())),
        }
        // The body is not XML, so it goes through `send` without the XML
        // content type: a request built here, as `send` builds one.
        let url = self.url(href)?;
        let trusted = url
            .host_str()
            .is_some_and(|h| same_site(self.base.host_str().unwrap_or_default(), h));
        let mut refused: Option<String> = None;
        let response = loop {
            let mut request = self.http.put(url.clone()).body(body.to_string());
            let mut sent = None;
            if trusted {
                (request, sent) = self.authorize(request, refused.as_deref()).await?;
            }
            for (name, value) in &headers {
                request = request.header(*name, value);
            }
            let response = request.send().await.map_err(net)?;
            if response.status() == StatusCode::UNAUTHORIZED
                && trusted
                && refused.is_none()
                && let Some(token) = sent
            {
                refused = Some(token);
                continue;
            }
            if response.status() == StatusCode::UNAUTHORIZED && trusted && sent.is_some() {
                self.refused_again();
            }
            break response;
        };
        let status = response.status();
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|e| e.to_str().ok())
            .map(entity_tag);
        // Where the server put it, in the form a listing gives its hrefs.
        let location = response
            .headers()
            .get("Location")
            .and_then(|l| l.to_str().ok())
            .and_then(|l| url.join(l).ok())
            .filter(|l| l.host_str() == url.host_str())
            .map(|l| canonical_href(l.as_str()));
        // The body of a success is never read, and what explains a failure
        // is a few lines at the start.
        let text = if status.is_success() {
            String::new()
        } else {
            read_prefix(response, ERROR_BYTES).await
        };
        check(Answer {
            url,
            status,
            etag: etag.clone(),
            retry_after: None,
            dav: None,
            body: text,
        })?;
        Ok((etag, location))
    }

    async fn delete(&self, href: &str, etag: Option<&str>) -> Result<(), DavError> {
        let headers: Vec<(&str, String)> = etag
            .map(|e| ("If-Match", entity_tag(e)))
            .into_iter()
            .collect();
        self.send("DELETE", href, None, None, &headers)
            .await
            .map(drop)
    }

    async fn find_uid(&self, collection: &str, uid: &str) -> Result<Option<Fetched>, DavError> {
        let found = self
            .multistatus("REPORT", collection, "1", body::uid_query(uid))
            .await?;
        let asked = self.url(collection)?;
        // A CalDAV text-match finds the UID as a substring (RFC 4791
        // section 9.7.5), so "12345" also matches "order-12345@shop".
        Ok(found.responses.into_iter().find_map(|r| {
            let body = r
                .props
                .calendar_data
                .filter(|data| crate::ical::holds_uid(data, uid))?;
            Some(Fetched {
                etag: r.props.etag.unwrap_or_default(),
                body,
                href: absolute(&asked, &r.href),
            })
        }))
    }

    async fn auto_schedule(&self, at: Option<&str>) -> Result<bool, DavError> {
        let own = path_of(self.base.as_str());
        let answer = self
            .send("OPTIONS", at.unwrap_or(&own), None, None, &[])
            .await?;
        Ok(answer.dav.is_some_and(|header| {
            header
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("calendar-auto-schedule"))
        }))
    }

    fn host(&self) -> &str {
        self.base.host_str().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::read_prefix;

    #[tokio::test]
    async fn a_long_answer_is_read_only_as_far_as_the_limit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500).set_body_bytes(vec![b'x'; 5 << 20]))
            .mount(&server)
            .await;
        let response = reqwest::get(server.uri()).await.unwrap();
        let kept = read_prefix(response, 64 << 10).await;
        assert_eq!(kept.len(), 64 << 10);
    }

    #[tokio::test]
    async fn a_short_answer_is_read_whole() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500).set_body_string("nope"))
            .mount(&server)
            .await;
        let response = reqwest::get(server.uri()).await.unwrap();
        assert_eq!(read_prefix(response, 64 << 10).await, "nope");
    }
}

#[cfg(test)]
mod etag_tests {
    use super::{entity_tag, same_etag};

    #[test]
    fn a_bare_tag_is_quoted_and_a_quoted_or_weak_one_is_kept() {
        assert_eq!(entity_tag("1-2-3"), "\"1-2-3\"");
        assert_eq!(entity_tag("\"1-2-3\""), "\"1-2-3\"");
        assert_eq!(entity_tag(" W/\"x\" "), "W/\"x\"");
        assert!(same_etag("1-2-3", "\"1-2-3\""));
        assert!(!same_etag("W/\"x\"", "\"x\""));
    }
}
