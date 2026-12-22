//! Opening an invitation, telling one version of an event from the next,
//! and answering one against the in-memory Gmail.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine;
use mailrs_domain::Address;
use mailrs_domain::calendar::series::RepeatScope;
use mailrs_domain::calendar::{Event, Guest};
use mailrs_domain::invitation::{Answer, Invitation, Scope, When};
use mailrs_gmail::GmailError;
use mailrs_store::calendar as calendar_store;

use super::{Connected, Harness, harness};
use crate::fake::meta;
use crate::invitations::{Change, Invitations, Told};
use crate::settings::Permitted;

pub(super) const UID: &str = "demo-event@google.com";

fn me() -> Address {
    Address {
        name: Some("Me".into()),
        email: "me@example.com".into(),
    }
}

fn read(ics: &str) -> Invitation {
    mailrs_domain::invitation::read(ics).expect("the part holds an event")
}

/// The one message the fake was asked to send, as text, with the base64
/// parts decoded so a test can read the calendar object in it.
pub(super) fn sent_message(h: &Harness) -> String {
    let raw = h.fake.with(|s| {
        assert_eq!(s.sent.len(), 1, "one message went out");
        s.sent[0].0.clone()
    });
    let text = String::from_utf8(raw).expect("the message is text");
    let mut out = String::new();
    for block in text.split("\r\n\r\n") {
        out.push_str(block);
        out.push_str("\r\n\r\n");
        let packed: String = block.split("\r\n").collect();
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&packed)
            && let Ok(decoded) = String::from_utf8(bytes)
        {
            out.push_str(&decoded);
        }
    }
    out
}

fn invitations(h: &Harness) -> Invitations<Connected> {
    let connected = Arc::new(Connected(HashMap::from([(
        h.account_id,
        Arc::clone(&h.sync),
    )])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), h.db.clone()));
    Invitations::new(connected, h.db.clone(), copy)
}

/// An invitation to one event, at `start` in UTC, numbered `sequence`.
pub(super) fn invite(sequence: i64, start: &str) -> String {
    [
        "BEGIN:VCALENDAR",
        "METHOD:REQUEST",
        "BEGIN:VEVENT",
        &format!("UID:{UID}"),
        &format!("SEQUENCE:{sequence}"),
        "SUMMARY:Design review",
        &format!("DTSTART:{start}"),
        "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Me:mailto:me@example.com",
        "ORGANIZER;CN=Priya:mailto:priya@example.com",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
    .join("\r\n")
}

fn cancellation(sequence: i64) -> String {
    [
        "BEGIN:VCALENDAR",
        "METHOD:CANCEL",
        "BEGIN:VEVENT",
        &format!("UID:{UID}"),
        &format!("SEQUENCE:{sequence}"),
        "STATUS:CANCELLED",
        "SUMMARY:Design review",
        "DTSTART:20260310T090000Z",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
    .join("\r\n")
}

#[tokio::test]
async fn the_first_invitation_changes_nothing_and_has_no_answer() {
    let h = harness().await;
    let opened = invitations(&h)
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap()
        .expect("the part holds an event");
    assert_eq!(opened.invitation.summary, "Design review");
    assert_eq!(opened.change, None);
    assert_eq!(opened.answer, None);
}

#[tokio::test]
async fn a_part_with_no_event_gives_nothing_back() {
    let h = harness().await;
    assert_eq!(
        invitations(&h)
            .open(h.account_id, "m1", "not a calendar", 1_000)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_later_version_says_the_meeting_moved() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    let was = mailrs_domain::invitation::read(&invite(0, "20260310T090000Z"))
        .unwrap()
        .when
        .unwrap()
        .starts_at()
        .unwrap();

    let opened = invitations
        .open(h.account_id, "m2", &invite(2, "20260311T140000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        opened.change,
        Some(Change::Moved {
            was,
            all_day: false
        })
    );

    // Reading the update again says the same thing. The window reads a
    // message twice on the way in, once from the store and once when the
    // body lands, and the second reading must not wipe the line.
    let reread = invitations
        .open(h.account_id, "m2", &invite(2, "20260311T140000Z"), 2_500)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reread.change, opened.change);

    // Opening the older message again says nothing new: what changed after
    // it arrived is not its doing.
    let again = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.change, None);
}

#[tokio::test]
async fn a_cancellation_says_so_however_often_it_is_read() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    for at in [2_000, 2_500, 3_000] {
        let opened = invitations
            .open(h.account_id, "m2", &cancellation(3), at)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.change, Some(Change::Cancelled), "read at {at}");
    }
}

#[tokio::test]
async fn a_later_version_at_the_same_time_only_says_it_changed() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    let opened = invitations
        .open(h.account_id, "m2", &invite(1, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.change, Some(Change::Updated));
}

#[tokio::test]
async fn a_cancellation_of_a_known_event_says_so() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    let opened = invitations
        .open(h.account_id, "m2", &cancellation(3), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.change, Some(Change::Cancelled));
    assert!(opened.invitation.cancelled());
}

#[tokio::test]
async fn an_answer_reaches_the_calendar_and_comes_back_on_reopening() {
    let h = harness().await;
    design_review_on_calendar(&h, &[]).await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Maybe,
            Scope::Series,
            None,
            MARCH_2026,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Calendar);
    assert!(!sent.needs_permission);
    send_queue(&h).await;
    assert_eq!(
        h.fake.with(|s| s.answered_events.clone()),
        [(
            "primary".to_string(),
            "design-review".to_string(),
            Answer::Maybe,
            None
        )],
        "the calendar holds the answer"
    );
    assert!(
        h.fake.with(|s| s.sent.is_empty()),
        "the calendar tells the organizer, so no mail goes out"
    );

    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.answer, Some(Answer::Maybe));
}

#[tokio::test]
async fn an_answer_from_the_calendar_marks_the_copy_and_the_card_and_waits_to_go_out() {
    let h = harness().await;
    let invitations = invitations(&h);
    // A card only shows the answer once the message has been opened, as
    // it does in the app: opening writes the invitations row `answer`
    // updates.
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let event = std::sync::Arc::new(Event {
        calendar: "primary".into(),
        id: "series-1".into(),
        uid: UID.into(),
        start: 1_000,
        end: 2_000,
        guests: vec![
            Guest {
                email: "me@example.com".into(),
                me: true,
                ..Guest::default()
            },
            Guest {
                email: "priya@example.com".into(),
                organizer: true,
                ..Guest::default()
            },
        ],
        ..Event::default()
    });
    h.db.write({
        let event = (*event).clone();
        let account_id = h.account_id;
        move |c| {
            let calendar = mailrs_domain::calendar::Calendar {
                id: "primary".into(),
                name: "primary".into(),
                color: "#3584e4".into(),
                access: mailrs_domain::calendar::Access::Owner,
                zone: "UTC".into(),
                primary: true,
                shown: true,
                hidden: false,
                reminders: Vec::new(),
                all_day_reminders: None,
                ..Default::default()
            };
            calendar_store::save_calendars(c, account_id, std::slice::from_ref(&calendar))?;
            calendar_store::save_events(c, account_id, std::slice::from_ref(&event), 1_000)
        }
    })
    .await
    .unwrap();
    let occurrence = mailrs_domain::calendar::Occurrence {
        account_id: h.account_id,
        event: Arc::clone(&event),
        start: event.start,
        end: event.end,
    };

    let done = invitations
        .answer_event(
            h.account_id,
            &occurrence,
            Answer::Yes,
            RepeatScope::All,
            None,
        )
        .await
        .unwrap();
    assert_eq!(done, Permitted::Done(()));

    let queued =
        h.db.read({
            let account_id = h.account_id;
            move |c| calendar_store::queued(c, account_id)
        })
        .await
        .unwrap();
    assert_eq!(
        queued
            .iter()
            .map(|q| (q.kind, q.event.as_str()))
            .collect::<Vec<_>>(),
        [(calendar_store::ChangeKind::Answer, "series-1")],
        "the answer waits in the calendar's queue"
    );

    let stored =
        h.db.read({
            let account_id = h.account_id;
            move |c| calendar_store::event(c, account_id, "primary", "series-1")
        })
        .await
        .unwrap()
        .expect("the event is still in the copy");
    assert_eq!(stored.my_answer, Some(Answer::Yes));
    assert_eq!(
        stored.guests.iter().find(|g| g.me).and_then(|g| g.answer),
        Some(Answer::Yes)
    );

    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reopened.answer,
        Some(Answer::Yes),
        "the invitation card shows it too"
    );
}

#[tokio::test]
async fn a_message_is_answered_from_the_invitation_it_carries() {
    let h = harness().await;
    design_review_on_calendar(&h, &[]).await;
    let invitations = invitations(&h);
    h.fake.with(|s| {
        for id in ["m1", "m2", "m3"] {
            s.messages.insert(id.into(), meta(id, id, 1, &["INBOX"]));
        }
        s.bodies.insert(
            "m1".into(),
            mailrs_domain::MessageBody {
                calendar: Some(invite(0, "20260310T090000Z")),
                ..Default::default()
            },
        );
        s.bodies.insert(
            "m2".into(),
            mailrs_domain::MessageBody {
                calendar: Some(cancellation(1)),
                ..Default::default()
            },
        );
        s.bodies
            .insert("m3".into(), mailrs_domain::MessageBody::default());
    });

    let (invitation, sent) = invitations
        .answer_message(h.account_id, "m1", "me@example.com", Answer::Yes, 1_000)
        .await
        .unwrap()
        .expect("the message holds an invitation");
    assert_eq!(invitation.summary, "Design review");
    assert_eq!(sent.told, Told::Calendar);
    send_queue(&h).await;
    assert_eq!(
        h.fake.with(|s| s.answered_events.last().map(|a| a.2)),
        Some(Answer::Yes)
    );
    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.answer, Some(Answer::Yes), "the card shows it too");

    for nothing in ["m2", "m3"] {
        assert!(
            invitations
                .answer_message(h.account_id, nothing, "me@example.com", Answer::Yes, 3_000)
                .await
                .unwrap()
                .is_none(),
            "{nothing} waits on no answer"
        );
    }
}

#[tokio::test]
async fn a_newer_version_asks_again() {
    let h = harness().await;
    design_review_on_calendar(&h, &[]).await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    invitations
        .answer(
            h.account_id,
            &read(&invite(0, "20260310T090000Z")),
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();

    let updated = invitations
        .open(h.account_id, "m2", &invite(4, "20260311T140000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.answer, None, "the organizer changed the meeting");
}

#[tokio::test]
async fn an_event_on_no_calendar_is_answered_by_mail_to_the_organizer() {
    let h = harness().await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Organizer);

    let message = sent_message(&h);
    assert!(
        message.contains("To: \"Priya\" <priya@example.com>"),
        "{message}"
    );
    assert!(
        message.contains("Subject: Accepted: Design review"),
        "{message}"
    );
    // RFC 6047 wants the method on the part as well as in the object.
    assert!(message.contains("method=\"REPLY\""), "{message}");
    assert!(message.contains("METHOD:REPLY\r\n"), "{message}");
    assert!(message.contains(&format!("UID:{UID}\r\n")), "{message}");
    assert!(
        message.contains("ATTENDEE;PARTSTAT=ACCEPTED;CN=Me:mailto:me@example.com\r\n"),
        "{message}"
    );

    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.answer, Some(Answer::Yes), "the answer stands");
}

/// The organizer's own copy of a meeting, read through a calendar they
/// share with the account, lists the account among its guests without
/// marking it as the account: the provider refuses an answer to that
/// copy. The card does not queue one there but mails the organizer, as
/// for a meeting the calendar lacks.
#[tokio::test]
async fn an_invitation_on_the_organizers_shared_copy_is_answered_by_mail() {
    let h = harness().await;
    let organizer = Guest {
        email: "priya@example.com".into(),
        organizer: true,
        ..Guest::default()
    };
    let me_on_their_copy = Guest {
        me: false,
        ..me_guest()
    };
    let event = Ev {
        guests: vec![me_on_their_copy, organizer],
        organizer: Some("priya@example.com".into()),
        ..on_copy("design-review", OCCURRENCE)
    };
    read_copy_at(&h, vec![event], MARCH_2026).await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            MARCH_2026,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Organizer);
    send_queue(&h).await;
    assert!(
        h.fake.with(|s| s.answered_events.is_empty()),
        "nothing is answered on the organizer's copy"
    );
    let message = sent_message(&h);
    assert!(
        message.contains("Subject: Accepted: Design review"),
        "{message}"
    );
}

/// An invitation sent to a mailing list lists no guest as the account,
/// yet the copy is on the account's own calendar: the answer goes
/// through the calendar, not by mail.
#[tokio::test]
async fn an_invitation_to_a_mailing_list_is_answered_through_the_calendar() {
    let h = harness().await;
    let list = Guest {
        email: "team@example.com".into(),
        ..Guest::default()
    };
    let organizer = Guest {
        email: "priya@example.com".into(),
        organizer: true,
        ..Guest::default()
    };
    let event = Ev {
        guests: vec![list, organizer],
        organizer: Some("priya@example.com".into()),
        ..on_copy("design-review", OCCURRENCE)
    };
    read_copy_at(&h, vec![event], MARCH_2026).await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            MARCH_2026,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Calendar);
}

#[tokio::test]
async fn an_invitation_with_no_organizer_has_nobody_to_answer() {
    let h = harness().await;
    let invitations = invitations(&h);
    let invitation = read(
        &[
            "BEGIN:VCALENDAR",
            "METHOD:REQUEST",
            "BEGIN:VEVENT",
            &format!("UID:{UID}"),
            "SUMMARY:Design review",
            "DTSTART:20260310T090000Z",
            "END:VEVENT",
            "END:VCALENDAR",
            "",
        ]
        .join("\r\n"),
    );
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Nobody);
    assert!(h.fake.with(|s| s.sent.is_empty()));

    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.answer, None, "nothing was answered");
}

/// A project with the Calendar API switched off refuses outright. The
/// answer still goes by mail, and the window says what to turn on.
#[tokio::test]
async fn a_calendar_api_switched_off_still_reaches_the_organizer() {
    let h = harness().await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));
    h.fake.fail_next(GmailError::ApiDisabled {
        service: "Google Calendar API".into(),
        enable_url: "https://console.developers.google.com/apis/api/calendar-json.googleapis.com"
            .into(),
    });

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Organizer);
    assert!(!sent.needs_permission, "a permission would not help");
    let off = sent.api_off.expect("the window says what to turn on");
    assert_eq!(off.service, "Google Calendar API");
    assert!(sent_message(&h).contains("PARTSTAT=ACCEPTED"));
}

#[tokio::test]
async fn a_missing_calendar_permission_still_reaches_the_organizer() {
    let h = harness().await;
    design_review_on_calendar(&h, &[]).await;
    h.fake.withhold(mailrs_gmail::CALENDAR_SCOPE);
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20260310T090000Z"));

    let sent = invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::No,
            Scope::Series,
            None,
            MARCH_2026,
        )
        .await
        .unwrap();
    assert_eq!(sent.told, Told::Organizer);
    assert!(sent.needs_permission, "the window offers to ask for it");
    assert!(sent_message(&h).contains("PARTSTAT=DECLINED"));
}

/// An invitation at a fixed hour, for the questions about what else the
/// user has on then.
fn at_ten() -> String {
    [
        "BEGIN:VCALENDAR",
        "METHOD:REQUEST",
        "BEGIN:VEVENT",
        &format!("UID:{UID}"),
        "SUMMARY:Design review",
        "DTSTART:20260310T100000Z",
        "DTEND:20260310T110000Z",
        "ORGANIZER;CN=Priya:mailto:priya@example.com",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
    .join("\r\n")
}

/// 10:30 to 11:30 on the day `at_ten` runs, in milliseconds.
const CLASH: (i64, i64) = (1_773_138_600_000, 1_773_142_200_000);

#[tokio::test]
async fn an_invitation_over_something_else_says_what() {
    let h = harness().await;
    let crit = Ev {
        uid: "crit@x".into(),
        title: "Design crit".into(),
        ..on_copy("crit", CLASH.0)
    };
    read_copy_at(&h, vec![crit], MARCH_2026).await;

    assert_eq!(
        invitations(&h)
            .busy(h.account_id, &read(&at_ten()))
            .await
            .unwrap(),
        vec!["Design crit".to_string()]
    );
}

#[tokio::test]
async fn an_hour_with_nothing_in_it_says_nothing() {
    let h = harness().await;
    let next_day = CLASH.0 + 86_400_000;
    let crit = Ev {
        uid: "crit@x".into(),
        title: "Design crit".into(),
        ..on_copy("crit", next_day)
    };
    read_copy_at(&h, vec![crit], MARCH_2026).await;
    assert!(
        invitations(&h)
            .busy(h.account_id, &read(&at_ten()))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn the_copy_answers_a_clash_with_no_call_to_google() {
    let h = harness().await;
    h.fake.with(|s| {
        s.calendars = vec![mailrs_domain::calendar::Calendar {
            id: "primary".into(),
            name: "Personal".into(),
            color: String::new(),
            access: mailrs_domain::calendar::Access::Owner,
            zone: "UTC".into(),
            primary: true,
            shown: true,
            hidden: false,
            reminders: Vec::new(),
            all_day_reminders: None,
            ..Default::default()
        }]
    });
    h.fake.put_calendar_event(mailrs_domain::calendar::Event {
        calendar: "primary".into(),
        id: "clash".into(),
        title: "Design crit".into(),
        zone: "UTC".into(),
        start: CLASH.0,
        end: CLASH.1,
        busy: true,
        ..mailrs_domain::calendar::Event::default()
    });
    let copy = crate::calendar_copy::CalendarCopy::new(
        Arc::new(Connected(HashMap::from([(
            h.account_id,
            Arc::clone(&h.sync),
        )]))),
        h.db.clone(),
    );
    copy.refresh(h.account_id, CLASH.0).await.unwrap();
    let invitations = invitations(&h);
    let before = h.fake.usage().calls_to("calendar.events.list");

    assert_eq!(
        invitations
            .busy(h.account_id, &read(&at_ten()))
            .await
            .unwrap(),
        vec!["Design crit".to_string()]
    );
    assert_eq!(
        h.fake.usage().calls_to("calendar.events.list"),
        before,
        "the copy answered; Google heard nothing"
    );
}

#[tokio::test]
async fn a_calendar_nobody_may_read_says_nothing_about_clashes() {
    let h = harness().await;
    let invitations = invitations(&h);
    h.fake.fail_next(GmailError::MissingScope);
    assert!(
        invitations
            .busy(h.account_id, &read(&at_ten()))
            .await
            .unwrap()
            .is_empty()
    );
}

/// One occurrence of a weekly event, as an organizer sends when they move
/// or re-ask about a single Tuesday.
fn one_of_a_series() -> String {
    [
        "BEGIN:VCALENDAR",
        "METHOD:REQUEST",
        "BEGIN:VEVENT",
        &format!("UID:{UID}"),
        "SEQUENCE:2",
        "RECURRENCE-ID:20260310T090000Z",
        "SUMMARY:Stand-up",
        "DTSTART:20260310T090000Z",
        "DTEND:20260310T093000Z",
        "ORGANIZER;CN=Priya:mailto:priya@example.com",
        "END:VEVENT",
        "END:VCALENDAR",
        "",
    ]
    .join("\r\n")
}

/// 10 March 2026 at 09:00 UTC, the occurrence `one_of_a_series` names.
const OCCURRENCE: i64 = 1_773_133_200_000;

#[tokio::test]
async fn the_calendar_hears_which_occurrence_an_answer_is_for() {
    let h = harness().await;
    design_review_on_calendar(&h, &["RRULE:FREQ=WEEKLY;COUNT=4"]).await;
    let invitations = invitations(&h);
    let invitation = read(&one_of_a_series());

    for (scope, named) in [
        (Scope::Occurrence, "design-review_20260310T090000Z"),
        (Scope::Series, "design-review"),
    ] {
        invitations
            .answer(
                h.account_id,
                &invitation,
                &me(),
                Answer::Yes,
                scope,
                None,
                MARCH_2026,
            )
            .await
            .unwrap();
        send_queue(&h).await;
        assert_eq!(
            h.fake
                .with(|s| s.answered_events.last().map(|a| a.1.clone())),
            Some(named.to_string())
        );
    }
}

/// A change to one date of the weekly series `invite` starts on the 3rd,
/// moved to `start`, from `organizer`.
fn one_date(sequence: i64, start: &str, organizer: &str) -> String {
    one_of_a_series()
        .replace("SEQUENCE:2", &format!("SEQUENCE:{sequence}"))
        .replace("DTSTART:20260310T090000Z", &format!("DTSTART:{start}"))
        .replace("priya@example.com", organizer)
}

#[tokio::test]
async fn an_answer_for_one_date_leaves_the_card_of_the_series_alone() {
    let h = harness().await;
    let invitations = invitations(&h);
    let series = read(&invite(0, "20260303T090000Z"));
    invitations
        .open(h.account_id, "m1", &invite(0, "20260303T090000Z"), 1_000)
        .await
        .unwrap();
    invitations
        .answer(
            h.account_id,
            &series,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();
    h.fake.with(|s| s.sent.clear());

    let date = read(&one_of_a_series());
    invitations
        .open(h.account_id, "m2", &one_of_a_series(), 2_000)
        .await
        .unwrap();
    invitations
        .answer(
            h.account_id,
            &date,
            &me(),
            Answer::No,
            Scope::Occurrence,
            None,
            2_000,
        )
        .await
        .unwrap();

    let reopened = invitations
        .open(h.account_id, "m1", &invite(0, "20260303T090000Z"), 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.answer, Some(Answer::Yes));
    let that_date = invitations
        .open(h.account_id, "m2", &one_of_a_series(), 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(that_date.answer, Some(Answer::No));
}

#[tokio::test]
async fn an_update_for_one_date_does_not_say_the_series_moved() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260303T090000Z"), 1_000)
        .await
        .unwrap();
    let update = one_date(1, "20260310T100000Z", "priya@example.com");
    let opened = invitations
        .open(h.account_id, "m2", &update, 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.change, None, "the first word on that date");
    let series = invitations
        .open(h.account_id, "m1", &invite(0, "20260303T090000Z"), 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(series.change, None);
}

#[tokio::test]
async fn a_mail_from_another_sender_with_a_high_sequence_does_not_hide_the_real_update() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    let stranger =
        invite(9, "20260312T090000Z").replace("priya@example.com", "mallory@evil.example");
    invitations
        .open(h.account_id, "m2", &stranger, 2_000)
        .await
        .unwrap();
    let was = read(&invite(0, "20260310T090000Z"))
        .when
        .unwrap()
        .starts_at()
        .unwrap();
    let real = invitations
        .open(h.account_id, "m3", &invite(2, "20260311T140000Z"), 3_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        real.change,
        Some(Change::Moved {
            was,
            all_day: false
        })
    );
}

#[tokio::test]
async fn a_proposal_of_another_time_changes_nothing_the_card_remembers() {
    let h = harness().await;
    let invitations = invitations(&h);
    invitations
        .open(h.account_id, "m1", &invite(0, "20260310T090000Z"), 1_000)
        .await
        .unwrap();
    let counter = invite(0, "20260312T100000Z").replace("METHOD:REQUEST", "METHOD:COUNTER");
    let proposal = invitations
        .open(h.account_id, "m2", &counter, 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(proposal.change, None);
    let account = h.account_id;
    let saved =
        h.db.read(move |c| mailrs_store::invitations::saved(c, account, UID))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(saved.message_id, "m1", "the proposal is not the meeting");
}

#[tokio::test]
async fn a_mailed_reply_names_the_occurrence_it_answers() {
    let h = harness().await;
    let invitations = invitations(&h);
    let invitation = read(&one_of_a_series());

    invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::No,
            Scope::Occurrence,
            None,
            1_000,
        )
        .await
        .unwrap();
    assert!(sent_message(&h).contains("RECURRENCE-ID:20260310T090000Z\r\n"));

    h.fake.with(|s| s.sent.clear());
    invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::No,
            Scope::Series,
            None,
            2_000,
        )
        .await
        .unwrap();
    assert!(!sent_message(&h).contains("RECURRENCE-ID"));
}

#[tokio::test]
async fn a_proposal_asks_the_organizer_for_another_time() {
    let h = harness().await;
    let invitations = invitations(&h);
    // The same meeting, four hours later.
    let when = When::At {
        starts_at: 1_773_151_200_000,
        ends_at: Some(1_773_154_800_000),
    };

    let told = invitations
        .propose(
            h.account_id,
            &read(&at_ten()),
            &me(),
            &when,
            Scope::Series,
            1_000,
        )
        .await
        .unwrap();
    assert_eq!(told, Told::Organizer);

    let message = sent_message(&h);
    assert!(
        message.contains("Subject: New Time Proposed: Design review"),
        "{message}"
    );
    assert!(message.contains("method=\"COUNTER\""), "{message}");
    assert!(message.contains("METHOD:COUNTER\r\n"), "{message}");
    assert!(
        message.contains("DTSTART:20260310T140000Z\r\n"),
        "{message}"
    );
    assert!(message.contains("DTEND:20260310T150000Z\r\n"), "{message}");
    assert!(message.contains(&format!("UID:{UID}\r\n")), "{message}");
    // A proposal settles nothing, so no calendar hears about it.
    assert!(h.fake.with(|s| s.answered_events.is_empty()));
}

#[tokio::test]
async fn one_occurrence_says_how_many_of_its_series_are_left() {
    let h = harness().await;
    design_review_on_calendar(&h, &["RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=10"]).await;
    let week = 7 * 86_400_000;
    let invitation = read(&one_of_a_series());

    // Asked a moment after the fourth Tuesday, six are still to come.
    let now = OCCURRENCE + 3 * week + 1;
    assert_eq!(
        invitations(&h)
            .series(h.account_id, &invitation, now)
            .await
            .unwrap()
            .as_deref(),
        Some("Every Tuesday, 6 left")
    );
}

#[tokio::test]
async fn a_series_the_calendar_cannot_give_leaves_the_card_alone() {
    let h = harness().await;
    let invitation = read(&one_of_a_series());

    // Not on the calendar.
    read_copy_at(&h, Vec::new(), MARCH_2026).await;
    assert_eq!(
        invitations(&h)
            .series(h.account_id, &invitation, OCCURRENCE)
            .await
            .unwrap(),
        None
    );
    // On it, and open-ended.
    design_review_on_calendar(&h, &["RRULE:FREQ=WEEKLY"]).await;
    assert_eq!(
        invitations(&h)
            .series(h.account_id, &invitation, OCCURRENCE)
            .await
            .unwrap()
            .as_deref(),
        Some("Every week, no end date")
    );
}

/// The first message opened after an account is added comes before the
/// app's timer has read the calendar; the series line waits for that read.
#[tokio::test]
async fn a_calendar_never_read_is_read_before_the_series_line() {
    let h = harness().await;
    h.fake.with(|s| s.calendars = vec![primary()]);
    h.fake.put_calendar_event(Ev {
        rules: vec!["RRULE:FREQ=WEEKLY".into()],
        ..on_copy("design-review", OCCURRENCE)
    });
    assert_eq!(
        invitations(&h)
            .series(h.account_id, &read(&one_of_a_series()), OCCURRENCE)
            .await
            .unwrap()
            .as_deref(),
        Some("Every week, no end date")
    );
}

#[tokio::test]
async fn a_calendar_the_account_withholds_gives_no_series_line() {
    let h = harness().await;
    h.fake.withhold(mailrs_gmail::CALENDAR_SCOPE);
    h.fake.with(|s| s.calendars = vec![primary()]);
    h.fake.put_calendar_event(Ev {
        rules: vec!["RRULE:FREQ=WEEKLY".into()],
        ..on_copy("design-review", OCCURRENCE)
    });
    assert_eq!(
        invitations(&h)
            .series(h.account_id, &read(&one_of_a_series()), OCCURRENCE)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn an_invitation_to_a_whole_event_asks_the_calendar_nothing() {
    let h = harness().await;
    let invitations = invitations(&h);
    assert_eq!(
        invitations
            .series(h.account_id, &read(&at_ten()), OCCURRENCE)
            .await
            .unwrap(),
        None
    );
    assert_eq!(h.fake.with(|s| s.usage.calls_to("calendar.events.list")), 0);
}

/// Google Calendar sends its invitation with the calendar inline in the
/// alternative and the same file again as an attachment. Read from the
/// raw message, the card has the calendar and the list shows one file.
#[tokio::test]
async fn a_google_calendar_invitation_shows_its_card_from_the_raw_message() {
    let h = harness().await;
    let ics = invite(0, "20260310T090000Z");
    h.fake.with(|s| {
        s.messages
            .insert("m1".into(), meta("m1", "t1", 1, &["INBOX"]));
        s.raws.insert("m1".into(), google_invitation(&ics));
    });
    h.sync.ensure_thread("t1").await.unwrap();
    let body = h.sync.body("m1").await.unwrap();
    assert_eq!(body.calendar.as_deref(), Some(ics.as_str()));
    let files: Vec<&str> = body
        .attachments
        .iter()
        .map(|a| a.filename.as_str())
        .collect();
    assert_eq!(files, ["invite.ics"]);
    assert_eq!(
        h.fake
            .with(|s| s.usage.calls_to("users.messages.attachments.get")),
        0
    );
}

/// Over the limit the same invitation arrives as Gmail's part tree, whose
/// calendar part comes by reference; the card shows all the same, and
/// the list still shows one `invite.ics`.
#[tokio::test]
async fn an_invitation_over_the_limit_still_shows_its_card() {
    let h = harness().await;
    let ics = invite(0, "20260310T090000Z");
    let mut big = meta("m1", "t1", 1, &["INBOX"]);
    big.size = 3 * 1024 * 1024;
    h.fake.with(|s| {
        s.messages.insert("m1".into(), big);
        s.raws.insert("m1".into(), google_invitation(&ics));
    });
    h.sync.ensure_thread("t1").await.unwrap();
    let body = h.sync.body("m1").await.unwrap();
    assert_eq!(body.calendar.as_deref(), Some(ics.as_str()));
    let files: Vec<&str> = body
        .attachments
        .iter()
        .map(|a| a.filename.as_str())
        .collect();
    assert_eq!(files, ["invite.ics"]);
    assert_eq!(
        h.fake.with(|s| (s.structure_fetches, s.raw_fetches)),
        (1, 0)
    );
}

/// Google Calendar's invitation as Gmail's `format=raw` sends it: the
/// calendar text inline in the alternative, and the same file again
/// beside it. The fake turns this into Gmail's `format=full` shape
/// itself, named parts by reference, the way Gmail does. Twin of
/// `mime::tests::read::google_invitation`, which builds the same
/// message for the raw-message tests; keep the two in step.
pub(super) fn google_invitation(ics: &str) -> Vec<u8> {
    format!(
        "From: Ann <ann@example.com>\r\n\
         To: me@example.com\r\n\
         Subject: Invitation: Design crit\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
         \r\n\
         --outer\r\n\
         Content-Type: multipart/alternative; boundary=\"inner\"\r\n\
         \r\n\
         --inner\r\n\
         Content-Type: text/plain; charset=\"UTF-8\"\r\n\
         \r\n\
         You have been invited\r\n\
         --inner\r\n\
         Content-Type: text/html; charset=\"UTF-8\"\r\n\
         \r\n\
         <p>You have been invited</p>\r\n\
         --inner\r\n\
         Content-Type: text/calendar; charset=\"UTF-8\"; method=REQUEST\r\n\
         Content-Disposition: inline; filename=\"invite.ics\"\r\n\
         \r\n\
         {ics}\r\n\
         --inner--\r\n\
         --outer\r\n\
         Content-Type: application/ics; name=\"invite.ics\"\r\n\
         Content-Disposition: attachment; filename=\"invite.ics\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {b64}\r\n\
         --outer--\r\n",
        b64 = base64::engine::general_purpose::STANDARD.encode(ics),
    )
    .into_bytes()
}

use mailrs_domain::calendar::{Access, Calendar as Cal, Event as Ev};
use mailrs_store::calendar as copy_store;

use crate::calendar_copy::CalendarCopy;
use crate::invitations::Spot;

/// 1 March 2030, before the fixture invitation's 10 March.
const MARCH: i64 = 1_898_553_600_000;
/// 10 March 2030 at 09:00 UTC, the `20300310T090000Z` the tests write.
const TENTH: i64 = 1_899_363_600_000;
const WEEK: i64 = 7 * 24 * 3_600_000;
const HOUR: i64 = 3_600_000;

fn primary() -> Cal {
    Cal {
        id: "primary".into(),
        name: "Personal".into(),
        color: "#e8660c".into(),
        access: Access::Owner,
        zone: "UTC".into(),
        primary: true,
        shown: true,
        hidden: false,
        reminders: Vec::new(),
        all_day_reminders: None,
        ..Default::default()
    }
}

/// The fixture meeting as the calendar holds it.
fn on_copy(id: &str, start: i64) -> Ev {
    Ev {
        calendar: "primary".into(),
        id: id.into(),
        uid: UID.into(),
        title: "Design review".into(),
        zone: "UTC".into(),
        start,
        end: start + HOUR,
        busy: true,
        ..Ev::default()
    }
}

/// A weekly series of the fixture meeting, four weeks from `first`.
fn weekly(first: i64) -> Ev {
    Ev {
        rules: vec!["RRULE:FREQ=WEEKLY;COUNT=4".into()],
        ..on_copy("series", first)
    }
}

/// Puts `events` on the fake's primary calendar and reads them into the
/// copy, as the app's timer does a minute after start.
async fn read_copy(h: &Harness, events: Vec<Ev>) {
    read_copy_at(h, events, MARCH).await;
}

/// Puts `events` on the fake's primary calendar and reads them into the
/// copy at `now`.
async fn read_copy_at(h: &Harness, events: Vec<Ev>, now: i64) {
    h.fake.with(|s| s.calendars = vec![primary()]);
    for event in events {
        h.fake.put_calendar_event(event);
    }
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    CalendarCopy::new(Arc::new(Connected(connected)), h.db.clone())
        .refresh(h.account_id, now)
        .await
        .unwrap();
}

/// 1 March 2026, before the 10 March 2026 the older fixtures name.
const MARCH_2026: i64 = 1_772_323_200_000;

/// The fixture meeting on 10 March 2026, with the account as a guest and
/// `rules` as its repeat, on the fake's primary calendar and read into
/// the copy on 1 March, as the app's timer would.
async fn design_review_on_calendar(h: &Harness, rules: &[&str]) {
    let organizer = Guest {
        email: "priya@example.com".into(),
        organizer: true,
        ..Guest::default()
    };
    let event = Ev {
        guests: vec![me_guest(), organizer],
        rules: rules.iter().map(|r| r.to_string()).collect(),
        organizer: Some("priya@example.com".into()),
        ..on_copy("design-review", OCCURRENCE)
    };
    read_copy_at(h, vec![event], MARCH_2026).await;
}

/// Sends what the calendar's queue holds, as the app does after an answer.
async fn send_queue(h: &Harness) {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    CalendarCopy::new(Arc::new(Connected(connected)), h.db.clone())
        .send(h.account_id)
        .await
        .unwrap();
}

fn spot(h: &Harness, id: &str, start: i64) -> Option<Spot> {
    Some(Spot {
        account_id: h.account_id,
        calendar: "primary".into(),
        id: id.into(),
        start,
    })
}

/// An invitation to the one occurrence of the fixture series on 10 March.
fn to_the_tenth() -> Invitation {
    read(
        &invite(0, "20300310T090000Z")
            .replace("SEQUENCE:0", "SEQUENCE:0\r\nRECURRENCE-ID:20300310T090000Z"),
    )
}

#[tokio::test]
async fn an_invitation_on_the_copy_is_found_at_its_time() {
    let h = harness().await;
    read_copy(&h, vec![on_copy("ev1", TENTH)]).await;
    let found = invitations(&h)
        .on_calendar(h.account_id, &read(&invite(0, "20300310T090000Z")), MARCH)
        .await
        .unwrap();
    assert_eq!(found, spot(&h, "ev1", TENTH));
}

#[tokio::test]
async fn an_invitation_the_copy_lacks_has_no_spot() {
    let h = harness().await;
    read_copy(&h, Vec::new()).await;
    let found = invitations(&h)
        .on_calendar(h.account_id, &read(&invite(0, "20300310T090000Z")), MARCH)
        .await
        .unwrap();
    assert_eq!(found, None);
}

#[tokio::test]
async fn a_copy_never_read_gives_no_spot() {
    let h = harness().await;
    h.fake.with(|s| s.calendars = vec![primary()]);
    h.fake.put_calendar_event(on_copy("ev1", TENTH));
    let found = invitations(&h)
        .on_calendar(h.account_id, &read(&invite(0, "20300310T090000Z")), MARCH)
        .await
        .unwrap();
    assert_eq!(found, None, "the card reads the store, never Google");
}

#[tokio::test]
async fn an_invitation_on_a_hidden_calendar_has_no_spot() {
    let h = harness().await;
    read_copy(&h, vec![on_copy("ev1", TENTH)]).await;
    let account = h.account_id;
    h.db.write(move |c| copy_store::set_shown(c, account, "primary", false))
        .await
        .unwrap();
    let found = invitations(&h)
        .on_calendar(h.account_id, &read(&invite(0, "20300310T090000Z")), MARCH)
        .await
        .unwrap();
    assert_eq!(found, None);
}

#[tokio::test]
async fn an_invitation_to_one_occurrence_opens_that_one() {
    let h = harness().await;
    read_copy(&h, vec![weekly(TENTH - WEEK)]).await;
    let found = invitations(&h)
        .on_calendar(h.account_id, &to_the_tenth(), MARCH)
        .await
        .unwrap();
    assert_eq!(found, spot(&h, "series", TENTH));
}

#[tokio::test]
async fn an_invitation_to_a_moved_occurrence_opens_where_it_went() {
    let h = harness().await;
    let moved = Ev {
        series: Some("series".into()),
        original_start: Some(TENTH),
        ..on_copy("series_moved", TENTH + 2 * HOUR)
    };
    read_copy(&h, vec![weekly(TENTH - WEEK), moved]).await;
    let found = invitations(&h)
        .on_calendar(h.account_id, &to_the_tenth(), MARCH)
        .await
        .unwrap();
    assert_eq!(found, spot(&h, "series_moved", TENTH + 2 * HOUR));
}

#[tokio::test]
async fn a_whole_series_opens_its_next_occurrence() {
    let h = harness().await;
    // The series began on 24 February; the invitation names that start.
    read_copy(&h, vec![weekly(TENTH - 2 * WEEK)]).await;
    let invitation = read(&invite(0, "20300224T090000Z"));
    let the_day_before = TENTH - 24 * HOUR;
    let found = invitations(&h)
        .on_calendar(h.account_id, &invitation, the_day_before)
        .await
        .unwrap();
    assert_eq!(found, spot(&h, "series", TENTH));
}

#[tokio::test]
async fn a_cancellation_has_no_spot() {
    let h = harness().await;
    read_copy(&h, vec![on_copy("ev1", TENTH)]).await;
    let found = invitations(&h)
        .on_calendar(h.account_id, &read(&cancellation(1)), MARCH)
        .await
        .unwrap();
    assert_eq!(found, None);
}

// -- "Waiting for your answer" (ruling R2) ----------------------------

use mailrs_domain::calendar::Status;
use mailrs_store::messages;

use crate::invitations::Waiting;

/// The account itself, as one of an event's guests.
fn me_guest() -> Guest {
    Guest {
        me: true,
        email: "me@example.com".into(),
        ..Guest::default()
    }
}

/// What [`waiting_for_answer`] answers for the fixture meeting, waiting
/// at `start` with no mail linked to it yet.
fn waiting(h: &Harness, id: &str, start: i64) -> Waiting {
    Waiting {
        account_id: h.account_id,
        calendar: "primary".into(),
        id: id.into(),
        start,
        title: "Design review".into(),
        all_day: false,
        thread_id: None,
    }
}

/// Puts a plain message in the store, so `thread_id_of` can find it, as
/// history replay would once the invitation's own message arrived.
async fn store_message(h: &Harness, message_id: &str, thread_id: &str) {
    let message = meta(message_id, thread_id, 1_000, &[]);
    let account_id = message.account_id;
    let upsert = messages::Change::Upsert {
        meta: Box::new(message),
        generation: 1,
    };
    h.db.write(move |c| messages::apply(c, account_id, &[upsert]).map(drop))
        .await
        .unwrap();
}

#[tokio::test]
async fn an_unanswered_invitation_waits_for_an_answer() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, vec![waiting(&h, "ev1", TENTH)]);
}

#[tokio::test]
async fn an_answered_invitation_does_not_wait() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            my_answer: Some(Answer::Yes),
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, Vec::new());
}

#[tokio::test]
async fn an_event_the_account_is_not_a_guest_of_does_not_wait() {
    let h = harness().await;
    read_copy(&h, vec![on_copy("ev1", TENTH)]).await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, Vec::new());
}

#[tokio::test]
async fn a_cancelled_invitation_does_not_wait() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            status: Status::Cancelled,
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, Vec::new());
}

#[tokio::test]
async fn a_hidden_calendar_has_nothing_waiting() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let account = h.account_id;
    h.db.write(move |c| copy_store::set_shown(c, account, "primary", false))
        .await
        .unwrap();
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, Vec::new());
}

#[tokio::test]
async fn an_unanswered_series_waits_only_once_at_its_nearest_occurrence() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            rules: vec!["RRULE:FREQ=WEEKLY;COUNT=4".into()],
            ..on_copy("series", TENTH - WEEK)
        }],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, vec![waiting(&h, "series", TENTH - WEEK)]);
}

#[tokio::test]
async fn waiting_for_answer_links_to_the_message_the_invitation_arrived_in() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    invitations(&h)
        .open(h.account_id, "m1", &invite(0, "20300310T090000Z"), MARCH)
        .await
        .unwrap();
    store_message(&h, "m1", "t1").await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(
        found,
        vec![Waiting {
            thread_id: Some("t1".to_string()),
            ..waiting(&h, "ev1", TENTH)
        }]
    );
}

#[tokio::test]
async fn the_mail_an_invitation_arrived_in_is_found_by_its_uid() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    invitations(&h)
        .open(h.account_id, "m1", &invite(0, "20300310T090000Z"), MARCH)
        .await
        .unwrap();
    store_message(&h, "m1", "t1").await;
    let thread = invitations(&h)
        .mail_thread(h.account_id, UID)
        .await
        .unwrap();
    assert_eq!(thread.as_deref(), Some("t1"));
}

#[tokio::test]
async fn an_event_no_mail_brought_has_no_mail_to_open() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let thread = invitations(&h)
        .mail_thread(h.account_id, UID)
        .await
        .unwrap();
    assert_eq!(thread, None);
}

#[tokio::test]
async fn waiting_for_answer_keeps_the_row_with_no_mail_to_open() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, vec![waiting(&h, "ev1", TENTH)]);
}

/// A daily series nobody invited the account to, on the primary
/// calendar from `first` with no end.
fn daily(id: &str, first: i64) -> Ev {
    Ev {
        title: format!("Daily {id}"),
        uid: format!("{id}@example.com"),
        rules: vec!["RRULE:FREQ=DAILY".into()],
        ..on_copy(id, first)
    }
}

#[tokio::test]
async fn an_invitation_behind_a_crowded_calendar_still_waits() {
    let h = harness().await;
    // Two daily series fill more than 500 occurrences before the
    // invitation, nine months out.
    let far = TENTH + 270 * 24 * HOUR;
    read_copy(
        &h,
        vec![
            daily("a", MARCH),
            daily("b", MARCH + HOUR),
            Ev {
                guests: vec![me_guest()],
                ..on_copy("ev1", far)
            },
        ],
    )
    .await;
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, vec![waiting(&h, "ev1", far)]);
}

#[tokio::test]
async fn an_answer_on_the_card_stops_the_event_waiting() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..on_copy("ev1", TENTH)
        }],
    )
    .await;
    let invitation = read(&invite(0, "20300310T090000Z"));

    let sent = invitations(&h)
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            MARCH,
        )
        .await
        .unwrap();

    assert_eq!(sent.told, Told::Calendar);
    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, Vec::new());
}

#[tokio::test]
async fn an_answer_to_one_occurrence_leaves_the_rest_of_the_series_waiting() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..weekly(TENTH - WEEK)
        }],
    )
    .await;

    invitations(&h)
        .answer(
            h.account_id,
            &to_the_tenth(),
            &me(),
            Answer::Yes,
            Scope::Occurrence,
            None,
            MARCH,
        )
        .await
        .unwrap();

    let found = invitations(&h)
        .waiting_for_answer(&[h.account_id], MARCH)
        .await
        .unwrap();
    assert_eq!(found, vec![waiting(&h, "series", TENTH - WEEK)]);
}

#[tokio::test]
async fn an_answer_to_an_occurrence_the_copy_lacks_goes_by_mail() {
    let h = harness().await;
    read_copy(
        &h,
        vec![Ev {
            guests: vec![me_guest()],
            ..weekly(TENTH - WEEK)
        }],
    )
    .await;
    // An occurrence the organizer added on the 13th, which the copy has
    // not read yet.
    let added = read(
        &invite(0, "20300313T090000Z")
            .replace("SEQUENCE:0", "SEQUENCE:0\r\nRECURRENCE-ID:20300313T090000Z"),
    );

    let sent = invitations(&h)
        .answer(
            h.account_id,
            &added,
            &me(),
            Answer::Yes,
            Scope::Occurrence,
            None,
            MARCH,
        )
        .await
        .unwrap();

    assert_eq!(
        sent.told,
        Told::Organizer,
        "no other day's meeting is answered"
    );
    let found = invitations(&h)
        .on_calendar(h.account_id, &added, MARCH)
        .await
        .unwrap();
    assert!(
        found.is_some(),
        "Show in Calendar still opens the nearest day"
    );
}

fn booking(uid_of_return: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:PUBLISH\r\n\
         BEGIN:VEVENT\r\nUID:out@rail\r\nDTSTART:20260310T090000Z\r\nSUMMARY:Outbound\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:{uid_of_return}\r\nDTSTART:20260312T090000Z\r\nSUMMARY:Return\r\nEND:VEVENT\r\n\
         END:VCALENDAR\r\n"
    )
}

#[tokio::test]
async fn a_file_with_two_events_opens_with_the_second_beside_the_first() {
    let h = harness().await;
    let opened = invitations(&h)
        .open(h.account_id, "m1", &booking("back@rail"), 1_000)
        .await
        .unwrap()
        .expect("the part holds events");
    assert_eq!(opened.invitation.summary, "Outbound");
    let also: Vec<&str> = opened.also.iter().map(|i| i.summary.as_str()).collect();
    assert_eq!(also, ["Return"]);
}

/// Reading a ticket again after the sender fixed it is no news: nobody
/// asked the user anything, and the file is theirs to add again.
#[tokio::test]
async fn a_published_file_reports_no_change_when_it_comes_again() {
    let h = harness().await;
    let invitations = invitations(&h);
    let first = booking("back@rail");
    invitations
        .open(h.account_id, "m1", &first, 1_000)
        .await
        .unwrap();
    let again = first.replace("SUMMARY:Outbound", "SEQUENCE:1\r\nSUMMARY:Outbound Renamed");
    let opened = invitations
        .open(h.account_id, "m2", &again, 2_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened.change, None);
}

/// ADR 0001: a change queued here goes out right after the edit that
/// queued it, not on the next tick. The assistant's answer is one.
#[tokio::test]
async fn an_answer_from_the_assistant_reaches_the_calendar_without_a_tick() {
    let h = harness().await;
    design_review_on_calendar(&h, &[]).await;
    h.fake.with(|s| {
        s.messages
            .insert("m1".into(), meta("m1", "m1", 1, &["INBOX"]));
        s.bodies.insert(
            "m1".into(),
            mailrs_domain::MessageBody {
                calendar: Some(invite(0, "20260310T090000Z")),
                ..Default::default()
            },
        );
    });

    let (_, sent) = invitations(&h)
        .answer_message(
            h.account_id,
            "m1",
            "me@example.com",
            Answer::Yes,
            MARCH_2026,
        )
        .await
        .unwrap()
        .expect("the message holds an invitation");

    assert_eq!(sent.told, Told::Calendar);
    assert!(
        super::eventually(|| !h.fake.with(|s| s.answered_events.is_empty())).await,
        "Google heard the answer with no send from the test"
    );
}

/// A calendar read that failed is not tried again for a minute: the clash
/// and series lines read the copy as it stands meanwhile, at no cost.
#[tokio::test]
async fn a_failed_first_read_is_not_tried_again_for_a_minute() {
    let h = harness().await;
    h.fake.with(|s| s.calendars = vec![primary()]);
    h.fake.put_calendar_event(Ev {
        rules: vec!["RRULE:FREQ=WEEKLY".into()],
        ..on_copy("design-review", OCCURRENCE)
    });
    let invitations = invitations(&h);
    let invitation = read(&one_of_a_series());
    let lists = || {
        let usage = h.fake.usage();
        usage.calls_to("calendar.calendarList.list") + usage.calls_to("calendar.events.list")
    };

    h.fake.fail_next(GmailError::Network("offline".into()));
    assert!(
        invitations
            .series(h.account_id, &invitation, OCCURRENCE)
            .await
            .is_err()
    );
    let tried = lists();
    assert_eq!(
        invitations
            .series(h.account_id, &invitation, OCCURRENCE + 30_000)
            .await
            .unwrap(),
        None,
        "half a minute on, the line reads the empty copy"
    );
    assert_eq!(lists(), tried, "and asks Google nothing");

    assert_eq!(
        invitations
            .series(h.account_id, &invitation, OCCURRENCE + 61_000)
            .await
            .unwrap()
            .as_deref(),
        Some("Every week, no end date"),
        "a minute on, the read is tried again"
    );
}

#[tokio::test]
async fn a_yes_puts_an_invitation_the_copy_lacks_on_a_jmap_calendar() {
    let h = super::jmap::over(crate::fake::FakeJmap::new().with_calendars()).await;
    h.db.write(|c| Ok(c.execute("UPDATE accounts SET provider = 'jmap'", [])?))
        .await
        .unwrap();
    let connected = Arc::new(Connected(HashMap::from([(
        h.account_id,
        Arc::clone(&h.sync),
    )])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), h.db.clone()));
    let invitations = Invitations::new(connected, h.db.clone(), copy);
    let invitation = read(&invite(0, "20300310T090000Z"));
    let me = me();
    let yes = |answer| {
        invitations.answer(
            h.account_id,
            &invitation,
            &me,
            answer,
            Scope::Series,
            None,
            1_000,
        )
    };

    assert_eq!(yes(Answer::No).await.unwrap().told, Told::Organizer);
    assert!(
        h.fake.with(|s| s.events.is_empty()),
        "a No leaves the calendar alone"
    );
    assert_eq!(yes(Answer::Yes).await.unwrap().told, Told::Organizer);
    let uids = h.fake.with(|s| {
        s.events
            .values()
            .filter_map(|e| e["uid"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    });
    assert_eq!(uids, [UID]);
}

#[tokio::test]
async fn a_yes_on_gmail_leaves_the_calendar_to_google() {
    let h = harness().await;
    let invitations = invitations(&h);
    let invitation = read(&invite(0, "20300310T090000Z"));
    let events = h.fake.with(|s| s.calendar_events.len());
    invitations
        .answer(
            h.account_id,
            &invitation,
            &me(),
            Answer::Yes,
            Scope::Series,
            None,
            1_000,
        )
        .await
        .unwrap();
    assert_eq!(h.fake.with(|s| s.calendar_events.len()), events);
}

/// A card nobody opened has no saved row, but the mail it came in sits in
/// the store with its calendar part.
#[tokio::test]
async fn an_unopened_invitation_still_finds_its_mail() {
    let h = harness().await;
    store_message(&h, "m1", "t1").await;
    let ics = invite(0, "20300310T090000Z");
    h.db.write(move |c| {
        mailrs_store::bodies::put_prefetched_body(
            c,
            1,
            "m1",
            &mailrs_domain::MessageBody {
                calendar: Some(ics),
                ..Default::default()
            },
            1_000,
        )
    })
    .await
    .unwrap();
    let thread = invitations(&h)
        .mail_thread(h.account_id, UID)
        .await
        .unwrap();
    assert_eq!(thread.as_deref(), Some("t1"));
}

/// The copy can be a minute behind the server: an event the server holds
/// under the UID is left as it is, not replaced by the file's.
#[tokio::test]
async fn a_yes_leaves_an_event_the_server_already_holds() {
    let h = super::jmap::over(crate::fake::FakeJmap::new().with_calendars()).await;
    h.db.write(|c| Ok(c.execute("UPDATE accounts SET provider = 'jmap'", [])?))
        .await
        .unwrap();
    let connected = Arc::new(Connected(HashMap::from([(
        h.account_id,
        Arc::clone(&h.sync),
    )])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), h.db.clone()));
    let invitations = Invitations::new(connected, h.db.clone(), copy);
    let invitation = read(&invite(0, "20300310T090000Z"));
    let me = me();
    let answer = |answer| {
        invitations.answer(
            h.account_id,
            &invitation,
            &me,
            answer,
            Scope::Series,
            None,
            1_000,
        )
    };
    answer(Answer::No).await.unwrap();
    h.fake.add_event(serde_json::json!({
        "@type": "Event", "uid": UID, "title": "Theirs", "calendarIds": {"cal-1": true},
        "start": "2030-03-10T09:00:00", "timeZone": "Europe/Lisbon", "duration": "PT1H"
    }));
    answer(Answer::Yes).await.unwrap();
    let titles = h.fake.with(|s| {
        s.events
            .values()
            .filter_map(|e| e["title"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
    });
    assert_eq!(titles, ["Theirs"]);
}

/// Exchange's UIDs are over 75 octets, so the calendar file folds them.
#[tokio::test]
async fn an_unopened_invitation_with_a_folded_uid_still_finds_its_mail() {
    let h = harness().await;
    store_message(&h, "m1", "t1").await;
    let long = format!("{}{}", "040000008200E00074C5B7101A82E008", "0".repeat(60));
    let ics = invite(0, "20300310T090000Z").replace(
        &format!("UID:{UID}"),
        &format!("UID:{}\r\n {}", &long[..40], &long[40..]),
    );
    h.db.write(move |c| {
        mailrs_store::bodies::put_prefetched_body(
            c,
            1,
            "m1",
            &mailrs_domain::MessageBody {
                calendar: Some(ics),
                ..Default::default()
            },
            1_000,
        )
    })
    .await
    .unwrap();
    let thread = invitations(&h)
        .mail_thread(h.account_id, &long)
        .await
        .unwrap();
    assert_eq!(thread.as_deref(), Some("t1"));
}
