//! Fetching a published calendar by its link. The link is the person's
//! own, but what it answers is not: the fetch refuses a name that leads to
//! this computer or the local network, and a redirect to such an address,
//! unless the person typed the address itself or `localhost`. It sends no
//! cookies and no credentials, follows a few redirects, and stops reading
//! at a size limit.

use std::error::Error;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::net::is_local_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use url::{Host, Url};

use crate::{DavError, MOST_FEED_BYTES};

const TIMEOUT: Duration = Duration::from_secs(30);
const MOST_REDIRECTS: usize = 5;

/// What the person's link must not reach, in the words an error shows.
const LOCAL_REFUSAL: &str = "this link leads to this computer or the local network";

/// What the last fetch of a feed left, sent back so the server may answer
/// that nothing changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// What a fetch brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// 304: the feed is as it was.
    Unchanged,
    Body {
        text: String,
        validators: Validators,
    },
}

type Looking = Pin<Box<dyn Future<Output = std::io::Result<Vec<SocketAddr>>> + Send>>;

/// Looks a host name up and gives back its addresses.
pub type Lookup = Arc<dyn Fn(String) -> Looking + Send + Sync>;

/// Fetches feeds. It looks each name up once, itself, and connects only to
/// what it checked, so a second lookup cannot answer differently.
pub struct Fetcher {
    lookup: Lookup,
}

impl Fetcher {
    /// A fetcher over the system's own lookup.
    pub fn system() -> Fetcher {
        Fetcher::with_lookup(Arc::new(|name: String| {
            Box::pin(async move {
                tokio::net::lookup_host((name.as_str(), 0))
                    .await
                    .map(|found| found.collect())
            })
        }))
    }

    /// A fetcher whose names are answered by `lookup`, for tests.
    pub fn with_lookup(lookup: Lookup) -> Fetcher {
        Fetcher { lookup }
    }

    /// Fetches the feed at `typed`: an `http`, `https`, `webcal` or
    /// `webcals` link. A `webcal` link is read over `https`, and over
    /// `http` only when `https` cannot connect.
    pub async fn fetch(&self, typed: &str, seen: &Validators) -> Result<Answer, DavError> {
        let (candidates, typed_host) = candidates(typed)?;
        let client = self.client(typed_host)?;
        let mut last = None;
        for url in candidates {
            match get(&client, url, seen).await {
                Err(Failed::Connect(err)) => last = Some(err),
                Err(Failed::Other(err)) => return Err(err),
                Ok(answer) => return Ok(answer),
            }
        }
        Err(last.unwrap_or_else(|| DavError::Network("no address to fetch".into())))
    }

    fn client(&self, typed_host: String) -> Result<reqwest::Client, DavError> {
        let exempt = typed_host.clone();
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MOST_REDIRECTS {
                return attempt.error("the link redirects too many times");
            }
            if !matches!(attempt.url().scheme(), "http" | "https") {
                return attempt.error("the link redirects to something other than a web page");
            }
            if literal_local(attempt.url()) && attempt.url().host_str() != Some(exempt.as_str()) {
                return attempt.error(LocalAddress);
            }
            attempt.follow()
        });
        reqwest::Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("Penguin Mail/", env!("CARGO_PKG_VERSION")))
            .redirect(policy)
            // A proxy would look the name up itself, out of the guard's sight.
            .no_proxy()
            .dns_resolver(Guard {
                lookup: Arc::clone(&self.lookup),
                typed_host,
            })
            .build()
            .map_err(|err| DavError::Network(err.to_string()))
    }
}

/// The addresses to try for `typed`, in order, and the host the person
/// typed. Credentials in the link are dropped.
fn candidates(typed: &str) -> Result<(Vec<Url>, String), DavError> {
    let refused =
        || DavError::Invalid("a calendar link starts with https://, http:// or webcal://".into());
    let url = Url::parse(typed.trim()).map_err(|_| refused())?;
    let schemes: &[&str] = match url.scheme() {
        "https" | "webcals" => &["https"],
        "http" => &["http"],
        "webcal" => &["https", "http"],
        _ => return Err(refused()),
    };
    let host = url.host_str().ok_or_else(refused)?.to_ascii_lowercase();
    let mut found = Vec::new();
    for scheme in schemes {
        // `set_scheme` refuses a change between a special and a
        // non-special scheme, so rebuild from text.
        let text = format!("{scheme}{}", &url.as_str()[url.scheme().len()..]);
        let mut next = Url::parse(&text).map_err(|_| refused())?;
        let _ = next.set_username("");
        let _ = next.set_password(None);
        found.push(next);
    }
    Ok((found, host))
}

enum Failed {
    /// The connection did not open: worth trying the next address.
    Connect(DavError),
    Other(DavError),
}

async fn get(client: &reqwest::Client, url: Url, seen: &Validators) -> Result<Answer, Failed> {
    let mut request = client.get(url).header("Accept", "text/calendar, */*;q=0.1");
    if let Some(etag) = &seen.etag {
        request = request.header(IF_NONE_MATCH, etag);
    }
    if let Some(since) = &seen.last_modified {
        request = request.header(IF_MODIFIED_SINCE, since);
    }
    let mut response = request.send().await.map_err(failed)?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Answer::Unchanged);
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
    {
        return Err(Failed::Other(DavError::Busy(None)));
    }
    if !status.is_success() {
        return Err(Failed::Other(DavError::Http {
            status: status.as_u16(),
            detail: status.canonical_reason().unwrap_or_default().to_string(),
        }));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MOST_FEED_BYTES as u64)
    {
        return Err(Failed::Other(DavError::TooLarge(MOST_FEED_BYTES)));
    }
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let validators = Validators {
        etag: header(ETAG),
        last_modified: header(LAST_MODIFIED),
    };
    // The length a server states is no limit: count what arrives.
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if body.len() + chunk.len() > MOST_FEED_BYTES {
            return Err(Failed::Other(DavError::TooLarge(MOST_FEED_BYTES)));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Answer::Body {
        // No second copy of a feed up to MOST_FEED_BYTES when it is valid UTF-8.
        text: String::from_utf8(body)
            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned()),
        validators,
    })
}

/// Sorts a failure: whether the connection could not open (so `webcal`
/// may try `http`), or the link was refused or the server answered badly.
fn failed(err: reqwest::Error) -> Failed {
    let mut chain = Vec::new();
    let mut cause: Option<&(dyn Error + 'static)> = Some(&err);
    while let Some(now) = cause {
        if now.is::<LocalAddress>() {
            return Failed::Other(DavError::Forbidden(LOCAL_REFUSAL.into()));
        }
        chain.push(now.to_string().to_ascii_lowercase());
        cause = now.source();
    }
    let text = chain.join(": ");
    let secure = ["certificate", "tls", "handshake", "ssl", "peer"]
        .iter()
        .any(|word| text.contains(word));
    if err.is_connect() && !secure {
        return Failed::Connect(DavError::Network(text));
    }
    if err.is_redirect() {
        return Failed::Other(DavError::Invalid(chain.last().cloned().unwrap_or(text)));
    }
    Failed::Other(DavError::Network(text))
}

/// Whether a link written with an address, rather than a name, names this
/// computer or a private network. A name that leads there is the guard's.
fn literal_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => is_local_ip(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_local_ip(IpAddr::V6(ip)),
        _ => false,
    }
}

/// The resolver. A name that leads to this computer or the local network
/// is refused, unless it is `localhost` as the person typed it.
struct Guard {
    lookup: Lookup,
    typed_host: String,
}

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let looking = (self.lookup)(name.as_str().to_string());
        // Only `localhost` typed as such: a name the person typed may still
        // answer a private address, which an attacker's DNS can arrange.
        // A literal address never reaches the resolver.
        let exempt =
            self.typed_host == "localhost" && name.as_str().eq_ignore_ascii_case("localhost");
        Box::pin(async move {
            let found = looking.await?;
            // One local address is enough to refuse: the connection could
            // try any of them.
            if !exempt && found.iter().any(|a| is_local_ip(a.ip())) {
                return Err(Box::new(LocalAddress) as Box<dyn Error + Send + Sync>);
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[derive(Debug)]
struct LocalAddress;

impl std::fmt::Display for LocalAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(LOCAL_REFUSAL)
    }
}

impl Error for LocalAddress {}
