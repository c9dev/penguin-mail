//! Fetching a published calendar: validators, redirects, the size limit
//! and the refusal of local addresses.

use std::net::SocketAddr;
use std::sync::Arc;

use mailrs_dav::DavError;
use mailrs_dav::feed::{Answer, Fetcher, Lookup, Validators};
use wiremock::matchers::{header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";

/// Every name answers with `ip`, so a test never reaches the network.
fn answering(ip: &'static str) -> Lookup {
    Arc::new(move |_| Box::pin(async move { Ok(vec![SocketAddr::new(ip.parse().unwrap(), 0)]) }))
}

#[tokio::test]
async fn a_304_answers_unchanged_and_the_validators_go_out() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("if-none-match", "\"v1\""))
        .and(wiremock::matchers::header_exists("if-modified-since"))
        .respond_with(ResponseTemplate::new(304))
        // Matches only when both stored validators go out, and exactly once.
        .expect(1)
        .mount(&server)
        .await;
    let seen = Validators {
        etag: Some("\"v1\"".into()),
        last_modified: Some("Mon, 01 Jan 2026 00:00:00 GMT".into()),
    };
    let link = format!("{}/c.ics", server.uri());
    let got = Fetcher::system().fetch(&link, &seen).await.unwrap();
    assert_eq!(got, Answer::Unchanged);
}

#[tokio::test]
async fn a_body_comes_back_with_its_validators() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"v2\"")
                .set_body_string(ICS),
        )
        .mount(&server)
        .await;
    let link = format!("{}/c.ics", server.uri());
    match Fetcher::system()
        .fetch(&link, &Validators::default())
        .await
        .unwrap()
    {
        Answer::Body { text, validators } => {
            assert_eq!(text, ICS);
            assert_eq!(validators.etag.as_deref(), Some("\"v2\""));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn more_than_five_redirects_are_refused() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/again"))
        .mount(&server)
        .await;
    let link = format!("{}/c.ics", server.uri());
    let err = Fetcher::system().fetch(&link, &Validators::default()).await;
    assert!(err.is_err(), "{err:?}");
    assert!(server.received_requests().await.unwrap().len() <= 6);
}

#[tokio::test]
async fn a_body_over_the_limit_is_refused() {
    let server = MockServer::start().await;
    let big = "x".repeat(mailrs_dav::MOST_FEED_BYTES + 1);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(big))
        .mount(&server)
        .await;
    let link = format!("{}/c.ics", server.uri());
    let err = Fetcher::system().fetch(&link, &Validators::default()).await;
    assert!(matches!(err, Err(DavError::TooLarge(_))), "{err:?}");
}

#[tokio::test]
async fn a_name_that_leads_to_a_private_address_is_refused_unless_typed() {
    // The redirect goes to a host the lookup maps to a private address.
    let server = MockServer::start().await;
    let port = server.address().port();
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("http://other.example:{port}/x")),
        )
        .mount(&server)
        .await;
    let lookup: Lookup = Arc::new(|name| {
        Box::pin(async move {
            let ip = if name == "typed.example" {
                "127.0.0.1"
            } else {
                "10.0.0.7"
            };
            Ok(vec![SocketAddr::new(ip.parse().unwrap(), 0)])
        })
    });
    let link = format!("http://typed.example:{port}/c.ics");
    let err = Fetcher::with_lookup(lookup)
        .fetch(&link, &Validators::default())
        .await;
    assert!(matches!(err, Err(DavError::Forbidden(_))), "{err:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_host_the_person_typed_may_be_local() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ICS))
        .mount(&server)
        .await;
    let link = format!("http://pinned.invalid:{}/c.ics", server.address().port());
    let got = Fetcher::with_lookup(answering("127.0.0.1"))
        .fetch(&link, &Validators::default())
        .await;
    assert!(matches!(got, Ok(Answer::Body { .. })), "{got:?}");
}

#[tokio::test]
async fn a_link_that_is_not_a_calendar_scheme_is_refused() {
    let err = Fetcher::system()
        .fetch("ftp://example.com/c.ics", &Validators::default())
        .await;
    assert!(matches!(err, Err(DavError::Invalid(_))));
}
