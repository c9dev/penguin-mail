mod common;

use common::{db, meta, store};
use mailrs_domain::booking::{Booking, Key, Kind, Place, Source, State, Stay, Tag, Zoned, time};
use mailrs_gmail::labels::set_of as set;
use mailrs_store::threads::{self, ThreadFilter};
use mailrs_store::{bodies, bookings};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn stay(reference: &str, check_in: &str, check_out: &str, version_at: i64) -> Booking {
    let at = |text: &str| Zoned::new(time::parse(text).unwrap(), None);
    Booking {
        key: Key::new(Tag::Stay, "casadomiradouro.example", Some(reference), ""),
        kind: Kind::Stay(Stay {
            place: Place {
                name: "Casa do Miradouro".into(),
                ..Default::default()
            },
            check_in: Some(at(check_in)),
            check_out: Some(at(check_out)),
            ..Default::default()
        }),
        state: State::Confirmed,
        source: Source::Markup,
        verified: true,
        version_at,
        links: Default::default(),
        before: vec![],
    }
}

#[test]
fn a_booking_round_trips_and_a_later_save_replaces_the_one_row() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let first = stay("K7QX2M", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    let id = bookings::save(&conn, account, None, &first)
        .unwrap()
        .unwrap();
    bookings::link(&conn, account, "m1", id, 0).unwrap();
    let found = bookings::find(&conn, account, &first.key).unwrap().unwrap();
    assert_eq!((found.id, found.booking.clone()), (id, first.clone()));
    assert_eq!(
        bookings::for_message(&conn, account, "m1").unwrap().len(),
        1
    );

    let moved = stay("K7QX2M", "2026-10-17T15:00:00", "2026-10-19T11:00:00", 200);
    assert_eq!(
        bookings::save(&conn, account, Some(id), &moved).unwrap(),
        Some(id)
    );
    assert_eq!(bookings::count(&conn, account, Tag::Stay).unwrap(), 1);
    assert_eq!(
        bookings::find(&conn, account, &first.key)
            .unwrap()
            .unwrap()
            .booking,
        moved
    );

    let other = stay("OTHER", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    assert!(
        bookings::find(&conn, account, &other.key)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_booking_over_its_size_is_not_stored() {
    let (conn, account) = db();
    let mut big = stay("K7QX2M", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    if let Kind::Stay(s) = &mut big.kind {
        s.rooms = (0..2_000)
            .map(|i| format!("Room number {i} with a long description"))
            .collect();
    }
    assert_eq!(bookings::save(&conn, account, None, &big).unwrap(), None);
    assert_eq!(bookings::count(&conn, account, Tag::Stay).unwrap(), 0);
}

#[test]
fn a_thread_row_carries_the_brief_of_its_newest_booking() {
    let (conn, account) = db();
    store(
        &conn,
        &[
            meta(account, "m1", "t1", 100, &["INBOX"]),
            meta(account, "m2", "t2", 200, &["INBOX"]),
        ],
    );
    let old = stay("OLD", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    let new = stay("NEW", "2026-11-02T15:00:00", "2026-11-05T11:00:00", 300);
    for (message, booking) in [("m1", &old), ("m1", &new)] {
        let id = bookings::save(&conn, account, None, booking)
            .unwrap()
            .unwrap();
        bookings::link(&conn, account, message, id, 0).unwrap();
    }
    let rows = threads::list_threads(&conn, &ThreadFilter::unified(set("INBOX")), 0, 10).unwrap();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    let brief = row("t1").booking.expect("a mark");
    assert_eq!(brief.tag, Tag::Stay);
    assert!(brief.to_json().len() <= bookings_brief_limit());
    let newest = Some(
        time::parse("2026-11-02")
            .map(|w| mailrs_domain::booking::Day::of(w.naive.date()))
            .unwrap(),
    );
    assert!(
        matches!(brief.gist, mailrs_domain::booking::Gist::Stay { from, .. } if Some(from) == newest)
    );
    assert!(row("t2").booking.is_none());
}

fn bookings_brief_limit() -> usize {
    mailrs_domain::booking::BRIEF_LIMIT
}

#[test]
fn candidates_are_the_newest_unread_mail_outside_junk_and_sent() {
    let (conn, account) = db();
    store(
        &conn,
        &[
            meta(account, "new", "t1", 5_000, &["INBOX"]),
            meta(account, "read", "t2", 4_000, &["INBOX"]),
            meta(account, "retry", "t3", 3_000, &["INBOX"]),
            meta(account, "junk", "t4", 2_000, &["SPAM"]),
            meta(account, "sent", "t5", 1_500, &["SENT"]),
            meta(account, "old", "t6", 10, &["INBOX"]),
        ],
    );
    bookings::record(&conn, account, "read", "skip", 0, 1).unwrap();
    bookings::record(&conn, account, "retry", "retry", 1, 1).unwrap();
    let found = bookings::candidates(&conn, account, 100, 50).unwrap();
    let ids: Vec<(&str, i64)> = found.iter().map(|c| (c.id.as_str(), c.tries)).collect();
    assert_eq!(ids, [("new", 0), ("retry", 1)]);
    // The scan reaches only as far as it is told.
    assert_eq!(
        bookings::candidates(&conn, account, 100, 1).unwrap().len(),
        1
    );
}

#[test]
fn a_candidate_lists_the_files_of_a_stored_body() {
    let (conn, account) = db();
    let mut with_file = meta(account, "pass", "t1", 5_000, &["INBOX"]);
    with_file.has_attachments = true;
    store(&conn, &[with_file]);
    let body = mailrs_domain::MessageBody {
        attachments: vec![mailrs_domain::Attachment {
            part_id: "2".into(),
            filename: "boarding.pkpass".into(),
            mime_type: "application/vnd.apple.pkpass".into(),
            size: 10,
            attachment_id: None,
            content_id: None,
        }],
        ..Default::default()
    };
    bodies::put_body(&conn, account, "pass", &body, 1).unwrap();
    let found = bookings::candidates(&conn, account, 0, 10).unwrap();
    assert_eq!(found[0].attachments, ["boarding.pkpass"]);
}

#[test]
fn pruning_drops_old_bookings_and_the_reads_of_gone_mail() {
    let (conn, account) = db();
    // 30 November 2026: the January stay ended over 90 days ago, the October one has not.
    let now = 1_796_040_000_000_i64;
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let finished = stay(
        "OLD",
        "2026-01-10T15:00:00",
        "2026-01-12T11:00:00",
        now - 300 * DAY,
    );
    let recent = stay(
        "NEW",
        "2026-10-16T15:00:00",
        "2026-10-19T11:00:00",
        now - DAY,
    );
    let mut ids = Vec::new();
    for booking in [&finished, &recent] {
        ids.push(
            bookings::save(&conn, account, None, booking)
                .unwrap()
                .unwrap(),
        );
    }
    bookings::link(&conn, account, "m1", ids[0], 0).unwrap();
    // The October stay is carried by a message that is gone, and the
    // November one by a message that is still here.
    let orphan = stay(
        "ORPHAN",
        "2026-12-16T15:00:00",
        "2026-12-19T11:00:00",
        now - DAY,
    );
    let orphan_id = bookings::save(&conn, account, None, &orphan)
        .unwrap()
        .unwrap();
    bookings::link(&conn, account, "deleted", orphan_id, 0).unwrap();
    let kept = stay(
        "KEPT",
        "2026-12-20T15:00:00",
        "2026-12-22T11:00:00",
        now - DAY,
    );
    let kept_id = bookings::save(&conn, account, None, &kept)
        .unwrap()
        .unwrap();
    bookings::link(&conn, account, "m1", kept_id, 0).unwrap();
    bookings::link(&conn, account, "m1", ids[1], 1).unwrap();
    bookings::record(&conn, account, "m1", "markup", 0, now).unwrap();
    bookings::record(&conn, account, "gone", "markup", 0, now).unwrap();
    bookings::prune(&conn, now).unwrap();
    assert!(
        bookings::find(&conn, account, &orphan.key)
            .unwrap()
            .is_none()
    );
    assert!(bookings::find(&conn, account, &kept.key).unwrap().is_some());
    assert!(
        bookings::find(&conn, account, &finished.key)
            .unwrap()
            .is_none()
    );
    assert!(
        bookings::find(&conn, account, &recent.key)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        bookings::for_message(&conn, account, "m1").unwrap().len(),
        2,
        "the links of the finished stay went with it"
    );
    assert!(bookings::outcome(&conn, account, "m1").unwrap().is_some());
    assert!(bookings::outcome(&conn, account, "gone").unwrap().is_none());
    // A read older than the scan can reach goes too.
    bookings::record(&conn, account, "m1", "markup", 0, now - 61 * DAY).unwrap();
    bookings::prune(&conn, now).unwrap();
    assert!(bookings::outcome(&conn, account, "m1").unwrap().is_none());
}

#[test]
fn finished_mail_does_not_crowd_older_unread_mail_out_of_the_scan() {
    let (conn, account) = db();
    let mail: Vec<_> = (0..10)
        .map(|i| {
            meta(
                account,
                &format!("m{i}"),
                &format!("t{i}"),
                1_000 + i,
                &["INBOX"],
            )
        })
        .collect();
    store(&conn, &mail);
    for i in 3..10 {
        bookings::record(&conn, account, &format!("m{i}"), "skip", 0, 1).unwrap();
    }
    let found = bookings::candidates(&conn, account, 0, 3).unwrap();
    let ids: Vec<_> = found.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["m2", "m1", "m0"]);
}

/// `Db::write` runs every change inside a transaction of its own, so linking
/// events must not start another: it failed there with "cannot start a
/// transaction within a transaction", and no card ever kept the link to its
/// events.
#[test]
fn linking_events_works_inside_the_writers_transaction() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let b = stay("K7QX2M", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    let id = bookings::save(&conn, account, None, &b).unwrap().unwrap();
    let filed = vec![bookings::Filed {
        part: String::new(),
        calendar: "cal-1".into(),
        uid: "booking-ab@penguin-mail".into(),
        event_id: "ev1".into(),
        event_start: 5,
    }];
    let tx = conn.unchecked_transaction().unwrap();
    bookings::link_events(&tx, account, id, 100, &filed).expect("it links");
    tx.commit().unwrap();
    assert_eq!(bookings::events_of(&conn, id).unwrap(), filed);
}

#[test]
fn filed_events_link_to_their_booking_and_a_second_filing_replaces_them() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let b = stay("K7QX2M", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    let id = bookings::save(&conn, account, None, &b).unwrap().unwrap();
    bookings::link(&conn, account, "m1", id, 0).unwrap();
    let mut rows = bookings::for_message(&conn, account, "m1").unwrap();
    bookings::with_synced(&conn, &mut rows).unwrap();
    assert_eq!(rows[0].synced, None);

    let filed = |calendar: &str| {
        vec![bookings::Filed {
            part: String::new(),
            calendar: calendar.into(),
            uid: "booking-ab@penguin-mail".into(),
            event_id: "ev1".into(),
            event_start: 5,
        }]
    };
    bookings::link_events(&conn, account, id, 100, &filed("cal-1")).unwrap();
    bookings::link_events(&conn, account, id, 200, &filed("cal-2")).unwrap();
    assert_eq!(bookings::events_of(&conn, id).unwrap(), filed("cal-2"));
    bookings::with_synced(&conn, &mut rows).unwrap();
    assert_eq!(rows[0].synced, Some(200));

    bookings::unlink_events(&conn, id).unwrap();
    assert!(bookings::events_of(&conn, id).unwrap().is_empty());
}

#[test]
fn a_filed_event_is_found_by_its_id_when_the_copy_reads_it_back_under_another_uid() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let b = stay("K7QX2M", "2026-10-16T15:00:00", "2026-10-19T11:00:00", 100);
    let id = bookings::save(&conn, account, None, &b).unwrap().unwrap();
    // What Outlook's delta sync stores: its own iCalUId, not ours.
    let copy = mailrs_domain::calendar::Event {
        calendar: "primary".into(),
        id: "AAMk-ev1".into(),
        uid: "040000008200E00074C5B7".into(),
        ..Default::default()
    };
    let calendar = mailrs_domain::calendar::Calendar {
        id: "primary".into(),
        name: "Personal".into(),
        access: mailrs_domain::calendar::Access::Owner,
        zone: "UTC".into(),
        ..Default::default()
    };
    mailrs_store::calendar::save_calendars(&conn, account, &[calendar]).unwrap();
    mailrs_store::calendar::save_events(&conn, account, &[copy], 1).unwrap();
    let filed = vec![bookings::Filed {
        part: String::new(),
        calendar: "primary".into(),
        uid: "booking-ab@penguin-mail".into(),
        event_id: "AAMk-ev1".into(),
        event_start: 7,
    }];
    bookings::link_events(&conn, account, id, 100, &filed).unwrap();
    let found = bookings::events_of(&conn, id).unwrap();
    let held = mailrs_store::calendar::find_event(&conn, account, &found[0].event_id).unwrap();
    assert_eq!(held.unwrap().uid, "040000008200E00074C5B7");
    assert_eq!(
        found[0].uid, "booking-ab@penguin-mail",
        "the UID stays for filing again"
    );
}

#[test]
fn a_read_that_did_not_finish_leaves_a_settled_message_alone() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 100, &["INBOX"])]);
    let set = |outcome| bookings::record(&conn, account, "m1", outcome, 0, 1).unwrap();
    let now = || bookings::outcome(&conn, account, "m1").unwrap().unwrap().0;
    set("skip");
    set("retry");
    assert_eq!(now(), "retry");
    set("ask");
    for late in ["skip", "retry"] {
        set(late);
        assert_eq!(now(), "ask");
    }
    set("reported");
    for late in ["skip", "retry"] {
        set(late);
        assert_eq!(now(), "reported");
    }
}
