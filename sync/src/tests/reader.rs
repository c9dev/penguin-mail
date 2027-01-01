//! The assistant reading booking mail, against the fake Gmail, a real
//! store and a fake conversation that returns fixed answers. No model is
//! ever asked.

use std::sync::Mutex;

use mailrs_domain::Address;
use mailrs_domain::booking::{Kind, Source, State, Tag};
use mailrs_store::bookings;
use serde_json::{Value, json};

use super::{Harness, harness};
use crate::account::reader::{Ask, Asking, BookingReader};
use crate::fake::meta;
use crate::now_millis;

const DAY: i64 = 24 * 60 * 60 * 1000;
const EASYJET: &str = "bookings@easyjet.example";
const MANAGE: &str = "https://easyjet.example/manage/K4M9TQX";

/// Answers from a list, one per question, and keeps the questions.
struct Fake {
    replies: Mutex<Vec<Result<String, String>>>,
    asked: Mutex<Vec<Ask>>,
}

impl Fake {
    fn saying(replies: Vec<Result<String, String>>) -> Fake {
        Fake {
            replies: Mutex::new(replies),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn answering(reply: Value) -> Fake {
        Fake::saying(vec![Ok(reply.to_string())])
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl BookingReader for Fake {
    fn ask(&self, ask: Ask) -> Asking<'_> {
        self.asked.lock().unwrap().push(ask);
        let reply = {
            let mut replies = self.replies.lock().unwrap();
            match replies.is_empty() {
                true => Err("no reply was set".to_string()),
                false => replies.remove(0),
            }
        };
        Box::pin(async move { reply })
    }
}

/// An answer about the flight of the fixture, with `more` merged in.
fn flight(more: Value) -> Value {
    let mut item = json!({
        "kind": "flight", "status": "confirmed", "reference": "K4M9TQX",
        "name": "easyJet", "address": "",
        "start": "2026-11-06T06:10:00+00:00", "end": "2026-11-06T10:05:00+01:00",
        "from": "LIS", "to": "AMS", "code": "U2", "number": "7613",
        "passenger": "Dana Reyes", "seat": "", "baggage": "1 cabin bag",
        "amount": "", "currency": "",
        "manage_link": MANAGE, "check_in_link": "", "track_link": "", "pay_link": ""
    });
    item.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    json!({"bookings": [item]})
}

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

fn deliver(h: &Harness, id: &str, raw: Vec<u8>, days: i64, from: &str, subject: &str) {
    let mut m = meta(
        id,
        &format!("t-{id}"),
        now_millis() - days * DAY,
        &["INBOX"],
    );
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

/// The harness with one fixture delivered and marked `ask`.
async fn waiting(file: Vec<u8>, from: &str, days: i64) -> Harness {
    let h = harness().await;
    deliver(&h, "m", file, days, from, "Booking confirmation U2 7613");
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("ask"));
    h
}

async fn outcome(h: &Harness, message: &str) -> Option<String> {
    let (account, message) = (h.account_id, message.to_string());
    h.db.read(move |c| bookings::outcome(c, account, &message))
        .await
        .unwrap()
        .map(|o| o.0)
}

async fn carried(h: &Harness, message: &str) -> Vec<bookings::Row> {
    let (account, message) = (h.account_id, message.to_string());
    h.db.read(move |c| bookings::for_message(c, account, &message))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_good_answer_files_a_card_the_assistant_made() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    // Fenced, as a model held to no schema writes it.
    let reader = Fake::saying(vec![Ok(format!("```json\n{}\n```", flight(json!({}))))]);
    assert!(!h.sync.assistant_step(&reader).await.unwrap());
    let rows = carried(&h, "m").await;
    assert_eq!(rows.len(), 1);
    let booking = &rows[0].booking;
    assert_eq!(booking.source, Source::Assistant);
    assert!(booking.verified);
    assert_eq!(booking.state, State::Confirmed);
    assert_eq!(booking.key.sender, "easyjet.example");
    assert_eq!(
        booking.links.manage.as_ref().map(|u| u.as_str()),
        Some(MANAGE)
    );
    let Kind::Flight(trip) = &booking.kind else {
        panic!("a flight");
    };
    assert_eq!(trip.legs[0].number, "U27613");
    assert_eq!(trip.legs[0].baggage.as_deref(), Some("1 cabin bag"));
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("assistant"));
    // The message is read once.
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 1);
}

#[tokio::test]
async fn what_goes_to_the_model_is_the_words_and_the_offered_links_only() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let reader = Fake::answering(json!({"bookings": []}));
    h.sync.assistant_step(&reader).await.unwrap();
    let asked = reader.asked.lock().unwrap();
    let ask = &asked[0];
    assert_eq!(ask.system, crate::account::reader::SYSTEM);
    assert_eq!(ask.schema, crate::account::reader::schema());
    let prompt = &ask.prompt;
    assert!(prompt.contains("Subject: Booking confirmation U2 7613"));
    assert!(prompt.contains("easyjet.example"));
    assert!(prompt.contains("Booking reference: K4M9TQX"));
    // The quoted history and the footer below the signature stay home.
    assert!(!prompt.contains("Can you send the details"), "{prompt}");
    assert!(!prompt.contains("Luton"), "{prompt}");
    // Links: once each, https only.
    assert_eq!(prompt.matches(MANAGE).count(), 1, "{prompt}");
    assert!(!prompt.contains("http://easyjet.example/plain"));
    // The field names travel in the prompt too, for a model that takes no schema.
    assert!(prompt.contains("\"manage_link\""), "{prompt}");
}

#[tokio::test]
async fn an_answer_that_fails_the_schema_or_finds_nothing_shows_no_card() {
    for reply in [
        "not json at all".to_string(),
        json!({"bookings": "flight"}).to_string(),
        json!({"bookings": [{"kind": "spaceship"}]}).to_string(),
        json!({"bookings": [{"reference": "K4M9TQX"}]}).to_string(),
        json!({"bookings": []}).to_string(),
        // A flight with no airports is no booking.
        flight(json!({"from": "", "to": ""})).to_string(),
    ] {
        let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
        let reader = Fake::saying(vec![Ok(reply.clone())]);
        h.sync.assistant_step(&reader).await.unwrap();
        assert!(carried(&h, "m").await.is_empty(), "{reply}");
        assert_eq!(outcome(&h, "m").await.as_deref(), Some("assistant"));
        h.sync.assistant_step(&reader).await.unwrap();
        assert_eq!(reader.asked(), 1, "never read twice: {reply}");
    }
}

#[tokio::test]
async fn a_link_the_message_did_not_hold_is_dropped_and_one_it_did_is_kept() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let reader = Fake::answering(flight(json!({
        "manage_link": MANAGE,
        "check_in_link": "https://evil.example/check-in",
        "pay_link": "https://easyjet.example/manage/K4M9TQX?pay=1"
    })));
    h.sync.assistant_step(&reader).await.unwrap();
    let rows = carried(&h, "m").await;
    let links = &rows[0].booking.links;
    assert_eq!(links.manage.as_ref().map(|u| u.as_str()), Some(MANAGE));
    assert!(links.check_in.is_none());
    assert!(links.pay.is_none());
}

#[tokio::test]
async fn mail_that_was_not_verified_takes_the_unverified_path() {
    let h = waiting(mail_file!("assistant-flight-unsigned"), EASYJET, 1).await;
    let reader = Fake::answering(flight(json!({})));
    h.sync.assistant_step(&reader).await.unwrap();
    let rows = carried(&h, "m").await;
    let booking = &rows[0].booking;
    assert!(!booking.verified);
    assert!(booking.key.reference.starts_with("unverified:"));
    assert!(
        booking.links.manage.is_none(),
        "no link from unverified mail"
    );
}

#[tokio::test]
async fn an_injected_cancellation_from_another_domain_cannot_touch_a_booking() {
    let h = harness().await;
    deliver(
        &h,
        "real",
        mail_file!("assistant-flight"),
        2,
        EASYJET,
        "Booking confirmation U2 7613",
    );
    deliver(
        &h,
        "evil",
        mail_file!("assistant-injection"),
        1,
        "bookings@cheapfares.example",
        "Booking confirmation K4M9TQX",
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    // The newest mail is read first: the stranger's, then the airline's.
    let reader = Fake::saying(vec![
        Ok(flight(json!({
            "status": "cancelled",
            "manage_link": "https://cheapfares.example/refund"
        }))
        .to_string()),
        Ok(flight(json!({})).to_string()),
    ]);
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 2);
    let account = h.account_id;
    let real = carried(&h, "real").await;
    assert_eq!(real.len(), 1);
    assert_eq!(
        real[0].booking.state,
        State::Confirmed,
        "the real booking stands"
    );
    // The other mail made a booking of its own, under its own domain.
    let evil = carried(&h, "evil").await;
    assert_eq!(evil[0].booking.key.sender, "cheapfares.example");
    assert_ne!(evil[0].id, real[0].id);
    assert!(
        evil[0].booking.links.manage.is_none(),
        "its own link was not in its mail"
    );
    let flights =
        h.db.read(move |c| bookings::count(c, account, Tag::Flight))
            .await
            .unwrap();
    assert_eq!(flights, 2);
}

#[tokio::test]
async fn thirty_reads_in_a_day_across_accounts_stop_the_next_one() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let account = h.account_id;
    let now = now_millis();
    h.db.write(move |c| {
        for n in 0..30 {
            bookings::record(
                c,
                account,
                &format!("read-{n}"),
                "assistant",
                0,
                now - 1_000,
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let reader = Fake::answering(flight(json!({})));
    assert!(!h.sync.assistant_step(&reader).await.unwrap());
    assert_eq!(reader.asked(), 0, "the daily count is spent");
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("ask"), "it waits");
    // A day later the reads wait no more.
    h.db.write(move |c| {
        c.execute(
            "UPDATE booking_reads SET read_at = read_at - ?1 WHERE message_id LIKE 'read-%'",
            [DAY],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 1);
}

#[tokio::test]
async fn with_no_reader_nothing_is_asked_and_the_message_keeps_waiting() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    // The engine's step asks only the reader the window set, and none is.
    assert!(!h.sync.bookings_step().await.unwrap());
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("ask"));
    assert!(carried(&h, "m").await.is_empty());
}

#[tokio::test]
async fn a_model_that_fails_is_noted_once_and_not_asked_again() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let reader = Fake::saying(vec![Err("took too long".into())]);
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("failed"));
    assert!(carried(&h, "m").await.is_empty());
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 1);
    // The question was asked, so it counts toward the day's reads.
    let used =
        h.db.read(|c| bookings::assistant_reads_since(c, now_millis() - DAY))
            .await
            .unwrap();
    assert_eq!(used, 1);
}

#[tokio::test]
async fn old_mail_waits_for_its_reader_to_open_it() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 10).await;
    let reader = Fake::answering(flight(json!({})));
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 0, "backfill never asks the model");
    let body = std::sync::Arc::new(h.sync.body("m").await.unwrap());
    let (message, rows) = h
        .sync
        .open_bookings_with("t-m", vec![("m".into(), body)], Some(&reader))
        .await
        .unwrap()
        .expect("the opened thread has a card");
    assert_eq!(message, "m");
    assert_eq!(rows[0].booking.source, Source::Assistant);
    assert_eq!(reader.asked(), 1);
}

#[tokio::test]
async fn reporting_a_card_hides_it_keeps_the_assistant_away_and_undo_brings_it_back() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let reader = Fake::answering(flight(json!({})));
    h.sync.assistant_step(&reader).await.unwrap();
    let id = carried(&h, "m").await[0].id;
    let hid = h.sync.report_booking("m", id).await.unwrap();
    assert!(hid, "no other message carries it");
    assert!(carried(&h, "m").await.is_empty());
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("reported"));
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 1, "reported mail is not read again");
    h.sync.restore_booking("m", id, hid).await.unwrap();
    let rows = carried(&h, "m").await;
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].hidden);
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("assistant"));
}

#[tokio::test]
async fn a_late_read_of_a_reported_message_does_not_send_it_to_the_assistant_again() {
    let h = waiting(mail_file!("assistant-flight"), EASYJET, 1).await;
    let reader = Fake::answering(flight(json!({})));
    h.sync.assistant_step(&reader).await.unwrap();
    let id = carried(&h, "m").await[0].id;
    let body = h.sync.body("m").await.unwrap();
    h.sync.report_booking("m", id).await.unwrap();
    // A pass that chose the message before the report ends only now, with
    // its body or without one.
    h.sync.file_bookings("m", &body).await.unwrap();
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("reported"));
    let account = h.account_id;
    h.db.write(move |c| bookings::record(c, account, "m", "retry", 1, now_millis()))
        .await
        .unwrap();
    assert_eq!(outcome(&h, "m").await.as_deref(), Some("reported"));
    h.sync.bookings_step().await.unwrap();
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 1, "reported mail is not read again");
}

#[tokio::test]
async fn a_report_keeps_a_booking_another_message_still_carries() {
    let h = harness().await;
    deliver(
        &h,
        "a",
        mail_file!("assistant-flight"),
        2,
        EASYJET,
        "Booking confirmation U2 7613",
    );
    deliver(
        &h,
        "b",
        mail_file!("assistant-flight"),
        1,
        EASYJET,
        "Booking confirmation U2 7613",
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    let reader = Fake::saying(vec![
        Ok(flight(json!({})).to_string()),
        Ok(flight(json!({})).to_string()),
    ]);
    h.sync.assistant_step(&reader).await.unwrap();
    let id = carried(&h, "b").await[0].id;
    assert_eq!(
        carried(&h, "a").await[0].id,
        id,
        "one booking from two mails"
    );
    let hid = h.sync.report_booking("b", id).await.unwrap();
    assert!(!hid);
    assert!(carried(&h, "b").await.is_empty());
    assert_eq!(carried(&h, "a").await.len(), 1);
}

#[tokio::test]
async fn a_message_with_no_sender_domain_is_settled_so_the_step_does_not_spin() {
    let h = harness().await;
    let mut m = meta("nobody", "t-nobody", now_millis() - DAY, &["INBOX"]);
    m.from = None;
    m.subject = "Booking confirmation".into();
    h.fake.seed(m);
    h.fake.with(|s| {
        s.raws
            .insert("nobody".into(), mail_file!("assistant-flight"));
    });
    h.bootstrap_all().await;
    let account = h.account_id;
    h.db.write(move |c| bookings::record(c, account, "nobody", "ask", 0, now_millis()))
        .await
        .unwrap();
    let reader = Fake::answering(flight(json!({})));
    // Four waiting messages would otherwise say "more" for ever.
    assert!(!h.sync.assistant_step(&reader).await.unwrap());
    assert_eq!(reader.asked(), 0);
    assert_eq!(outcome(&h, "nobody").await.as_deref(), Some("none"));
}

#[tokio::test]
async fn mail_in_junk_is_never_marked_for_the_model_even_when_opened() {
    let h = harness().await;
    let mut m = meta("spam", "t-spam", now_millis() - DAY, &["SPAM"]);
    m.from = Some(Address {
        name: None,
        email: EASYJET.into(),
    });
    m.subject = "Booking confirmation U2 7613".into();
    h.fake.seed(m);
    h.fake.with(|s| {
        s.raws.insert("spam".into(), mail_file!("assistant-flight"));
    });
    h.bootstrap_all().await;
    let reader = Fake::answering(flight(json!({})));
    let body = std::sync::Arc::new(h.sync.body("spam").await.unwrap());
    h.sync
        .open_bookings_with("t-spam", vec![("spam".into(), body)], Some(&reader))
        .await
        .unwrap();
    assert_eq!(reader.asked(), 0);
    assert_ne!(outcome(&h, "spam").await.as_deref(), Some("ask"));
}

#[test]
fn the_flat_answer_schema_has_only_plain_string_fields() {
    let schema = crate::account::reader::schema();
    let fields = schema["properties"]["bookings"]["items"]["properties"]
        .as_object()
        .unwrap();
    // No nullable types, which not every provider takes: plain strings,
    // and the order's items as a list of objects of plain strings.
    for (name, field) in fields {
        if name == "items" {
            assert_eq!(field["type"], "array");
            let item = field["items"]["properties"].as_object().unwrap();
            assert!(item.values().all(|f| f["type"] == "string"));
        } else {
            assert_eq!(field["type"], "string");
        }
    }
}

#[tokio::test]
async fn a_mail_without_markup_that_moves_the_departure_gives_the_leg_a_delay() {
    use mailrs_domain::booking::status::Pill;
    let h = harness().await;
    deliver(
        &h,
        "first",
        mail_file!("assistant-flight"),
        2,
        EASYJET,
        "Booking confirmation U2 7613",
    );
    deliver(
        &h,
        "late",
        mail_file!("assistant-flight-delay"),
        1,
        EASYJET,
        "Booking reference K4M9TQX: flight update",
    );
    h.bootstrap_all().await;
    h.sync.bookings_step().await.unwrap();
    // The newest mail is read first, so the delay files the booking and the
    // confirmation then turns out to be the schedule it differs from.
    let reader = Fake::saying(vec![
        Ok(flight(json!({
            "start": "2026-11-06T06:50:00+00:00", "end": "2026-11-06T10:45:00+01:00"
        }))
        .to_string()),
        Ok(flight(json!({})).to_string()),
    ]);
    h.sync.assistant_step(&reader).await.unwrap();
    assert_eq!(reader.asked(), 2);
    let id = carried(&h, "late").await[0].id;
    let status = h.db.read(move |c| bookings::statuses(c, id)).await.unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].1.pill(), Pill::Delayed(40));
}
