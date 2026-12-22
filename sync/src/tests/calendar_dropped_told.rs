//! A queued calendar change the provider turned down is told to the
//! person, also when a later step of the same pass fails.

use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::calendar::{Access, Calendar, Event};
use mailrs_gmail::GmailError;

use super::{Connected, Harness, harness};
use crate::calendar_copy::{CalendarCopy, READ_EVERY_OPEN};

const NOW: i64 = 1_790_000_000_000;

fn copy(h: &Harness) -> CalendarCopy<Connected> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    CalendarCopy::new(Arc::new(Connected(connected)), h.db.clone())
}

fn event(id: &str) -> Event {
    Event {
        calendar: "primary".into(),
        id: id.into(),
        title: id.into(),
        zone: "UTC".into(),
        start: NOW,
        end: NOW + 3_600_000,
        busy: true,
        ..Event::default()
    }
}

/// Two events edited here. Another app then changes the first, so the
/// provider turns that edit down, and the second edit meets a dead line.
async fn two_edits_the_first_turned_down(h: &Harness) -> CalendarCopy<Connected> {
    h.fake.with(|s| {
        s.calendars = vec![Calendar {
            id: "primary".into(),
            name: "primary".into(),
            color: "#3584e4".into(),
            access: Access::Owner,
            zone: "UTC".into(),
            primary: true,
            shown: true,
            ..Calendar::default()
        }]
    });
    h.fake.put_calendar_event(event("a"));
    h.fake.put_calendar_event(event("b"));
    let copy = copy(h);
    copy.refresh(h.account_id, NOW).await.unwrap();
    for id in ["a", "b"] {
        let account = h.account_id;
        let id = id.to_string();
        let mut mine =
            h.db.read(move |c| mailrs_store::calendar::event(c, account, "primary", &id))
                .await
                .unwrap()
                .unwrap();
        mine.title = format!("{}, mine", mine.id);
        copy.save(h.account_id, mine).await.unwrap();
    }
    h.fake.put_calendar_event(Event {
        title: "Theirs".into(),
        ..event("a")
    });
    h.fake.fail_call(
        "calendar.events.patch",
        1,
        GmailError::Network("gone".into()),
    );
    copy
}

#[tokio::test]
async fn a_dropped_change_is_told_when_a_later_one_of_the_pass_fails() {
    let h = harness().await;
    let copy = two_edits_the_first_turned_down(&h).await;
    let refreshed = copy
        .refresh_due(&[h.account_id], NOW + READ_EVERY_OPEN, true)
        .await
        .unwrap();
    assert_eq!(
        refreshed.turned_down.len(),
        1,
        "{:?}",
        refreshed.turned_down
    );
    assert_eq!(refreshed.turned_down[0].event, "a");
}
#[tokio::test]
async fn a_send_that_fails_part_way_still_hands_over_what_it_dropped() {
    let h = harness().await;
    let copy = two_edits_the_first_turned_down(&h).await;
    let (told, failed) = copy.send_reporting(h.account_id).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(failed.is_some());
}
