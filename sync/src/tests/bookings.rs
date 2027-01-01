//! Reading mail for bookings as it arrives, against the fake Gmail and a
//! real store, with the invented mails of `mime/tests/fixtures/bookings`.

use mailrs_domain::booking::status::{LegStatus, Pill};
use mailrs_domain::booking::{Kind, Tag};
use mailrs_domain::{Address, ThreadSummary};
use mailrs_gmail::GmailError;
use mailrs_store::{bookings, threads};

use super::{Harness, harness};
use crate::fake::meta;
use crate::now_millis;

const DAY: i64 = 24 * 60 * 60 * 1000;

macro_rules! mail_file {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../mime/tests/fixtures/bookings/",
            $name,
            ".eml"
        ))
        .to_vec()
    };
}

/// Puts a mail in the inbox as message `id`, `days` old, from `from`.
fn deliver(
    h: &Harness,
    id: &str,
    raw: Vec<u8>,
    days: i64,
    from: &str,
    subject: &str,
    labels: &[&str],
) {
    let mut m = meta(id, &format!("t-{id}"), now_millis() - days * DAY, labels);
    m.from = Some(Address {
        name: Some("Sender".into()),
        email: from.into(),
    });
    m.subject = subject.into();
    h.fake.seed(m);
    h.fake.with(|s| {
        s.raws.insert(id.into(), raw);
    });
}

async fn count(h: &Harness, tag: Tag) -> i64 {
    let account = h.account_id;
    h.db.read(move |c| bookings::count(c, account, tag))
        .await
        .unwrap()
}

async fn row(h: &Harness, thread: &str) -> ThreadSummary {
    let (account, thread) = (h.account_id, thread.to_string());
    h.db.read(move |c| threads::get_thread(c, account, &thread))
        .await
        .unwrap()
        .expect("a thread")
}

async fn carried(h: &Harness, message: &str) -> Vec<bookings::Row> {
    let (account, message) = (h.account_id, message.to_string());
    h.db.read(move |c| bookings::for_message(c, account, &message))
        .await
        .unwrap()
}

const CASA: &str = "reservas@casadomiradouro.example";
const LUSA: &str = "trips@lusaair.example";

#[tokio::test]
async fn an_arriving_booking_is_filed_and_marks_its_list_row() {
    let h = harness().await;
    deliver(
        &h,
        "stay",
        mail_file!("stay-jsonld"),
        2,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    deliver(
        &h,
        "news",
        mail_file!("ordinary-newsletter"),
        1,
        "news@gardenweekly.example",
        "This week in the allotment",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    assert!(!h.sync.bookings_step().await.unwrap());
    assert_eq!(count(&h, Tag::Stay).await, 1);
    let brief = row(&h, "t-stay").await.booking.expect("a mark on the row");
    assert_eq!(brief.tag, Tag::Stay);
    assert!(row(&h, "t-news").await.booking.is_none());
    // The newsletter's body was never fetched: only likely mail is read.
    let fetches = h.fake.with(|s| s.structure_fetches);
    assert_eq!(fetches, 1);
    // A second tick reads nothing again.
    h.sync.bookings_step().await.unwrap();
    assert_eq!(h.fake.with(|s| s.structure_fetches), fetches);
}

#[tokio::test]
async fn a_read_that_ends_after_a_report_does_not_bring_the_card_back() {
    let h = harness().await;
    deliver(
        &h,
        "stay",
        mail_file!("stay-jsonld"),
        2,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    let body = h.sync.body("stay").await.unwrap();
    let id = carried(&h, "stay").await[0].id;
    h.sync.report_booking("stay", id).await.unwrap();
    // A pass that chose the message before the report files it only now.
    assert_eq!(h.sync.file_bookings("stay", &body).await.unwrap(), 0);
    assert!(carried(&h, "stay").await.is_empty());
    let account = h.account_id;
    let (outcome, _) =
        h.db.read(move |c| bookings::outcome(c, account, "stay"))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(outcome, "reported");
}

#[tokio::test]
async fn a_later_mail_about_the_booking_changes_it_and_an_earlier_one_does_not() {
    let h = harness().await;
    deliver(
        &h,
        "first",
        mail_file!("flight-oneway"),
        10,
        LUSA,
        "Your trip to London",
        &["INBOX"],
    );
    deliver(
        &h,
        "gate",
        mail_file!("flight-gate-change"),
        3,
        LUSA,
        "Gate change for LU1352",
        &["INBOX"],
    );
    deliver(
        &h,
        "late",
        mail_file!("flight-oneway"),
        20,
        LUSA,
        "Your trip to London",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Flight).await, 1, "one booking, three mails");
    let gate = carried(&h, "gate").await;
    assert_eq!(gate[0].booking.before.len(), 1);
    assert_eq!(gate[0].booking.before[0].was, "12");
    let Kind::Flight(trip) = &gate[0].booking.kind else {
        panic!()
    };
    assert_eq!(trip.legs[0].gate.as_deref(), Some("14"));
    assert_eq!(
        carried(&h, "first").await[0].id,
        gate[0].id,
        "both mails link to the one booking"
    );
    // The oldest confirmation, read after the change, leaves the change alone.
    let late = carried(&h, "late").await;
    let Kind::Flight(trip) = &late[0].booking.kind else {
        panic!()
    };
    assert_eq!(trip.legs[0].gate.as_deref(), Some("14"));
}

#[tokio::test]
async fn the_airlines_mail_joins_the_trip_a_booking_site_sold() {
    let h = harness().await;
    deliver(
        &h,
        "site",
        mail_file!("flight-from-a-booking-site"),
        12,
        "service@flyseeker.example",
        "Your flight is booked",
        &["INBOX"],
    );
    deliver(
        &h,
        "airline",
        mail_file!("flight-gate-change"),
        3,
        LUSA,
        "Gate change for LU1352",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Flight).await, 1);
}

#[tokio::test]
async fn an_unverified_mail_never_changes_a_verified_booking() {
    let h = harness().await;
    deliver(
        &h,
        "real",
        mail_file!("stay-jsonld"),
        5,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    deliver(
        &h,
        "fake",
        mail_file!("spoofed-sender"),
        1,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Stay).await, 2, "the two never merge");
    let (real, fake) = (carried(&h, "real").await, carried(&h, "fake").await);
    assert!(real[0].booking.verified && !fake[0].booking.verified);
    assert!(fake[0].booking.links.is_empty());
}

#[tokio::test]
async fn a_cancellation_changes_the_state_and_several_bookings_in_one_mail_are_all_filed() {
    let h = harness().await;
    deliver(
        &h,
        "stay",
        mail_file!("stay-jsonld"),
        6,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    deliver(
        &h,
        "cancel",
        mail_file!("stay-cancelled"),
        1,
        CASA,
        "Your booking was cancelled",
        &["INBOX"],
    );
    deliver(
        &h,
        "two",
        mail_file!("two-unrelated"),
        2,
        "hello@cantinaverde.example",
        "Your bookings",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert!(row(&h, "t-cancel").await.booking.expect("a mark").cancelled);
    assert_eq!(count(&h, Tag::Table).await + count(&h, Tag::Ride).await, 2);
    assert_eq!(carried(&h, "two").await.len(), 2);
}

#[tokio::test]
async fn junk_and_mail_older_than_sixty_days_are_not_read() {
    let h = harness().await;
    deliver(
        &h,
        "junk",
        mail_file!("stay-jsonld"),
        1,
        CASA,
        "Your booking is confirmed",
        &["SPAM"],
    );
    deliver(
        &h,
        "old",
        mail_file!("stay-jsonld"),
        90,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Stay).await, 0);
    assert_eq!(h.fake.with(|s| s.structure_fetches), 0);
}

#[tokio::test]
async fn a_tick_fetches_at_most_twenty_bodies_and_says_more_wait() {
    let h = harness().await;
    for i in 0..25 {
        deliver(
            &h,
            &format!("p{i}"),
            mail_file!("plain-confirmation"),
            1,
            CASA,
            "Booking confirmation K7QX2M",
            &["INBOX"],
        );
    }
    h.bootstrap_all().await;
    assert!(h.sync.bookings_step().await.unwrap());
    assert_eq!(h.fake.with(|s| s.structure_fetches), 20);
    assert!(!h.sync.bookings_step().await.unwrap());
    assert_eq!(h.fake.with(|s| s.structure_fetches), 25);
    let account = h.account_id;
    let outcome =
        h.db.read(move |c| bookings::outcome(c, account, "p0"))
            .await
            .unwrap();
    assert_eq!(
        outcome.map(|o| o.0),
        Some("ask".into()),
        "likely mail with no markup waits for the assistant"
    );
}

#[tokio::test]
async fn a_failed_fetch_is_tried_again_and_given_up_on_the_third_time() {
    let h = harness().await;
    deliver(
        &h,
        "stay",
        mail_file!("stay-jsonld"),
        1,
        CASA,
        "Your booking is confirmed",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    let account = h.account_id;
    for (round, expected) in ["retry", "retry", "failed"].into_iter().enumerate() {
        h.fake.fail_next(GmailError::NotFound);
        h.sync.bookings_step().await.unwrap();
        let outcome =
            h.db.read(move |c| bookings::outcome(c, account, "stay"))
                .await
                .unwrap();
        assert_eq!(outcome, Some((expected.into(), round as i64 + 1)));
    }
    h.sync.bookings_step().await.unwrap();
    assert_eq!(
        count(&h, Tag::Stay).await,
        0,
        "a message given up on is not asked again"
    );
}

#[tokio::test]
async fn account_mail_shows_only_with_the_providers_signature() {
    let h = harness().await;
    deliver(
        &h,
        "code",
        mail_file!("code-signed"),
        1,
        "no-reply@accounts.exampleid.example",
        "Your verification code",
        &["INBOX"],
    );
    deliver(
        &h,
        "phish",
        mail_file!("code-unsigned"),
        1,
        "no-reply@accounts.exampleid.example",
        "Your verification code",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Code).await, 1);
    assert!(row(&h, "t-code").await.booking.is_some());
    assert!(row(&h, "t-phish").await.booking.is_none());
}

#[tokio::test]
async fn a_notification_offers_only_a_code_the_scan_accepted_and_scans_mail_nobody_has() {
    let h = harness().await;
    for (id, file) in [
        ("code", mail_file!("code-signed")),
        ("phish", mail_file!("code-unsigned")),
    ] {
        deliver(
            &h,
            id,
            file,
            0,
            "no-reply@accounts.exampleid.example",
            "Your verification code",
            &["INBOX"],
        );
    }
    h.bootstrap_all().await;
    // No arrival step has run: the notification's own look files the mail.
    assert_eq!(h.sync.notice_code("code").await.as_deref(), Some("482913"));
    assert_eq!(h.sync.notice_code("phish").await, None);
    assert_eq!(h.sync.notice_code("missing").await, None);
}

#[tokio::test]
async fn an_opened_message_the_arrival_step_skipped_is_read_all_the_same() {
    let h = harness().await;
    deliver(
        &h,
        "plain",
        mail_file!("subscription"),
        1,
        "someone@unlisted.example",
        "Hello",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(
        count(&h, Tag::Subscription).await,
        0,
        "nothing marked it as likely"
    );
    let body = std::sync::Arc::new(h.sync.body("plain").await.unwrap());
    let found = h
        .sync
        .open_bookings("t-plain", vec![("plain".into(), body)])
        .await
        .unwrap();
    let (message, rows) = found.expect("the opened thread has a card");
    assert_eq!(message, "plain");
    assert_eq!(rows.len(), 1);
}

#[tokio::test]
async fn a_forged_header_below_gmails_own_does_not_verify_over_the_fake_structure_path() {
    let h = harness().await;
    deliver(
        &h,
        "forged",
        mail_file!("code-forged-below"),
        1,
        "no-reply@accounts.exampleid.example",
        "Your verification code",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(count(&h, Tag::Code).await, 0);
}

#[tokio::test]
async fn a_shops_offer_is_no_account_mail_even_when_signed() {
    let h = harness().await;
    deliver(
        &h,
        "offer",
        mail_file!("promo-code"),
        1,
        "offers@pinecone.example",
        "Use code SAVE20 at checkout",
        &["INBOX"],
    );
    deliver(
        &h,
        "notice",
        mail_file!("promo-deadline"),
        1,
        "offers@pinecone.example",
        "Deadline: order by 18 December 2026",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(
        count(&h, Tag::Code).await + count(&h, Tag::Deadline).await,
        0
    );
}

#[tokio::test]
async fn a_pop3_accounts_stored_mail_is_read_for_bookings_too() {
    use super::pop3::pop3_harness;
    use crate::MailBackend;
    use crate::fake::FakePop3;
    use mailrs_domain::RemoveSetting;

    let today = chrono::Utc::now().to_rfc2822();
    let raw = String::from_utf8(mail_file!("stay-jsonld"))
        .unwrap()
        .replace("Mon, 05 Oct 2026 10:00:00 +0100", &today);
    let h = pop3_harness(
        FakePop3::default().with_message("u1", raw.as_bytes()),
        RemoveSetting::Never,
    )
    .await;
    h.sync.services().mail.look_for_mail().await;
    assert!(!h.sync.bookings_step().await.unwrap());
    let account = h.account_id;
    let stays =
        h.db.read(move |c| bookings::count(c, account, Tag::Stay))
            .await
            .unwrap();
    assert_eq!(stays, 1);
}

async fn statuses(h: &Harness, message: &str) -> Vec<(String, LegStatus)> {
    let id = carried(h, message).await[0].id;
    h.db.read(move |c| bookings::statuses(c, id)).await.unwrap()
}

#[tokio::test]
async fn later_mail_from_the_airline_gives_a_leg_its_delay_and_its_gate_change() {
    let h = harness().await;
    for (id, file, days, subject) in [
        (
            "first",
            mail_file!("flight-oneway"),
            10,
            "Your trip to London",
        ),
        (
            "gate",
            mail_file!("flight-gate-change"),
            3,
            "Gate change for LU1352",
        ),
        ("delay", mail_file!("flight-delay"), 1, "LU1352 is delayed"),
    ] {
        deliver(&h, id, file, days, LUSA, subject, &["INBOX"]);
    }
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    let said = statuses(&h, "delay").await;
    assert_eq!(said.len(), 1, "one leg");
    assert_eq!(said[0].1.pill(), Pill::Delayed(25));
    assert!(said[0].1.gate_changed);
}

#[tokio::test]
async fn a_gate_change_that_arrives_after_the_booking_is_a_gate_change_and_a_lone_confirmation_says_nothing()
 {
    let h = harness().await;
    deliver(
        &h,
        "first",
        mail_file!("flight-oneway"),
        10,
        LUSA,
        "Your trip to London",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert!(statuses(&h, "first").await.is_empty());
    deliver(
        &h,
        "gate",
        mail_file!("flight-gate-change"),
        3,
        LUSA,
        "Gate change for LU1352",
        &["INBOX"],
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(statuses(&h, "gate").await[0].1.pill(), Pill::GateChanged);
}

#[tokio::test]
async fn each_leg_of_a_return_trip_gets_its_own_status_and_the_changes_stay_marked() {
    let h = harness().await;
    for (id, file, days, subject) in [
        (
            "first",
            mail_file!("flight-return"),
            10,
            "Your trip to London",
        ),
        (
            "changes",
            mail_file!("flight-return-changes"),
            1,
            "Changes to your trip KQ7M2X",
        ),
    ] {
        deliver(&h, id, file, days, LUSA, subject, &["INBOX"]);
    }
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    let rows = carried(&h, "changes").await;
    assert_eq!(
        rows[0].booking.before.len(),
        3,
        "gate, departure and arrival"
    );
    let mut said: Vec<_> = statuses(&h, "changes")
        .await
        .into_iter()
        .map(|(_, s)| s.pill())
        .collect();
    said.sort_by_key(|p| matches!(p, Pill::Delayed(_)));
    assert_eq!(said, [Pill::GateChanged, Pill::Delayed(25)]);
}
