//! DavClient against wiremock serving the shapes iCloud, Fastmail,
//! Radicale and Nextcloud answer with.

use mailrs_dav::{DavApi, DavClient, DavError, Kind, Login, Precondition};
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn multistatus(body: String) -> ResponseTemplate {
    ResponseTemplate::new(207)
        .insert_header("Content-Type", "application/xml; charset=utf-8")
        .set_body_string(body)
}

fn client(server: &MockServer) -> DavClient {
    client_of(server, Kind::Calendar)
}

fn client_of(server: &MockServer, kind: Kind) -> DavClient {
    DavClient::over(
        url::Url::parse(&server.uri()).unwrap(),
        kind,
        Login::new("me", "pw"),
    )
    .unwrap()
}

#[tokio::test]
async fn a_principal_on_one_host_finds_its_home_on_another_of_the_same_domain() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(multistatus(fixture("icloud-principal.xml")))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/1234567890/principal/"))
        .respond_with(multistatus(fixture("icloud-homes.xml")))
        .mount(&server)
        .await;
    let homes = client(&server).homes().await.unwrap();
    assert_eq!(homes.principal, "/1234567890/principal/");
    assert_eq!(
        homes.calendar_homes.first().map(String::as_str),
        Some("https://p12-caldav.icloud.com:443/1234567890/calendars/")
    );
    assert!(
        homes.addresses.is_empty(),
        "a principal that names no address has none"
    );
}

#[tokio::test]
async fn the_homes_name_the_addresses_the_principal_goes_by() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(multistatus(fixture("icloud-principal.xml").replace(
            "/1234567890/principal/",
            "/remote.php/dav/principals/users/robin/",
        )))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/remote.php/dav/principals/users/robin/"))
        .and(body_string_contains("calendar-user-address-set"))
        .respond_with(multistatus(fixture("nextcloud-homes.xml")))
        .mount(&server)
        .await;
    let homes = client(&server).homes().await.unwrap();
    assert_eq!(homes.addresses, ["robin@example.org"]);
    assert!(
        homes
            .calendar_homes
            .first()
            .is_some_and(|home| home.ends_with("/remote.php/dav/calendars/robin/"))
    );
}

#[tokio::test]
async fn collections_leave_out_the_home_and_lists_without_events() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/calendars/user/me@fastmail.com/"))
        .and(header("Depth", "1"))
        .respond_with(multistatus(fixture("fastmail-collections.xml")))
        .mount(&server)
        .await;
    let found = client(&server)
        .collections("/dav/calendars/user/me@fastmail.com/", Kind::Calendar)
        .await
        .unwrap();
    let names: Vec<&str> = found.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Personal", "Shared with me"]);
    assert_eq!(found[0].color.as_deref(), Some("#3a87ad"));
    assert!(found[0].can_write && !found[1].can_write);
    assert!(found[0].sync);
}

#[tokio::test]
async fn a_sync_report_splits_changes_removals_and_a_truncation() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/me/work/"))
        .respond_with(multistatus(fixture("radicale-sync.xml")))
        .mount(&server)
        .await;
    let synced = client(&server).sync("/me/work/", "").await.unwrap();
    assert_eq!(synced.changed.len(), 1);
    assert_eq!(
        synced.removed,
        [format!("{}/me/work/gone.ics", server.uri())]
    );
    assert!(synced.more);
    assert_eq!(synced.token, "http://radicale.org/ns/sync/abc");
}

/// RFC 6578 puts a deleted member's 404 on the response. Some servers put
/// it on the properties instead, or answer 410.
#[tokio::test]
async fn a_sync_report_reads_a_deletion_however_the_server_writes_it() {
    let server = MockServer::start().await;
    let xml = "<d:multistatus xmlns:d=\"DAV:\">\
         <d:response><d:href>/cal/work/a.ics</d:href><d:propstat><d:prop><d:getetag/></d:prop>\
         <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response>\
         <d:response><d:href>/cal/work/b.ics</d:href><d:status>HTTP/1.1 410 Gone</d:status></d:response>\
         <d:response><d:href>/cal/work/c.ics</d:href><d:propstat><d:prop><d:getetag/></d:prop>\
         <d:status>HTTP/1.1 403 Forbidden</d:status></d:propstat></d:response>\
         <d:sync-token>t2</d:sync-token></d:multistatus>";
    Mock::given(method("REPORT"))
        .respond_with(multistatus(xml.into()))
        .mount(&server)
        .await;
    let synced = client(&server).sync("/cal/work/", "t1").await.unwrap();
    assert!(synced.changed.is_empty());
    assert_eq!(
        synced.removed,
        ["a", "b"].map(|n| format!("{}/cal/work/{n}.ics", server.uri()))
    );
}

#[tokio::test]
async fn a_refused_token_is_invalid_sync_token() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_string(r#"<D:error xmlns:D="DAV:"><D:valid-sync-token/></D:error>"#),
        )
        .mount(&server)
        .await;
    let refused = client(&server).sync("/me/work/", "old").await.unwrap_err();
    assert!(matches!(refused, DavError::InvalidSyncToken), "{refused:?}");
}

#[tokio::test]
async fn a_put_sends_if_match_and_answers_the_new_etag() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/me/work/a.ics"))
        .and(header("If-Match", "\"1\""))
        .respond_with(ResponseTemplate::new(204).insert_header("ETag", "\"2\""))
        .mount(&server)
        .await;
    let etag = client(&server)
        .put(
            "/me/work/a.ics",
            "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
            Kind::Calendar,
            Precondition::Match("\"1\"".into()),
        )
        .await
        .unwrap();
    assert_eq!(etag.as_deref(), Some("\"2\""));
}

/// Open-Xchange (mailbox.org) lists a bare `getetag` and quotes the PUT's.
#[tokio::test]
async fn a_bare_listed_etag_is_sent_back_quoted_and_a_quoted_or_weak_one_is_kept() {
    let listing = r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response>
<D:href>/me/work/a.ics</D:href><D:propstat><D:prop><D:getetag>5-7-1700</D:getetag></D:prop>
<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#;
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .respond_with(multistatus(listing.into()))
        .mount(&server)
        .await;
    for (sent, wired) in [
        ("5-7-1700", "\"5-7-1700\""),
        ("\"5-7-1700\"", "\"5-7-1700\""),
        ("W/\"x\"", "W/\"x\""),
    ] {
        Mock::given(method("PUT"))
            .and(path("/me/work/a.ics"))
            .and(header("If-Match", wired))
            .respond_with(ResponseTemplate::new(204).insert_header("ETag", "9-8"))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server);
        let listed = c.members("/me/work/", Kind::Calendar, None).await.unwrap();
        assert_eq!(listed[0].etag, "\"5-7-1700\"");
        let answered = c
            .put(
                "/me/work/a.ics",
                "x",
                Kind::Calendar,
                Precondition::Match(sent.into()),
            )
            .await
            .unwrap();
        assert_eq!(answered.as_deref(), Some("\"9-8\""));
        server.reset().await;
        Mock::given(method("REPORT"))
            .respond_with(multistatus(listing.into()))
            .mount(&server)
            .await;
    }
}

#[tokio::test]
async fn a_stale_etag_is_changed_and_a_bad_password_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(412))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let c = client(&server);
    assert!(matches!(
        c.put("/a.ics", "x", Kind::Calendar, Precondition::NoneMatch)
            .await,
        Err(DavError::Changed)
    ));
    assert!(matches!(
        c.delete("/a.ics", None).await,
        Err(DavError::Unauthorized)
    ));
}

#[tokio::test]
async fn a_multiget_names_what_went() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .respond_with(multistatus(fixture("nextcloud-multiget.xml")))
        .mount(&server)
        .await;
    let hrefs = vec![
        "/cal/work/a.ics".to_string(),
        "/cal/work/b.ics".into(),
        "/cal/work/gone.ics".into(),
    ];
    let fetched = client(&server)
        .fetch("/cal/work/", Kind::Calendar, &hrefs)
        .await
        .unwrap();
    assert_eq!(fetched.found.len(), 2);
    assert!(fetched.found[0].body.contains("BEGIN:VEVENT"));
    assert_eq!(
        fetched.gone,
        [format!("{}/cal/work/gone.ics", server.uri())]
    );
}

#[tokio::test]
async fn a_multiget_reports_the_resource_it_left_out_for_size() {
    let server = MockServer::start().await;
    let big = "x".repeat(mailrs_dav::MOST_RESOURCE_BYTES + 1);
    let xml = format!(
        "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">\
         <d:response><d:href>/cal/work/big.ics</d:href><d:propstat><d:prop>\
         <d:getetag>\"1\"</d:getetag><c:calendar-data>{big}</c:calendar-data>\
         </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
         </d:multistatus>"
    );
    Mock::given(method("REPORT"))
        .respond_with(multistatus(xml))
        .mount(&server)
        .await;
    let got = client(&server)
        .fetch("/cal/work/", Kind::Calendar, &["/cal/work/big.ics".into()])
        .await
        .unwrap();
    assert!(got.found.is_empty());
    assert!(got.too_large[0].ends_with("/cal/work/big.ics"));
}

#[tokio::test]
async fn an_answer_past_the_limit_is_refused_without_reading_it_whole() {
    let server = MockServer::start().await;
    let huge = "x".repeat(mailrs_dav::MOST_BYTES + 1);
    Mock::given(method("PROPFIND"))
        .respond_with(ResponseTemplate::new(207).set_body_string(huge))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server).state("/cal/").await,
        Err(DavError::TooLarge(_))
    ));
}

#[test]
fn the_host_of_an_address_is_lower_case_and_alone() {
    assert_eq!(
        mailrs_dav::host_of("https://Cloud.Example.org:8443/remote.php/dav/").as_deref(),
        Some("cloud.example.org")
    );
    assert_eq!(
        mailrs_dav::host_of("https://robin@cloud.example.org/").as_deref(),
        Some("cloud.example.org")
    );
    assert_eq!(mailrs_dav::host_of("not an address"), None);
    assert_eq!(mailrs_dav::host_of("mailto:me@example.org"), None);
}

#[test]
fn one_server_is_one_scheme_host_port_and_path() {
    let nextcloud = "https://home.example.org/remote.php/dav/";
    assert!(
        mailrs_dav::same_address(nextcloud, "https://Home.Example.org/remote.php/dav"),
        "case of the host, and the last slash"
    );
    assert!(
        mailrs_dav::same_address("https://home.example.org/", "https://home.example.org:443/"),
        "the port https goes to anyway"
    );
    assert!(
        !mailrs_dav::same_address(nextcloud, "https://home.example.org:5232/"),
        "another port"
    );
    assert!(
        !mailrs_dav::same_address(nextcloud, "https://home.example.org/"),
        "another path"
    );
    assert!(!mailrs_dav::same_address(
        "not an address",
        "not an address"
    ));
}

#[test]
fn a_plain_http_context_is_refused() {
    assert!(
        DavClient::new(
            "http://dav.example.org/",
            Kind::Calendar,
            Login::new("me", "pw")
        )
        .is_err()
    );
}

#[test]
fn the_password_follows_a_redirect_only_within_the_domain() {
    use mailrs_dav::client::same_site;
    assert!(same_site("caldav.icloud.com", "p12-caldav.icloud.com"));
    assert!(!same_site("dav.example.org", "dav.example.net"));
    assert!(!same_site("example.co.uk", "other.co.uk"));
}
#[tokio::test]
async fn a_range_query_names_both_ends() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .and(body_string_contains(
            r#"<C:time-range start="20261101T000000Z" end="20261201T000000Z"/>"#,
        ))
        .respond_with(multistatus(fixture("radicale-sync.xml")))
        .mount(&server)
        .await;
    let from = 1_793_491_200_000; // 2026-11-01T00:00:00Z
    let to = from + 30 * 86_400_000;
    let found = client(&server)
        .members("/cal/work/", Kind::Calendar, Some((from, to)))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn the_dav_header_says_whether_the_server_schedules() {
    let server = MockServer::start().await;
    Mock::given(method("OPTIONS"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("DAV", "1, 3, calendar-access, calendar-auto-schedule"),
        )
        .mount(&server)
        .await;
    assert!(client(&server).auto_schedule(None).await.unwrap());
    let plain = MockServer::start().await;
    Mock::given(method("OPTIONS"))
        .respond_with(ResponseTemplate::new(200).insert_header("DAV", "1, calendar-access"))
        .mount(&plain)
        .await;
    assert!(!client(&plain).auto_schedule(None).await.unwrap());

    // Nextcloud says that it schedules on its calendars, and not at the
    // address a person types for it.
    let nextcloud = MockServer::start().await;
    Mock::given(method("OPTIONS"))
        .and(path("/remote.php/dav/calendars/robin/personal/"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("DAV", "1, 3, calendar-access, calendar-auto-schedule"),
        )
        .mount(&nextcloud)
        .await;
    Mock::given(method("OPTIONS"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).insert_header("DAV", "1, 3, nc-paginate"))
        .mount(&nextcloud)
        .await;
    assert!(!client(&nextcloud).auto_schedule(None).await.unwrap());
    assert!(
        client(&nextcloud)
            .auto_schedule(Some("/remote.php/dav/calendars/robin/personal/"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_resource_past_the_limit_is_not_put() {
    let server = MockServer::start().await;
    let big = "x".repeat(mailrs_dav::MOST_RESOURCE_BYTES + 1);
    let refused = client(&server)
        .put("/a.ics", &big, Kind::Calendar, Precondition::NoneMatch)
        .await;
    assert!(matches!(refused, Err(DavError::TooLarge(_))), "{refused:?}");
}

#[tokio::test]
async fn a_multiget_asks_for_fifty_at_a_time() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .respond_with(multistatus("<d:multistatus xmlns:d=\"DAV:\"/>".into()))
        .expect(2)
        .mount(&server)
        .await;
    let hrefs: Vec<String> = (0..51).map(|n| format!("/cal/work/{n}.ics")).collect();
    assert!(
        client(&server)
            .fetch("/cal/work/", Kind::Calendar, &hrefs)
            .await
            .unwrap()
            .found
            .is_empty()
    );
}

#[tokio::test]
async fn a_multiget_names_each_resource_by_its_path() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .and(body_string_contains("<D:href>/cal/work/a%20b.ics</D:href>"))
        .respond_with(multistatus("<d:multistatus xmlns:d=\"DAV:\"/>".into()))
        .expect(1)
        .mount(&server)
        .await;
    let href = format!("{}/cal/work/a b.ics", server.uri());
    client(&server)
        .fetch("/cal/work/", Kind::Calendar, &[href])
        .await
        .unwrap();
}

fn is_send<T: Send>(_: T) {}

#[test]
fn every_future_a_trait_method_returns_is_send() {
    fn check<D: DavApi>(d: &D) {
        is_send(d.homes());
        is_send(d.collections("/", Kind::Calendar));
        is_send(d.state("/"));
        is_send(d.sync("/", ""));
        is_send(d.members("/", Kind::Calendar, None));
        is_send(d.fetch("/", Kind::Calendar, &[]));
        is_send(d.get("/a"));
        is_send(d.put("/a", "", Kind::Calendar, Precondition::NoneMatch));
        is_send(d.delete("/a", None));
        is_send(d.find_uid("/", "u"));
        is_send(d.auto_schedule(None));
    }
    let _ = check::<DavClient>;
    let _ = check::<mailrs_dav::fake::FakeDav>;
}

fn redirect_to(target: String) -> ResponseTemplate {
    ResponseTemplate::new(307).insert_header("Location", target.as_str())
}

#[tokio::test]
async fn a_redirect_to_another_site_is_followed_without_the_password() {
    let origin = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    let port = elsewhere.address().port();
    // The same machine under another host name, so another site.
    Mock::given(method("PROPFIND"))
        .respond_with(redirect_to(format!("http://localhost:{port}/cal/")))
        .mount(&origin)
        .await;
    Mock::given(method("PROPFIND"))
        .respond_with(multistatus(fixture("radicale-sync.xml")))
        .mount(&elsewhere)
        .await;
    client(&origin).state("/cal/").await.unwrap();
    let seen = elsewhere.received_requests().await.unwrap();
    assert_eq!(seen.len(), 1, "the client follows the redirect");
    assert!(
        !seen[0].headers.contains_key("authorization"),
        "the password left the site"
    );
}

#[tokio::test]
async fn a_redirect_within_the_site_keeps_the_password() {
    let origin = MockServer::start().await;
    let same_site = MockServer::start().await;
    let port = same_site.address().port();
    Mock::given(method("PROPFIND"))
        .respond_with(redirect_to(format!("http://127.0.0.1:{port}/cal/")))
        .mount(&origin)
        .await;
    Mock::given(method("PROPFIND"))
        .respond_with(multistatus(fixture("radicale-sync.xml")))
        .mount(&same_site)
        .await;
    client(&origin).state("/cal/").await.unwrap();
    let seen = same_site.received_requests().await.unwrap();
    assert!(seen[0].headers.contains_key("authorization"));
}

fn uid_answer(events: &[(&str, &str)]) -> String {
    let responses: String = events
        .iter()
        .map(|(href, uid)| {
            format!(
                r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getetag>"1"</d:getetag>
<c:calendar-data>BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:{uid}
DTSTART:20261101T090000Z
END:VEVENT
END:VCALENDAR
</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{responses}</d:multistatus>"#
    )
}

#[tokio::test]
async fn find_uid_ignores_an_event_whose_uid_only_contains_the_one_asked() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .respond_with(multistatus(uid_answer(&[
            ("/cal/work/order.ics", "order-12345@shop.example"),
            ("/cal/work/t.ics", "12345"),
        ])))
        .mount(&server)
        .await;
    let found = client(&server)
        .find_uid("/cal/work/", "12345")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.href, format!("{}/cal/work/t.ics", server.uri()));
}

#[tokio::test]
async fn find_uid_finds_nothing_when_only_a_longer_uid_matched() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/cal/work/"))
        .respond_with(multistatus(uid_answer(&[(
            "/cal/work/order.ics",
            "order-12345@shop.example",
        )])))
        .mount(&server)
        .await;
    assert!(
        client(&server)
            .find_uid("/cal/work/", "12345")
            .await
            .unwrap()
            .is_none()
    );
}

fn one_event_answer(href: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>{href}</d:href>
<d:propstat><d:prop><d:getetag>"1"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
<d:sync-token>t1</d:sync-token></d:multistatus>"#
    )
}

#[tokio::test]
async fn an_encoded_href_in_an_answer_comes_back_decoded() {
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(path("/me@example.test/work/"))
        .respond_with(multistatus(one_event_answer(
            "/me%40example.test/work/e1.ics",
        )))
        .mount(&server)
        .await;
    let synced = client(&server)
        .sync("/me@example.test/work/", "")
        .await
        .unwrap();
    assert_eq!(
        synced.changed[0].href,
        format!("{}/me@example.test/work/e1.ics", server.uri())
    );
}

#[tokio::test]
async fn a_request_for_an_href_with_a_space_or_an_at_sign_is_encoded_on_the_wire() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me@example.test/my%20work/a%20b.ics"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", "\"1\"")
                .set_body_string("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"),
        )
        .expect(2)
        .mount(&server)
        .await;
    let dav = client(&server);
    // The canonical form, and the server's own spelling of it, reach one URL.
    let fetched = dav.get("/me@example.test/my work/a b.ics").await.unwrap();
    dav.get("/me%40example.test/my%20work/a%20b.ics")
        .await
        .unwrap();
    assert_eq!(
        fetched.href,
        format!("{}/me@example.test/my work/a b.ics", server.uri())
    );
}

fn principal_answer(at: &str, principal: &str) -> ResponseTemplate {
    multistatus(format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>{at}</d:href>
<d:propstat><d:prop><d:current-user-principal><d:href>{principal}</d:href></d:current-user-principal></d:prop>
<d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#
    ))
}

fn homes_answer(principal: &str) -> ResponseTemplate {
    multistatus(format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:CR="urn:ietf:params:xml:ns:carddav">
<d:response><d:href>{principal}</d:href><d:propstat><d:prop>
<C:calendar-home-set><d:href>/dav/calendars/user/me/</d:href></C:calendar-home-set>
<CR:addressbook-home-set><d:href>/dav/addressbooks/user/me/</d:href></CR:addressbook-home-set>
</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#
    ))
}

/// Fastmail's shape: the host's root answers 404, and
/// `/.well-known/caldav` redirects to the DAV tree, which knows the
/// principal once the login is in.
async fn fastmail_like(server: &MockServer, service: &str, tree: &str) {
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(404))
        .mount(server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(format!("/.well-known/{service}")))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", tree))
        .mount(server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path(tree))
        .and(header("Depth", "0"))
        .respond_with(principal_answer(tree, "/dav/principals/user/me/"))
        .mount(server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/principals/user/me/"))
        .respond_with(homes_answer("/dav/principals/user/me/"))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_root_that_answers_404_finds_the_principal_through_the_well_known_url() {
    let server = MockServer::start().await;
    fastmail_like(&server, "caldav", "/dav/calendars").await;
    let homes = client_of(&server, Kind::Calendar).homes().await.unwrap();
    assert_eq!(homes.principal, "/dav/principals/user/me/");
    assert_eq!(
        homes.calendar_homes.first().map(String::as_str),
        Some("/dav/calendars/user/me/")
    );
}

#[tokio::test]
async fn an_address_book_client_asks_the_carddav_well_known_url() {
    let server = MockServer::start().await;
    fastmail_like(&server, "carddav", "/dav/addressbooks").await;
    let homes = client_of(&server, Kind::AddressBook).homes().await.unwrap();
    assert_eq!(
        homes.addressbook.as_deref(),
        Some("/dav/addressbooks/user/me/")
    );
}

#[tokio::test]
async fn the_well_known_url_gets_the_password_on_the_same_site() {
    let server = MockServer::start().await;
    fastmail_like(&server, "caldav", "/dav/calendars").await;
    client_of(&server, Kind::Calendar).homes().await.unwrap();
    let seen = server.received_requests().await.unwrap();
    let tree = seen
        .iter()
        .find(|r| r.url.path() == "/dav/calendars")
        .expect("the redirect was followed");
    assert!(tree.headers.contains_key("authorization"));
}

#[tokio::test]
async fn a_refused_login_at_the_well_known_url_is_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/.well-known/caldav"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", "/dav/calendars"))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/calendars"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let refused = client(&server).homes().await.unwrap_err();
    assert!(matches!(refused, DavError::Unauthorized), "{refused:?}");
}

#[tokio::test]
async fn a_root_without_a_principal_tries_the_well_known_url() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(multistatus(r#"<d:multistatus xmlns:d="DAV:"/>"#.into()))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/.well-known/caldav"))
        .respond_with(principal_answer(
            "/.well-known/caldav",
            "/dav/principals/user/me/",
        ))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/principals/user/me/"))
        .respond_with(homes_answer("/dav/principals/user/me/"))
        .mount(&server)
        .await;
    assert!(
        !client(&server)
            .homes()
            .await
            .unwrap()
            .calendar_homes
            .is_empty()
    );
}

#[tokio::test]
async fn a_root_that_answers_501_tries_the_well_known_url() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(501))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/.well-known/caldav"))
        .respond_with(principal_answer(
            "/.well-known/caldav",
            "/dav/principals/user/me/",
        ))
        .mount(&server)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/principals/user/me/"))
        .respond_with(homes_answer("/dav/principals/user/me/"))
        .mount(&server)
        .await;
    assert!(
        !client(&server)
            .homes()
            .await
            .unwrap()
            .calendar_homes
            .is_empty()
    );
}

#[tokio::test]
async fn a_refused_login_at_the_root_asks_nothing_more() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let refused = client(&server).homes().await.unwrap_err();
    assert!(matches!(refused, DavError::Unauthorized), "{refused:?}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn nothing_at_the_root_or_the_well_known_url_is_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("PROPFIND"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let missing = client(&server).homes().await.unwrap_err();
    assert!(matches!(missing, DavError::NotFound), "{missing:?}");
}

#[tokio::test]
async fn a_principal_on_another_host_of_the_site_is_asked_there() {
    let origin = MockServer::start().await;
    let other = MockServer::start().await;
    let port = other.address().port();
    // 127.0.0.1 and 127.0.0.1 on another port: the same site, another origin.
    let tree = format!("http://127.0.0.1:{port}/dav/calendars");
    Mock::given(method("PROPFIND"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&origin)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/.well-known/caldav"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", tree.as_str()))
        .mount(&origin)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/calendars"))
        .respond_with(principal_answer(
            "/dav/calendars",
            "/dav/principals/user/me/",
        ))
        .mount(&other)
        .await;
    Mock::given(method("PROPFIND"))
        .and(path("/dav/principals/user/me/"))
        .respond_with(homes_answer("/dav/principals/user/me/"))
        .mount(&other)
        .await;
    let homes = client(&origin).homes().await.unwrap();
    assert_eq!(
        homes.principal,
        format!("http://127.0.0.1:{port}/dav/principals/user/me/")
    );
    assert_eq!(
        homes.calendar_homes,
        vec![format!("http://127.0.0.1:{port}/dav/calendars/user/me/")]
    );
}

#[tokio::test]
async fn a_create_s_location_reads_like_a_listed_href() {
    // Google answers a create with a path and lists the same card as a whole URL.
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/book/new.vcf"))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("ETag", "\"1\"")
                .insert_header("Location", "/book/abc123"),
        )
        .mount(&server)
        .await;
    let (_, location) = client(&server)
        .put_at(
            "/book/new.vcf",
            "BEGIN:VCARD\r\nEND:VCARD\r\n",
            Kind::AddressBook,
            Precondition::NoneMatch,
        )
        .await
        .unwrap();
    assert_eq!(location, Some(format!("{}/book/abc123", server.uri())));
}

#[tokio::test]
async fn sync_collection_sends_depth_one_only_where_asked() {
    let answer = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:sync-token>t2</d:sync-token></d:multistatus>"#;
    let server = MockServer::start().await;
    Mock::given(method("REPORT"))
        .and(header("Depth", "1"))
        .respond_with(ResponseTemplate::new(207).set_body_string(answer))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("REPORT"))
        .respond_with(ResponseTemplate::new(207).set_body_string(answer))
        .expect(1)
        .mount(&server)
        .await;
    // Google's CardDAV: changes come only with Depth: 1.
    let google = client_of(&server, Kind::AddressBook).with_sync_depth_one();
    assert_eq!(google.sync("/book/", "t1").await.unwrap().token, "t2");
    // Others: sabre/dav refuses any depth but 0, so none is sent.
    let plain = client_of(&server, Kind::AddressBook);
    assert_eq!(plain.sync("/book/", "t1").await.unwrap().token, "t2");
}

/// Fifty contacts with photos pass the limit on one answer: the batch is
/// split until each part fits, and every card arrives.
#[tokio::test]
async fn a_batch_too_large_for_one_answer_is_asked_for_in_halves() {
    let server = MockServer::start().await;
    let card = "x".repeat(700 * 1024);
    Mock::given(method("REPORT"))
        .and(path("/card/book/"))
        .respond_with(move |request: &wiremock::Request| {
            let asked = String::from_utf8_lossy(&request.body).into_owned();
            let responses: String = asked
                .split("<D:href>")
                .skip(1)
                .filter_map(|part| part.split("</D:href>").next())
                .map(|href| {
                    format!(
                        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>\
                         <d:getetag>\"1\"</d:getetag><card:address-data>{card}</card:address-data>\
                         </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                    )
                })
                .collect();
            multistatus(format!(
                "<d:multistatus xmlns:d=\"DAV:\" xmlns:card=\"urn:ietf:params:xml:ns:carddav\">{responses}</d:multistatus>"
            ))
        })
        .mount(&server)
        .await;
    let hrefs: Vec<String> = (0..8).map(|n| format!("/card/book/{n}.vcf")).collect();
    let got = client_of(&server, Kind::AddressBook)
        .fetch("/card/book/", Kind::AddressBook, &hrefs)
        .await
        .unwrap();
    assert_eq!(got.found.len(), 8);
    assert!(got.too_large.is_empty());
}
