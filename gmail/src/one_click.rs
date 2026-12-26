//! Leaving a mailing list with one request, as RFC 8058 has it.
//!
//! The sender names the address, so the request goes to no computer on the
//! person's own network: not by address, not by a name that leads there,
//! and not by a redirect.

use std::net::IpAddr;
use std::time::Duration;

use mailrs_domain::net::is_local_ip;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Host;

use crate::OneClickError;

/// Leaves a mailing list the RFC 8058 way: one POST to the list's https
/// unsubscribe link. It is not a Gmail call, so it carries no token, and
/// a failure names the list's server rather than Gmail.
pub async fn one_click_unsubscribe(url: &str) -> Result<(), OneClickError> {
    post(url, is_local_ip).await
}

/// Which addresses the request may not go to.
type Refuse = fn(IpAddr) -> bool;

async fn post(url: &str, refuse: Refuse) -> Result<(), OneClickError> {
    // An address in place of a name never reaches the resolver.
    let written = match url::Url::parse(url).ok().as_ref().and_then(url::Url::host) {
        Some(Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
        _ => None,
    };
    if written.is_some_and(refuse) {
        return Err(OneClickError::unreachable(url, LocalAddress));
    }
    // A redirect would let the sender point the app at an address on the
    // person's own network, so none is followed.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        // A proxy would look the name up itself, out of the guard's sight.
        .no_proxy()
        .dns_resolver(Guard { refuse })
        .build()
        .map_err(|e| OneClickError::unreachable(url, e))?;
    let response = client
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("List-Unsubscribe=One-Click")
        .send()
        .await
        .map_err(|e| OneClickError::unreachable(url, e))?;
    let status = response.status();
    // 301 to 303 answer a post that was taken by naming a page to show, as
    // many lists do. 307 and 308 ask for the post again somewhere else.
    if status.is_success() || matches!(status.as_u16(), 301..=303) {
        Ok(())
    } else {
        Err(OneClickError::refused(url, status.as_u16()))
    }
}

/// The resolver. It looks a name up once and hands the client the addresses
/// it checked, so a second lookup cannot answer differently.
struct Guard {
    refuse: Refuse,
}

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let refuse = self.refuse;
        Box::pin(async move {
            let found: Vec<_> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            // One local address is enough to refuse: the connection could
            // try any of them.
            if found.iter().any(|address| refuse(address.ip())) {
                return Err(Box::new(LocalAddress) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the unsubscribe link leads to this computer or the local network")]
struct LocalAddress;

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    /// A sender's link to something on the person's own network reaches
    /// nothing, by address or by name.
    #[tokio::test]
    async fn a_one_click_post_never_goes_to_the_local_network() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let port = server.address().port();
        for host in ["127.0.0.1", "[::1]", "[::ffff:127.0.0.1]", "localhost"] {
            let err = one_click_unsubscribe(&format!("http://{host}:{port}/u/1"))
                .await
                .unwrap_err();
            assert!(
                matches!(err, OneClickError::Unreachable { .. }),
                "{host}: {err:?}"
            );
        }
    }

    /// A name is looked up, and a list's own server still answers.
    #[tokio::test]
    async fn a_one_click_post_finds_a_server_by_its_name() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        let url = format!("http://localhost:{}/u/1", server.address().port());
        post(&url, |_| false).await.unwrap();
    }

    #[tokio::test]
    async fn one_click_unsubscribe_posts_the_form() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/u/1"))
            .and(body_string_contains("List-Unsubscribe=One-Click"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        post(&format!("{}/u/1", server.uri()), |_| false)
            .await
            .unwrap();
    }

    /// Many lists take the post and answer with the address of a page that says
    /// so. The page is not fetched.
    #[tokio::test]
    async fn a_one_click_post_answered_with_a_page_to_see_is_done() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/u/1"))
            .respond_with(ResponseTemplate::new(303).insert_header("Location", "/goodbye"))
            .mount(&server)
            .await;
        Mock::given(path("/goodbye"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        post(&format!("{}/u/1", server.uri()), |_| false)
            .await
            .expect("the list took the post");
    }

    /// A sender's 307 to an address on the person's own network is not followed.
    #[tokio::test]
    async fn a_one_click_post_follows_no_redirect() {
        let server = MockServer::start().await;
        let elsewhere = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/u/1"))
            .respond_with(
                ResponseTemplate::new(307)
                    .insert_header("Location", format!("{}/inside", elsewhere.uri())),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&elsewhere)
            .await;
        let err = post(&format!("{}/u/1", server.uri()), |_| false)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                OneClickError::Refused { status: 307, .. }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_one_click_refusal_names_the_lists_server_and_its_answer() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        let err = post(&format!("{}/u/1", server.uri()), |_| false)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            OneClickError::Refused {
                host: "127.0.0.1".to_string(),
                status: 404,
            }
        );
    }
}
