//! A change held on its Undo toast while the create of the same new event
//! is on its way. The provider names the event itself, so the held change
//! has to follow the new id.

use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::calendar::series::Step;
use mailrs_domain::calendar::{Access, Calendar, Event};
use mailrs_store::calendar as store;

use super::{Connected, Harness, harness};
use crate::calendar_copy::{CalendarCopy, Held, new_event_id};
use crate::settings::Permitted;

const NOW: i64 = 1_790_000_000_000;

fn copy(h: &Harness) -> CalendarCopy<Connected> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    CalendarCopy::new(Arc::new(Connected(connected)), h.db.clone())
}

fn dentist(id: &str, title: &str) -> Event {
    Event {
        calendar: "primary".into(),
        id: id.into(),
        title: title.into(),
        zone: "UTC".into(),
        start: NOW,
        end: NOW + 3_600_000,
        busy: true,
        ..Event::default()
    }
}

/// A new event queued, its create held at the provider, and an edit of it
/// held on its Undo toast. Answers once the create has finished.
async fn edit_held_during_a_create(h: &Harness) -> (CalendarCopy<Connected>, Held, String) {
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
    h.fake.assign_event_ids(true);
    let copy = copy(h);
    copy.refresh(h.account_id, NOW).await.unwrap();
    let id = new_event_id();
    copy.save(h.account_id, dentist(&id, "Dentist"))
        .await
        .unwrap();
    let mut create = h.fake.hold("calendar.events.insert");
    let account_id = h.account_id;
    let send = copy.send(account_id);
    let edit = async {
        create.entered().await;
        let held = copy
            .hold(account_id, vec![Step::Save(dentist(&id, "Dentist, moved"))])
            .await
            .unwrap();
        create.release();
        match held {
            Permitted::Done(held) => held,
            other => panic!("the account may change its calendar: {other:?}"),
        }
    };
    let (sent, held) = tokio::join!(send, edit);
    assert!(sent.unwrap().is_empty());
    (copy, held, id)
}

async fn rows(h: &Harness) -> Vec<(String, String, bool)> {
    let account = h.account_id;
    h.db.read(move |c| {
        let mut stmt = c.prepare(
            "SELECT id, title, pending FROM events WHERE account_id = ?1 AND calendar = 'primary' ORDER BY id",
        )?;
        let rows = stmt
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn an_edit_held_while_its_create_lands_goes_to_the_id_the_provider_gave() {
    let h = harness().await;
    let (copy, held, local) = edit_held_during_a_create(&h).await;
    copy.commit(held).await.unwrap();
    assert!(copy.send(h.account_id).await.unwrap().is_empty());

    let on_google = h.fake.with(|s| s.calendar_events.clone());
    assert_eq!(on_google.len(), 1, "one event, not a second create");
    assert_eq!(on_google[0].title, "Dentist, moved");
    assert_ne!(on_google[0].id, local);
    let kept = rows(&h).await;
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        kept[0],
        (on_google[0].id.clone(), "Dentist, moved".into(), false)
    );
    let account = h.account_id;
    assert!(
        h.db.read(move |c| store::queued(c, account))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn undo_after_the_create_landed_leaves_the_event_as_created_and_no_ghost() {
    let h = harness().await;
    let (copy, held, local) = edit_held_during_a_create(&h).await;
    copy.revert(held).await.unwrap();

    let on_google = h.fake.with(|s| s.calendar_events.clone());
    assert_eq!(on_google.len(), 1);
    assert_eq!(on_google[0].title, "Dentist");
    let kept = rows(&h).await;
    assert_eq!(
        kept,
        [(on_google[0].id.clone(), "Dentist".into(), false)],
        "no row under {local}"
    );
    assert!(copy.send(h.account_id).await.unwrap().is_empty());
    assert_eq!(h.fake.with(|s| s.calendar_events.len()), 1);
}
