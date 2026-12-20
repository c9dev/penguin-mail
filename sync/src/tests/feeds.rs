//! Calendars subscribed to by link: the first read, a 304, a failed
//! read, read-only enforcement and unsubscribing.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use mailrs_dav::feed::{Fetcher, Lookup};
use mailrs_domain::AccountId;
use mailrs_domain::calendar::{Access, Event, Notify};
use mailrs_store::calendar as store;
use mailrs_store::{Db, feeds};
use wiremock::matchers::{header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::Connected;
use crate::calendar_copy::CalendarCopy;
use crate::calendar_copy::event_change::{Choice, EventChange, Undo};
use crate::services::Feeds;
use crate::{AccountServices, AccountSync, BackendError, SyncError};

const NOW: i64 = 1_790_000_000_000;
const FEED: &str = include_str!("../../../dav/tests/fixtures/team-feed.ics");

struct Subscribed {
    server: MockServer,
    db: Db,
    copy: CalendarCopy<Connected>,
    holder: AccountId,
    calendar: String,
    _dir: tempfile::TempDir,
}

async fn subscribed(typed_name: &str) -> Subscribed {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    let lookup: Lookup = Arc::new(|_| {
        Box::pin(async { Ok(vec![SocketAddr::new("127.0.0.1".parse().unwrap(), 0)]) })
    });
    let holder = db.write(|c| feeds::holder(c, NOW)).await.unwrap().id;
    let services = AccountServices::feeds_with(Feeds::with_fetcher(
        db.clone(),
        holder,
        Fetcher::with_lookup(lookup),
    ));
    let (sender, _events) = async_channel::unbounded();
    let sync = Arc::new(AccountSync::new(holder, services, db.clone(), sender));
    let copy = CalendarCopy::new(
        Arc::new(Connected(HashMap::from([(holder, sync)]))),
        db.clone(),
    );
    let link = format!("http://localhost:{}/team.ics", server.address().port());
    let (_, calendar) = copy.subscribe_feed(&link, typed_name, NOW).await.unwrap();
    Subscribed {
        server,
        db,
        copy,
        holder,
        calendar,
        _dir: dir,
    }
}

async fn names(s: &Subscribed) -> Vec<String> {
    let (holder, calendar) = (s.holder, s.calendar.clone());
    s.db.read(move |c| {
        Ok(store::calendars(c, holder)?
            .into_iter()
            .filter(|c| c.id == calendar)
            .map(|c| c.name)
            .collect())
    })
    .await
    .unwrap()
}

async fn event_count(s: &Subscribed) -> i64 {
    let holder = s.holder;
    s.db.read(move |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM events WHERE account_id = ?1",
            [holder],
            |r| r.get(0),
        )?)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn the_first_read_stores_the_events_and_names_the_calendar_after_the_feed() {
    let s = subscribed("").await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"a\"")
                .set_body_string(FEED),
        )
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    assert_eq!(names(&s).await, ["Team schedule"]);
    assert_eq!(event_count(&s).await, 3);
    let calendars = {
        let holder = s.holder;
        s.db.read(move |c| store::calendars(c, holder))
            .await
            .unwrap()
    };
    assert_eq!(calendars[0].access, Access::Feed);
}

#[tokio::test]
async fn a_name_the_person_typed_survives_the_feeds_own() {
    let s = subscribed("Work").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(FEED))
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    assert_eq!(names(&s).await, ["Work"]);
}

#[tokio::test]
async fn a_304_keeps_the_events_and_a_failure_keeps_them_and_marks_the_calendar() {
    let s = subscribed("").await;
    // The conditional request must carry the stored ETag, and goes once.
    Mock::given(method("GET"))
        .and(header("if-none-match", "\"a\""))
        .respond_with(ResponseTemplate::new(304))
        .expect(1)
        .mount(&s.server)
        .await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"a\"")
                .set_body_string(FEED),
        )
        .expect(1)
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    assert_eq!(event_count(&s).await, 3);
    // Due again, with the validators kept: the second request is conditional.
    let holder = s.holder;
    s.db.write(move |c| {
        c.execute(
            "UPDATE feeds SET fetched_at = 0 WHERE account_id = ?1",
            [holder],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    s.copy.refresh(s.holder, NOW + 1).await.unwrap();
    assert_eq!(event_count(&s).await, 3);
    s.server.verify().await;
    // A read that fails keeps the events and marks the calendar.
    s.server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s.server)
        .await;
    s.copy.refresh_feed(s.holder, &s.calendar).await.unwrap();
    assert_eq!(event_count(&s).await, 3, "a failed read keeps the events");
    let problems = s.db.read(move |c| feeds::errors(c, holder)).await.unwrap();
    assert_eq!(problems.len(), 1);
}

#[tokio::test]
async fn a_feed_never_read_waits_out_its_retry_after_a_failure() {
    let s = subscribed("").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&s.server)
        .await;
    let _ = s.copy.refresh(s.holder, NOW).await;
    let _ = s.copy.refresh(s.holder, NOW + 1).await;
    s.server.verify().await;
}

#[tokio::test]
async fn a_whole_read_that_fails_does_not_sweep_the_events() {
    let s = subscribed("").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(FEED))
        .up_to_n_times(1)
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    assert_eq!(event_count(&s).await, 3);
    // The copy lost its token, and the link is due and answers an error.
    s.db.write(move |c| {
        c.execute("UPDATE calendars SET sync_token = NULL", [])?;
        c.execute("UPDATE feeds SET fetched_at = NULL", [])?;
        Ok(())
    })
    .await
    .unwrap();
    s.server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s.server)
        .await;
    let _ = s.copy.refresh(s.holder, NOW + 1).await;
    assert_eq!(event_count(&s).await, 3, "a failed read keeps the events");
}

#[tokio::test]
async fn a_change_to_a_subscription_is_refused() {
    let s = subscribed("").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(FEED))
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    let event = Event {
        calendar: s.calendar.clone(),
        id: "new".into(),
        title: "Mine".into(),
        zone: "UTC".into(),
        ..Event::default()
    };
    let err = s
        .copy
        .change(
            s.holder,
            EventChange::New(event),
            Choice {
                scope: None,
                notify: Notify::Nobody,
            },
            Undo::Skip,
        )
        .await;
    assert!(
        matches!(err, Err(SyncError::Backend(BackendError::Refused(_)))),
        "{err:?}"
    );
    assert_eq!(event_count(&s).await, 3);
}

#[tokio::test]
async fn unsubscribing_removes_the_calendar_and_its_events() {
    let s = subscribed("").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(FEED))
        .mount(&s.server)
        .await;
    s.copy.refresh(s.holder, NOW).await.unwrap();
    s.copy.unsubscribe(s.holder, &s.calendar).await.unwrap();
    assert_eq!(event_count(&s).await, 0);
    assert!(names(&s).await.is_empty());
}

/// Reads a real public feed, from `FEED_LIVE_URL`, into a store under
/// `FEED_LIVE_DIR`. Run by hand: `cargo test -p mailrs-sync --lib live_feed -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "talks to the network"]
async fn live_feed() {
    let (Ok(url), Ok(dir)) = (
        std::env::var("FEED_LIVE_URL"),
        std::env::var("FEED_LIVE_DIR"),
    ) else {
        return;
    };
    let db = Db::open(&std::path::Path::new(&dir).join("mail.db")).unwrap();
    let holder = db.write(|c| feeds::holder(c, NOW)).await.unwrap().id;
    let services = AccountServices::feeds(db.clone(), holder);
    let (sender, _events) = async_channel::unbounded();
    let sync = Arc::new(AccountSync::new(holder, services, db.clone(), sender));
    let copy = CalendarCopy::new(
        Arc::new(Connected(HashMap::from([(holder, sync)]))),
        db.clone(),
    );
    let now = crate::now_millis();
    let (_, calendar) = copy.subscribe_feed(&url, "", now).await.unwrap();
    copy.refresh(holder, now).await.unwrap();
    let c2 = calendar.clone();
    let (name, events, error): (String, i64, Option<String>) = db
        .read(move |c| {
            let name = store::calendars(c, holder)?.remove(0).name;
            let n = c.query_row(
                "SELECT COUNT(*) FROM events WHERE account_id = ?1 AND calendar = ?2",
                rusqlite::params![holder, c2],
                |r| r.get(0),
            )?;
            Ok((name, n, feeds::errors(c, holder)?.remove(&c2)))
        })
        .await
        .unwrap();
    println!("LIVE name={name:?} events={events} error={error:?}");
    // A second read right away fetches nothing: it is not due.
    copy.refresh_feed(holder, &calendar).await.unwrap();
    assert!(events > 0 && error.is_none());
}
