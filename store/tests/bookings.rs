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
    bookings::record(&conn, account, "m1", "markup", 0, 1).unwrap();
    bookings::record(&conn, account, "gone", "markup", 0, 1).unwrap();
    bookings::prune(&conn, now).unwrap();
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
    assert!(
        bookings::for_message(&conn, account, "m1")
            .unwrap()
            .is_empty(),
        "its links go with it"
    );
    assert!(bookings::outcome(&conn, account, "m1").unwrap().is_some());
    assert!(bookings::outcome(&conn, account, "gone").unwrap().is_none());
}
