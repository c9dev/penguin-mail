use chrono::{TimeZone, Utc};
use mailrs_domain::calendar::list::ListEdit;
use mailrs_domain::calendar::{Access, Attachment, Event, Notify, Status, occurrence_id};
use mailrs_domain::invitation::Answer;
use mailrs_graph::{
    Attendee, DateTimeZone, EmailAddress, GraphCalendar, GraphError, GraphEvent,
    PatternedRecurrence, RecurrencePattern, RecurrenceRange, ResponseStatus,
};

use std::collections::HashMap;
use std::sync::Arc;

use mailrs_store::calendar as store;

use super::outlook;
use crate::calendar_copy::CalendarCopy;
use crate::fake::Area;
use crate::services::microsoft::GraphApi;
use crate::tests::Connected;
use crate::{BackendError, CalendarService};

fn at(text: &str) -> DateTimeZone {
    DateTimeZone {
        date_time: text.into(),
        time_zone: "UTC".into(),
    }
}

fn weekly_standup() -> GraphEvent {
    GraphEvent {
        id: "m1".into(),
        ical_uid: Some("standup@contoso".into()),
        etag: Some("W/\"1\"".into()),
        subject: Some("Standup".into()),
        start: Some(at("2026-10-05T09:00:00.0000000")),
        end: Some(at("2026-10-05T09:15:00.0000000")),
        kind: Some("seriesMaster".into()),
        recurrence: Some(PatternedRecurrence {
            pattern: RecurrencePattern {
                kind: "weekly".into(),
                interval: 1,
                days_of_week: vec!["monday".into()],
                ..Default::default()
            },
            range: RecurrenceRange {
                kind: "numbered".into(),
                start_date: "2026-10-05".into(),
                number_of_occurrences: 10,
                ..Default::default()
            },
        }),
        cancelled_occurrences: vec!["OID.m1.2026-10-12".into()],
        ..GraphEvent::default()
    }
}

fn occurrence(id: &str, start: &str, subject: &str, kind: &str) -> GraphEvent {
    GraphEvent {
        id: id.into(),
        subject: Some(subject.into()),
        start: Some(at(start)),
        end: Some(at(&start.replace("09:00", "09:15"))),
        kind: Some(kind.into()),
        series_master_id: Some("m1".into()),
        original_start: Some(format!("{}Z", &start[..19])),
        etag: Some("W/\"2\"".into()),
        ..GraphEvent::default()
    }
}

/// A weekly Monday 09:00 meeting in Lisbon, as Graph hands it over in
/// UTC: 08:00 while summer time lasts. Outlook names Lisbon's zone
/// "GMT Standard Time".
fn lisbon_meeting() -> GraphEvent {
    GraphEvent {
        id: "m2".into(),
        ical_uid: Some("lisbon@contoso".into()),
        subject: Some("Weekly".into()),
        start: Some(at("2026-10-05T08:00:00.0000000")),
        end: Some(at("2026-10-05T08:30:00.0000000")),
        kind: Some("seriesMaster".into()),
        original_start_time_zone: Some("GMT Standard Time".into()),
        recurrence: Some(PatternedRecurrence {
            pattern: RecurrencePattern {
                kind: "weekly".into(),
                interval: 1,
                days_of_week: vec!["monday".into()],
                ..Default::default()
            },
            range: RecurrenceRange {
                kind: "noEnd".into(),
                start_date: "2026-10-05".into(),
                ..Default::default()
            },
        }),
        cancelled_occurrences: vec!["OID.m2.2026-10-12".into()],
        ..GraphEvent::default()
    }
}

/// Graph names a series only through its occurrences, so a test that
/// wants the series reads one of them too.
fn first_of_lisbon(master: GraphEvent) -> (GraphEvent, GraphEvent) {
    let first = GraphEvent {
        id: "m2o1".into(),
        kind: Some("occurrence".into()),
        series_master_id: Some("m2".into()),
        start: master.start.clone(),
        end: master.end.clone(),
        ..GraphEvent::default()
    };
    (master, first)
}

async fn read_all(h: &super::Outlook) -> mailrs_domain::calendar::EventPage {
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .event_changes("cal-1", None, None, crate::now_millis() - 365 * 86_400_000)
        .await
        .unwrap()
}

fn computers_zone() -> String {
    match mailrs_domain::calendar::local::zone().name() {
        "Etc/UTC" => "UTC".to_string(),
        name => name.to_string(),
    }
}

fn millis(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp_millis()
}

#[tokio::test]
async fn outlook_fields_do_not_stop_a_calendar_read() {
    use mailrs_graph::{Graph, MicrosoftClient, Session};
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "access", "expires_in": 3600,
            "scope": "Calendars.ReadWrite"
        })))
        .mount(&server)
        .await;
    let delta = format!(
        "{}/v1.0/me/calendarView/delta?$deltatoken=next",
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendars/cal-1/calendarView/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "o1", "type": "occurrence", "seriesMasterId": "m1"
            }, {
                "id": "single", "subject": "Appointment from Outlook",
                "start": {"dateTime": "2026-10-06T10:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-10-06T11:00:00", "timeZone": "UTC"},
                "body": {"contentType": null, "content": null},
                "location": {"displayName": null},
                "responseStatus": {"response": null},
                "isAllDay": null, "isCancelled": null, "isOrganizer": null,
                "isReminderOn": true, "reminderMinutesBeforeStart": -540
            }],
            "@odata.deltaLink": delta
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1.0/$batch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "responses": [{"id": "1", "status": 200, "body": {
                "id": "m1", "type": "seriesMaster", "subject": "Weekly meeting",
                "start": {"dateTime": "2026-10-05T09:00:00", "timeZone": null},
                "end": {"dateTime": "2026-10-05T09:30:00", "timeZone": "UTC"},
                "body": {"contentType": "html", "content": null},
                "location": {"displayName": null},
                "isReminderOn": true, "reminderMinutesBeforeStart": -540,
                "attendees": [{"emailAddress": {"address": "me@outlook.com"},
                               "status": {"response": null}}],
                "recurrence": {
                    "pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["monday"]},
                    "range": {"type": "numbered", "startDate": "2026-10-05", "numberOfOccurrences": 3}
                }
            }}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "id": "new", "subject": "Another Outlook appointment",
                "start": {"dateTime": "2026-10-07T12:00:00", "timeZone": "UTC"},
                "end": {"dateTime": "2026-10-07T13:00:00", "timeZone": "UTC"},
                "isReminderOn": true, "reminderMinutesBeforeStart": 15
            }],
            "@odata.deltaLink": delta
        })))
        .mount(&server)
        .await;
    let current = json!({
        "id": "single", "subject": "Appointment from Outlook",
        "start": {"dateTime": "2026-10-06T10:00:00", "timeZone": "UTC"},
        "end": {"dateTime": "2026-10-06T11:00:00", "timeZone": "UTC"},
        "isReminderOn": true, "reminderMinutesBeforeStart": -540
    });
    Mock::given(method("GET"))
        .and(path("/v1.0/me/events/single"))
        .respond_with(ResponseTemplate::new(200).set_body_json(current.clone()))
        .mount(&server)
        .await;
    let mut updated = current;
    updated["subject"] = json!("Renamed appointment");
    Mock::given(method("PATCH"))
        .and(path("/v1.0/me/events/single"))
        .respond_with(ResponseTemplate::new(200).set_body_json(updated))
        .expect(1)
        .mount(&server)
        .await;
    let client = MicrosoftClient::new("test-client").with_endpoints(
        format!("{}/authorize", server.uri()),
        format!("{}/token", server.uri()),
    );
    let graph = Graph::with_base(
        Arc::new(Session::new(client, "refresh")),
        &format!("{}/v1.0/", server.uri()),
    )
    .unwrap();
    let adapter = crate::services::Microsoft::new(
        Arc::new(graph),
        crate::services::MicrosoftSettings {
            shared: false,
            address: "me@outlook.com".into(),
            provider_name: "Microsoft 365".into(),
            window_days: 30,
        },
    );
    let from = millis("2026-10-01T00:00:00Z");
    let page = adapter
        .event_changes("cal-1", None, None, from)
        .await
        .unwrap();
    assert_eq!(page.events.len(), 2);
    let single = page.events.iter().find(|e| e.id == "single").unwrap();
    assert_eq!(single.start, millis("2026-10-06T10:00:00Z"));
    assert_eq!(single.title, "Appointment from Outlook");
    assert_eq!(single.status, Status::Confirmed);
    assert!(!single.all_day);
    assert!(single.place.is_empty());
    assert!(single.description.is_empty());
    assert_eq!(single.reminders, None);
    let mut renamed = single.clone();
    renamed.title = "Renamed appointment".into();
    let saved = adapter
        .put_event(&renamed, None, false, Notify::Guests)
        .await
        .unwrap();
    assert_eq!(saved.title, renamed.title);
    assert_eq!(saved.reminders, None);
    let requests = server.received_requests().await.unwrap();
    let patch = requests
        .iter()
        .find(|r| r.method.as_str() == "PATCH")
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&patch.body).unwrap();
    assert!(body.get("isReminderOn").is_none());
    assert!(body.get("reminderMinutesBeforeStart").is_none());
    let master = page.events.iter().find(|e| e.id == "m1").unwrap();
    assert_eq!(master.start, millis("2026-10-05T09:00:00Z"));
    assert_eq!(master.reminders, None);
    assert_eq!(
        master.rules,
        ["RRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO;COUNT=3"]
    );
    let next = adapter
        .event_changes("cal-1", page.next_sync.as_deref(), None, from)
        .await
        .unwrap();
    assert_eq!(next.events.len(), 1);
    assert_eq!(next.events[0].title, "Another Outlook appointment");
    assert_eq!(next.events[0].reminders.as_ref().unwrap()[0].minutes, 15);
}

#[tokio::test]
async fn outlook_reminders_keep_before_start_times_and_disabled_state() {
    let h = outlook().await;
    let cases = [
        ("before", true, Some(15), Some(vec![15_u32])),
        ("at-start", true, Some(0), Some(vec![0])),
        ("default", true, None, Some(vec![15])),
        ("after", true, Some(-540), None),
        ("disabled", false, Some(-540), Some(vec![])),
    ];
    for (id, on, minutes, _) in &cases {
        h.fake.put_event(
            "cal-1",
            GraphEvent {
                id: (*id).into(),
                start: Some(at("2026-10-06T10:00:00")),
                end: Some(at("2026-10-06T11:00:00")),
                is_reminder_on: Some(*on),
                reminder_minutes_before_start: *minutes,
                ..GraphEvent::default()
            },
        );
    }
    let page = read_all(&h).await;
    assert_eq!(page.events.len(), cases.len());
    for (id, _, _, expected) in cases {
        let event = page.events.iter().find(|event| event.id == id).unwrap();
        let actual = event.reminders.as_ref().map(|reminders| {
            reminders
                .iter()
                .map(|reminder| reminder.minutes)
                .collect::<Vec<_>>()
        });
        assert_eq!(actual, expected, "{id}");
    }
}

/// The owner's series from 2026-10-05: "test event", Monday to Friday,
/// 08:00 to 09:00 UTC, made in Penguin Mail.
fn weekday_series() -> GraphEvent {
    GraphEvent {
        id: "w1".into(),
        ical_uid: Some("w1@outlook".into()),
        subject: Some("test event".into()),
        start: Some(at("2026-10-05T08:00:00.0000000")),
        end: Some(at("2026-10-05T09:00:00.0000000")),
        kind: Some("seriesMaster".into()),
        recurrence: Some(PatternedRecurrence {
            pattern: RecurrencePattern {
                kind: "weekly".into(),
                interval: 1,
                days_of_week: ["monday", "tuesday", "wednesday", "thursday", "friday"]
                    .map(String::from)
                    .to_vec(),
                ..Default::default()
            },
            range: RecurrenceRange {
                kind: "noEnd".into(),
                start_date: "2026-10-05".into(),
                ..Default::default()
            },
        }),
        ..GraphEvent::default()
    }
}

/// An occurrence of `weekday_series` moved in Outlook on the web: Graph
/// holds the start it replaced, which its calendar-view delta leaves out.
fn moved(id: &str, day: &str, to: &str) -> GraphEvent {
    GraphEvent {
        id: id.into(),
        subject: Some("test event".into()),
        start: Some(at(&format!("{day}T{to}:00.0000000"))),
        end: Some(at(&format!("{day}T09:30:00.0000000"))),
        kind: Some("exception".into()),
        series_master_id: Some("w1".into()),
        original_start: Some(format!("{day}T08:00:00Z")),
        ..GraphEvent::default()
    }
}

fn copy_of(h: &super::Outlook) -> CalendarCopy<Connected> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    CalendarCopy::new(Arc::new(Connected(connected)), h.db.clone())
}

/// When each occurrence the copy shows on `day` starts, as UTC `HH:MM`.
async fn shown_on(h: &super::Outlook, day: &str) -> Vec<String> {
    let account = h.account_id;
    let from = millis(&format!("{day}T00:00:00Z"));
    let mut shown =
        h.db.read(move |c| {
            store::occurrences(
                c,
                &[account],
                from,
                from + 86_400_000,
                store::CalendarScope::Shown,
            )
        })
        .await
        .unwrap();
    shown.sort_by_key(|o| o.start);
    shown
        .iter()
        .map(|o| {
            Utc.timestamp_millis_opt(o.start)
                .unwrap()
                .format("%H:%M")
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn calendars_come_with_their_colour_access_and_teams_support() {
    let h = outlook().await;
    h.fake.with(|s| {
        s.calendars[0].allowed_online_meeting_providers = vec!["teamsForBusiness".into()];
    });
    // A personal Outlook account answers "unknown" here (seen live on
    // 2026-11-29): no Teams.
    h.fake.add_calendar(GraphCalendar {
        id: "cal-2".into(),
        name: "Holidays".into(),
        can_edit: false,
        allowed_online_meeting_providers: vec!["unknown".into()],
        ..GraphCalendar::default()
    });
    let list = h
        .sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .calendars()
        .await
        .unwrap();
    let main = list.iter().find(|c| c.id == "cal-1").unwrap();
    assert!(main.primary && main.access == Access::Owner && main.color == "#0078d4");
    let holidays = list.iter().find(|c| c.id == "cal-2").unwrap();
    assert!(main.supports_teams);
    assert!(!holidays.supports_teams);
    assert_eq!(holidays.access, Access::Reader);
    assert!(holidays.color.starts_with('#'));
}

#[tokio::test]
async fn a_series_arrives_once_with_its_rule_its_gaps_and_its_changed_occurrence() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o1", "2026-10-05T09:00:00.0000000", "Standup", "occurrence"),
    );
    h.fake.put_event(
        "cal-1",
        occurrence(
            "o3",
            "2026-10-19T09:00:00.0000000",
            "Standup, long one",
            "exception",
        ),
    );
    let page = read_all(&h).await;
    let master = page.events.iter().find(|e| e.id == "m1").unwrap();
    assert!(
        master
            .rules
            .contains(&"RRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO;COUNT=10".to_string())
    );
    assert!(
        master
            .rules
            .contains(&"EXDATE:20261012T090000Z".to_string()),
        "{:?}",
        master.rules
    );
    let changed = page.events.iter().find(|e| e.id == "o3").unwrap();
    assert_eq!(changed.series.as_deref(), Some("m1"));
    assert_eq!(changed.original_start, Some(millis("2026-10-19T09:00:00Z")));
    assert!(
        page.events.iter().all(|e| e.id != "o1"),
        "a plain occurrence is the rule's to expand"
    );
    assert!(page.next_sync.is_some());
}

/// B6: the series keeps Lisbon's clock, so the meeting stays at 09:00
/// there when the clocks go back on 2026-10-25.
#[tokio::test]
async fn a_weekly_lisbon_meeting_stays_at_nine_after_the_clocks_change() {
    let h = outlook().await;
    let (master, first) = first_of_lisbon(lisbon_meeting());
    h.fake.put_event("cal-1", master);
    h.fake.put_event("cal-1", first);
    let page = read_all(&h).await;
    let series = page.events.iter().find(|e| e.id == "m2").unwrap();
    assert_eq!(
        series.zone, "Europe/London",
        "the zone Outlook names, as the database spells it"
    );
    assert!(
        series
            .rules
            .contains(&"EXDATE;TZID=Europe/London:20261012T090000".to_string()),
        "{:?}",
        series.rules
    );
    let lisbon: chrono_tz::Tz = "Europe/Lisbon".parse().unwrap();
    let times: Vec<_> = mailrs_domain::calendar::expand(
        series,
        millis("2026-10-01T00:00:00Z"),
        millis("2026-11-10T00:00:00Z"),
    )
    .into_iter()
    .map(|(start, _)| {
        Utc.timestamp_millis_opt(start)
            .unwrap()
            .with_timezone(&lisbon)
            .format("%m-%d %H:%M")
            .to_string()
    })
    .collect();
    // The 12th is cancelled; the 26th is after the change.
    assert_eq!(
        times,
        [
            "10-05 09:00",
            "10-19 09:00",
            "10-26 09:00",
            "11-02 09:00",
            "11-09 09:00"
        ]
    );
}

#[tokio::test]
async fn a_zone_outlook_names_that_the_table_lacks_reads_in_the_computers_zone() {
    let h = outlook().await;
    let (master, first) = first_of_lisbon(GraphEvent {
        original_start_time_zone: Some("Mars Standard Time".into()),
        ..lisbon_meeting()
    });
    h.fake.put_event("cal-1", master);
    h.fake.put_event("cal-1", first);
    let page = read_all(&h).await;
    assert_eq!(
        page.events.iter().find(|e| e.id == "m2").unwrap().zone,
        computers_zone()
    );
}

#[tokio::test]
async fn a_series_made_here_is_written_in_its_own_zone() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let local = Event {
        calendar: "cal-1".into(),
        id: "pmweekly".into(),
        title: "Weekly".into(),
        start: millis("2026-10-05T08:00:00Z"),
        end: millis("2026-10-05T08:30:00Z"),
        zone: "Europe/Lisbon".into(),
        busy: true,
        rules: vec!["RRULE:FREQ=WEEKLY;BYDAY=MO".into()],
        ..Event::default()
    };
    let made = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    let stored = h.fake.with(|s| s.events[&made.id].1.clone());
    let start = stored.start.unwrap();
    assert_eq!(
        (start.date_time.as_str(), start.time_zone.as_str()),
        ("2026-10-05T09:00:00", "GMT Standard Time")
    );
    let recurrence = stored.recurrence.unwrap();
    assert_eq!(
        recurrence.range.recurrence_time_zone.as_deref(),
        Some("GMT Standard Time")
    );
    assert_eq!(recurrence.pattern.days_of_week, vec!["monday".to_string()]);
    assert_eq!(
        made.start, local.start,
        "the instant survives the round trip"
    );
}

#[tokio::test]
async fn a_repeat_outlook_cannot_hold_is_refused_in_plain_words() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let hourly = Event {
        calendar: "cal-1".into(),
        id: "pmhour".into(),
        rules: vec!["RRULE:FREQ=HOURLY".into()],
        ..Event::default()
    };
    let answer = calendar
        .put_event(&hourly, None, true, Notify::Guests)
        .await;
    assert!(
        matches!(answer, Err(BackendError::Refused(line)) if line.contains("Outlook cannot repeat"))
    );
}

#[tokio::test]
async fn teams_is_requested_with_the_invitation_and_read_back_as_a_join_link() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let mut local = Event {
        calendar: "cal-1".into(),
        id: "pmteams".into(),
        // The retry finds the first try's event by this.
        uid: "teams@penguin".into(),
        title: "Planning".into(),
        start: 1_790_000_000_000,
        end: 1_790_003_600_000,
        zone: "UTC".into(),
        busy: true,
        teams_request: true,
        guests: vec![mailrs_domain::calendar::Guest {
            email: "ana@example.com".into(),
            ..Default::default()
        }],
        ..Event::default()
    };
    let made = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    assert_eq!(
        made.conference.as_deref(),
        Some(format!("https://teams.microsoft.com/meet/{}", made.id).as_str())
    );
    let retried = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    assert_eq!(made.id, retried.id);
    assert_eq!(made.conference, retried.conference);
    h.fake.with(|s| {
        // The first try's body; the retry went as a change of the event.
        let body = s.event_bodies.first().unwrap();
        assert_eq!(
            body["attendees"][0]["emailAddress"]["address"],
            "ana@example.com"
        );
        assert_eq!(body["isOnlineMeeting"], true);
        assert_eq!(body["onlineMeetingProvider"], "teamsForBusiness");
    });

    local.id = "pminperson".into();
    local.teams_request = false;
    let in_person = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    assert!(in_person.conference.is_none());
    h.fake.with(|s| {
        assert!(
            s.event_bodies
                .last()
                .unwrap()
                .get("isOnlineMeeting")
                .is_none()
        )
    });

    local.id = "pmsolo".into();
    local.teams_request = true;
    local.guests.clear();
    let solo = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    assert!(solo.conference.is_none());
}

#[tokio::test]
async fn a_tenant_without_teams_still_gets_the_invitation() {
    for err in [
        GraphError::AccessDenied {
            code: "ErrorAccessDenied".into(),
        },
        GraphError::Http {
            status: 400,
            code: "ErrorInvalidRequest".into(),
            message: "Teams meetings are turned off".into(),
        },
    ] {
        let h = outlook().await;
        h.fake.with(|s| s.teams_refused = Some(err));
        let calendar = h.sync.services().calendar.clone().unwrap();
        let local = Event {
            calendar: "cal-1".into(),
            id: "pmnoteams".into(),
            title: "Planning".into(),
            start: 1_790_000_000_000,
            end: 1_790_003_600_000,
            zone: "UTC".into(),
            busy: true,
            teams_request: true,
            guests: vec![mailrs_domain::calendar::Guest {
                email: "ana@example.com".into(),
                ..Default::default()
            }],
            ..Event::default()
        };
        let made = calendar
            .put_event(&local, None, true, Notify::Guests)
            .await
            .unwrap();
        assert!(made.teams_refused && made.conference.is_none());
        h.fake.with(|s| {
            assert!(
                s.event_bodies
                    .last()
                    .unwrap()
                    .get("isOnlineMeeting")
                    .is_none()
            );
        });
    }
}

#[tokio::test]
async fn a_new_event_takes_graphs_id_and_names_its_own_as_the_transaction() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let local = Event {
        calendar: "cal-1".into(),
        id: "pmabc".into(),
        title: "Dentist".into(),
        start: 1_790_000_000_000,
        end: 1_790_003_600_000,
        zone: "UTC".into(),
        busy: true,
        ..Event::default()
    };
    let made = calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap();
    assert_ne!(made.id, "pmabc");
    assert_eq!(made.title, "Dentist");
    assert!(h.fake.with(|s| s.transactions.contains_key("pmabc")));
}

#[tokio::test]
async fn an_edit_against_an_old_version_is_turned_down() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "e1".into(),
            etag: Some("W/\"9\"".into()),
            subject: Some("A".into()),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let stale = Event {
        calendar: "cal-1".into(),
        id: "e1".into(),
        title: "B".into(),
        ..Event::default()
    };
    let answer = calendar
        .put_event(&stale, Some("W/\"1\""), false, Notify::Guests)
        .await;
    assert!(matches!(answer, Err(BackendError::Changed)));
}

#[tokio::test]
async fn changing_one_occurrence_reaches_graphs_instance() {
    let h = outlook().await;
    let master = weekly_standup();
    h.fake.put_event("cal-1", master.clone());
    h.fake.put_event(
        "cal-1",
        occurrence("o2", "2026-10-26T09:00:00.0000000", "Standup", "occurrence"),
    );
    let page = read_all(&h).await;
    let series = page.events.iter().find(|e| e.id == "m1").unwrap();
    let original = millis("2026-10-26T09:00:00Z");
    let moved = Event {
        id: occurrence_id(series, original),
        series: Some("m1".into()),
        original_start: Some(original),
        title: "Standup, moved".into(),
        ..series.clone()
    };
    h.sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .put_event(&moved, None, false, Notify::Guests)
        .await
        .unwrap();
    assert_eq!(
        h.fake.with(|s| s.events["o2"].1.subject.clone()).as_deref(),
        Some("Standup, moved")
    );
}

#[tokio::test]
async fn deleting_one_occurrence_deletes_graphs_instance() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o2", "2026-10-26T09:00:00.0000000", "Standup", "occurrence"),
    );
    let series = read_all(&h)
        .await
        .events
        .into_iter()
        .find(|e| e.id == "m1")
        .unwrap();
    let id = occurrence_id(&series, millis("2026-10-26T09:00:00Z"));
    h.sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .remove_event("cal-1", &id, None, Notify::Guests)
        .await
        .unwrap();
    assert!(h.fake.with(|s| !s.events.contains_key("o2")));
}

#[tokio::test]
async fn an_event_gone_from_graph_is_listed_as_removed_on_the_next_read() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "e1".into(),
            subject: Some("A".into()),
            start: Some(at("2026-10-05T10:00:00.0000000")),
            end: Some(at("2026-10-05T11:00:00.0000000")),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let first = calendar
        .event_changes("cal-1", None, None, 0)
        .await
        .unwrap();
    let token = first.next_sync.unwrap();
    h.fake.delete_event("e1", None).await.unwrap();
    let next = calendar
        .event_changes("cal-1", Some(&token), None, 0)
        .await
        .unwrap();
    assert_eq!(next.removed, vec!["e1".to_string()]);
}

#[tokio::test]
async fn declining_one_occurrence_is_not_taken_for_a_deletion() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o2", "2026-10-26T09:00:00.0000000", "Standup", "occurrence"),
    );
    let series = read_all(&h)
        .await
        .events
        .into_iter()
        .find(|e| e.id == "m1")
        .unwrap();
    let id = occurrence_id(&series, millis("2026-10-26T09:00:00Z"));
    let answer = h
        .sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .answer_event("cal-1", &id, "me@outlook.com", Answer::No, None)
        .await;
    assert!(
        h.fake.with(|s| s.responses.iter().any(|r| r.event == "o2")),
        "Graph took the decline"
    );
    assert!(
        answer.is_ok(),
        "a decline Graph took is not an error: {answer:?}"
    );
}

#[tokio::test]
async fn answering_an_event_on_the_calendar_answers_the_event() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "i1".into(),
            subject: Some("Party".into()),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let held = calendar
        .answer_event("cal-1", "i1", "me@outlook.com", Answer::Maybe, None)
        .await
        .unwrap();
    assert_eq!(held.id, "i1");
    assert_eq!(
        h.fake.with(|s| s.events["i1"].1.response_status.clone()),
        Some(ResponseStatus {
            response: "tentativelyAccepted".into()
        })
    );
}

/// One meeting as three copies: the account's own invitation, a meeting
/// the account organizes, and the organizer's copy of someone else's
/// meeting read through a calendar they share with the account. Graph
/// refuses an answer to the last ("you're the meeting organizer"), so
/// only it leaves the account out of its guests and offers no answer.
#[tokio::test]
async fn the_organizers_shared_copy_of_a_meeting_offers_the_account_no_answer() {
    let h = outlook().await;
    let person = |address: &str| EmailAddress {
        name: None,
        address: Some(address.into()),
    };
    let meeting = |id: &str, organizer: &str, is_organizer: bool| GraphEvent {
        id: id.into(),
        ical_uid: Some(format!("{id}@outlook")),
        subject: Some("Sea day".into()),
        start: Some(at("2026-10-05T09:00:00.0000000")),
        end: Some(at("2026-10-05T10:00:00.0000000")),
        is_organizer,
        organizer: Some(mailrs_graph::Recipient {
            email_address: person(organizer),
        }),
        attendees: vec![Attendee {
            email_address: person("me@outlook.com"),
            status: None,
            kind: Some("required".into()),
        }],
        ..GraphEvent::default()
    };
    h.fake
        .put_event("cal-1", meeting("invited", "anja@outlook.com", false));
    h.fake
        .put_event("cal-1", meeting("mine", "me@outlook.com", true));
    h.fake
        .put_event("cal-1", meeting("shared", "anja@outlook.com", true));
    let page = read_all(&h).await;
    let me_of = |id: &str| {
        page.events
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .guests
            .iter()
            .any(|g| g.me)
    };
    assert!(me_of("invited"), "the account answers its own invitation");
    assert!(
        me_of("mine"),
        "the account is still a guest of its own meeting"
    );
    assert!(
        !me_of("shared"),
        "the organizer's shared copy takes no answer from the account"
    );
}

#[tokio::test]
async fn an_organization_that_blocks_the_calendar_turns_it_off() {
    let h = outlook().await;
    h.fake.refuse(
        Area::Calendar,
        GraphError::AccessDenied {
            code: "ErrorAccessDenied".into(),
        },
    );
    let answer = h
        .sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .calendars()
        .await;
    assert!(matches!(answer, Err(BackendError::Unsupported)));
    assert!(!h.sync.services().offers().calendar);
}

/// A colleague takes back a shared calendar: Graph's 403 for that calendar
/// is its own, and leaves the account's calendar service on.
#[tokio::test]
async fn one_calendar_that_says_no_leaves_the_calendar_service_on() {
    let h = outlook().await;
    h.fake.refuse(
        Area::Calendar,
        GraphError::AccessDenied {
            code: "ErrorAccessDenied".into(),
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let answer = calendar.event_changes("cal-1", None, None, 0).await;
    assert!(
        matches!(answer, Err(BackendError::Forbidden(_))),
        "{answer:?}"
    );
    assert!(h.sync.services().offers().calendar);
}

#[tokio::test]
async fn a_calendar_the_person_did_not_grant_asks_for_the_permission() {
    let h = outlook().await;
    h.fake.withhold("Calendars.ReadWrite");
    h.fake.refuse(
        Area::Calendar,
        GraphError::AccessDenied {
            code: "ErrorAccessDenied".into(),
        },
    );
    let answer = h
        .sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .calendars()
        .await;
    assert!(matches!(answer, Err(BackendError::NeedsPermission)));
}

#[tokio::test]
async fn the_window_moves_on_once_a_month_has_passed() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let old_end = crate::now_millis() + 700 * 86_400_000 - 40 * 86_400_000;
    let token = serde_json::json!({ "end": old_end, "link": "fake:delta:cal-1:0", "series": [], "shape": 2 }).to_string();
    let answer = calendar.event_changes("cal-1", Some(&token), None, 0).await;
    assert!(matches!(answer, Err(BackendError::StateLost)));
}

#[tokio::test]
async fn a_cancelled_event_says_so_and_a_free_one_blocks_nothing() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "c1".into(),
            is_cancelled: true,
            start: Some(at("2026-10-05T10:00:00.0000000")),
            end: Some(at("2026-10-05T11:00:00.0000000")),
            ..GraphEvent::default()
        },
    );
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "f1".into(),
            show_as: Some("free".into()),
            start: Some(at("2026-10-05T12:00:00.0000000")),
            end: Some(at("2026-10-05T13:00:00.0000000")),
            ..GraphEvent::default()
        },
    );
    let page = read_all(&h).await;
    assert_eq!(
        page.events.iter().find(|e| e.id == "c1").unwrap().status,
        Status::Cancelled
    );
    assert!(!page.events.iter().find(|e| e.id == "f1").unwrap().busy);
}

#[tokio::test]
async fn an_event_range_pages_one_calendar() {
    let h = outlook().await;
    for n in 0..120 {
        let (start, end) = (
            format!("2026-10-05T{:02}:{:02}:00.0000000", n / 60, n % 60),
            format!("2026-10-05T{:02}:{:02}:30.0000000", n / 60, n % 60),
        );
        h.fake.put_event(
            "cal-1",
            GraphEvent {
                id: format!("r{n}"),
                start: Some(at(&start)),
                end: Some(at(&end)),
                ..GraphEvent::default()
            },
        );
    }
    let calendar = h.sync.services().calendar.clone().unwrap();
    let (from, to) = (
        millis("2026-10-05T00:00:00Z"),
        millis("2026-10-06T00:00:00Z"),
    );
    let first = calendar.event_range("cal-1", from, to, None).await.unwrap();
    assert_eq!(first.events.len(), 100);
    let second = calendar
        .event_range("cal-1", from, to, first.next_page.as_deref())
        .await
        .unwrap();
    assert_eq!((second.events.len(), second.next_page), (20, None));
}

#[tokio::test]
async fn the_clash_line_leaves_out_free_cancelled_declined_and_all_day_events() {
    let h = outlook().await;
    let timed = |id: &str, hour: u32| GraphEvent {
        id: id.into(),
        subject: Some(id.into()),
        ical_uid: Some(format!("{id}@x")),
        start: Some(at(&format!("2026-10-05T{hour:02}:00:00.0000000"))),
        end: Some(at(&format!("2026-10-05T{hour:02}:30:00.0000000"))),
        ..GraphEvent::default()
    };
    h.fake.put_event("cal-1", timed("busy", 9));
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            show_as: Some("free".into()),
            ..timed("free", 10)
        },
    );
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            is_cancelled: true,
            ..timed("cancelled", 11)
        },
    );
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            response_status: Some(ResponseStatus {
                response: "declined".into(),
            }),
            ..timed("declined", 12)
        },
    );
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            is_all_day: true,
            ..timed("allday", 13)
        },
    );
    let connected = Arc::new(Connected(HashMap::from([(
        h.account_id,
        Arc::clone(&h.sync),
    )])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), h.db.clone()));
    copy.refresh(h.account_id, millis("2026-10-01T00:00:00Z"))
        .await
        .unwrap();
    let invitation = mailrs_domain::invitation::read(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:offsite@contoso\r\nSUMMARY:Offsite\r\n\
         DTSTART:20261005T080000Z\r\nDTEND:20261005T140000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    let busy = crate::Invitations::new(connected, h.db.clone(), copy)
        .busy(h.account_id, &invitation)
        .await
        .unwrap();
    assert_eq!(busy, ["busy"]);
}

/// The card's series line reads the copy, so opening an invitation to one
/// Monday of the stand-up asks Graph nothing.
#[tokio::test]
async fn the_series_line_comes_from_the_copy_with_no_graph_call() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o1", "2026-10-05T09:00:00.0000000", "Standup", "occurrence"),
    );
    let connected = Arc::new(Connected(HashMap::from([(
        h.account_id,
        Arc::clone(&h.sync),
    )])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), h.db.clone()));
    copy.refresh(h.account_id, millis("2026-10-01T00:00:00Z"))
        .await
        .unwrap();
    h.fake.refuse(
        Area::Calendar,
        GraphError::Network("Graph was asked".into()),
    );
    let invitations = crate::Invitations::new(connected, h.db.clone(), copy);
    let invitation = mailrs_domain::invitation::read(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:standup@contoso\r\n\
         RECURRENCE-ID:20261019T090000Z\r\nSUMMARY:Standup\r\nDTSTART:20261019T090000Z\r\n\
         DTEND:20261019T091500Z\r\nORGANIZER:mailto:boss@contoso.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
    .unwrap();
    // Ten Mondays from the 5th, less the 12th, which Graph cancelled, less
    // the 5th, which is before the 14th: eight remain.
    assert_eq!(
        invitations
            .series(h.account_id, &invitation, millis("2026-10-14T00:00:00Z"))
            .await
            .unwrap()
            .as_deref(),
        Some("Every Monday, 8 left")
    );
}

#[tokio::test]
async fn importing_a_known_uid_updates_it_and_a_new_one_invites_nobody() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "k1".into(),
            ical_uid: Some("known@x".into()),
            subject: Some("Old".into()),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let known = Event {
        calendar: "cal-1".into(),
        uid: "known@x".into(),
        title: "New".into(),
        ..Event::default()
    };
    let kept = calendar.import_event(&known).await.unwrap();
    assert_eq!((kept.id.as_str(), kept.title.as_str()), ("k1", "New"));
    assert_eq!(h.fake.with(|s| s.events.len()), 1);
    let guest = mailrs_domain::calendar::Guest {
        email: "bo@example.com".into(),
        ..Default::default()
    };
    let fresh = Event {
        calendar: "cal-1".into(),
        id: "pmx".into(),
        uid: "fresh@x".into(),
        title: "Fresh".into(),
        guests: vec![guest],
        ..Event::default()
    };
    let made = calendar.import_event(&fresh).await.unwrap();
    assert!(h.fake.with(|s| s.events[&made.id].1.attendees.is_empty()));
}

#[tokio::test]
async fn a_file_opened_twice_finds_the_event_the_first_time_made() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let file = Event {
        calendar: "cal-1".into(),
        id: "pm1".into(),
        uid: "file@x".into(),
        title: "Offsite".into(),
        ..Event::default()
    };
    let first = calendar.import_event(&file).await.unwrap();
    assert_eq!(first.uid, "file@x", "Graph's own UID is not the file's");
    let again = calendar.import_event(&file).await.unwrap();
    assert_eq!(again.id, first.id);
    assert_eq!(h.fake.with(|s| s.events.len()), 1);
}

/// The events of a file have no ids of their own. Sent with the same empty
/// `transactionId`, the second was refused as one Graph had seen.
#[tokio::test]
async fn a_file_with_two_events_makes_both() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    for uid in ["one@x", "two@x"] {
        let event = Event {
            calendar: "cal-1".into(),
            uid: uid.into(),
            title: uid.into(),
            ..Event::default()
        };
        let made = calendar.import_event(&event).await.unwrap();
        assert_eq!(made.uid, uid);
    }
    assert_eq!(h.fake.with(|s| s.events.len()), 2);
}

#[tokio::test]
async fn importing_a_file_for_a_meeting_on_the_calendar_keeps_its_guests_and_its_repeat() {
    let h = outlook().await;
    let guest = Attendee {
        email_address: EmailAddress {
            name: None,
            address: Some("ann@example.com".into()),
        },
        status: None,
        kind: Some("required".into()),
    };
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            attendees: vec![guest],
            is_organizer: true,
            ..weekly_standup()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let file = Event {
        calendar: "cal-1".into(),
        uid: "standup@contoso".into(),
        title: "Standup, from the file".into(),
        start: millis("2026-10-19T09:00:00Z"),
        end: millis("2026-10-19T09:15:00Z"),
        ..Event::default()
    };
    calendar.import_event(&file).await.unwrap();
    let held = h.fake.with(|s| s.events["m1"].1.clone());
    assert_eq!(
        held.attendees.len(),
        1,
        "no guest is dropped, so nobody is mailed a cancellation"
    );
    assert!(
        held.recurrence.is_some(),
        "a file without a repeat leaves the series repeating"
    );
    assert_eq!(
        held.start,
        weekly_standup().start,
        "the series does not move to one occurrence's time"
    );
}

#[tokio::test]
async fn importing_a_known_uid_answers_with_the_calendar_that_holds_it() {
    let h = outlook().await;
    h.fake.with(|s| {
        s.calendars.push(GraphCalendar {
            id: "cal-2".into(),
            name: "Team".into(),
            can_edit: true,
            ..GraphCalendar::default()
        })
    });
    h.fake.put_event(
        "cal-2",
        GraphEvent {
            id: "k2".into(),
            ical_uid: Some("team@x".into()),
            subject: Some("Old".into()),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let file = Event {
        calendar: "cal-1".into(),
        uid: "team@x".into(),
        title: "New".into(),
        ..Event::default()
    };
    let kept = calendar.import_event(&file).await.unwrap();
    assert_eq!((kept.id.as_str(), kept.calendar.as_str()), ("k2", "cal-2"));
}

#[tokio::test]
async fn the_calendar_list_can_be_made_renamed_recolored_and_deleted() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let made = calendar
        .edit_list(
            "",
            &ListEdit::Create {
                name: "Work".into(),
                color: "#87d28e".into(),
                zone: String::new(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (made.name.as_str(), made.color.as_str()),
        ("Work", "#87d28e")
    );
    let renamed = calendar
        .edit_list(&made.id, &ListEdit::Rename { name: "Job".into() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renamed.name, "Job");
    let colored = calendar
        .edit_list(
            &made.id,
            &ListEdit::Recolor {
                color: "#f19696".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(colored.color, "#f19696");
    assert!(
        calendar
            .edit_list(&made.id, &ListEdit::Delete)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(h.fake.with(|s| s.calendars.len()), 1);
}

/// An `Unsupported` answer keeps a queued change for good, and every later
/// calendar change of the account waits behind it. What Outlook can never
/// do is a refusal, which drops the change and says why.
#[tokio::test]
async fn what_outlook_cannot_do_is_refused_never_unsupported() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let plain = |answer: Result<(), BackendError>| match answer {
        Err(BackendError::Refused(line)) => assert!(!line.is_empty()),
        other => panic!("expected a refusal, got {other:?}"),
    };
    let event = Event {
        calendar: "cal-1".into(),
        id: "e".into(),
        ..Event::default()
    };
    plain(
        calendar
            .move_event(&event, "cal-2", Notify::Guests)
            .await
            .map(|_| ()),
    );
    plain(
        calendar
            .upload_attachment(&Attachment::default(), Default::default())
            .await
            .map(|_| ()),
    );
    plain(calendar.share_file("f", "a@b.c").await);
    for edit in [
        ListEdit::Unsubscribe,
        ListEdit::Hide { hidden: true },
        ListEdit::Subscribe {
            url: "https://example.com/a.ics".into(),
        },
        ListEdit::Add,
    ] {
        plain(calendar.edit_list("cal-1", &edit).await.map(|_| ()));
    }
}

#[tokio::test]
async fn graph_mails_guests_whatever_the_person_chose_so_nobody_is_not_offered() {
    let h = outlook().await;
    assert!(!h.sync.services().offers().quiet_changes);
    let calendar = h.sync.services().calendar.clone().unwrap();
    let guest = |email: &str| Attendee {
        email_address: EmailAddress {
            address: Some(email.into()),
            name: None,
        },
        ..Attendee::default()
    };
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "g1".into(),
            attendees: vec![guest("ana@example.com")],
            ..GraphEvent::default()
        },
    );
    // A change asked to stay quiet still goes through; Graph does the mailing.
    let held = Event {
        calendar: "cal-1".into(),
        id: "g1".into(),
        title: "Moved".into(),
        ..Event::default()
    };
    calendar
        .put_event(&held, None, false, Notify::Nobody)
        .await
        .unwrap();
    assert_eq!(
        h.fake.with(|s| s.events["g1"].1.subject.clone()).as_deref(),
        Some("Moved")
    );
}

async fn weekly_made_here(h: &super::Outlook) -> Event {
    let calendar = h.sync.services().calendar.clone().unwrap();
    let local = Event {
        calendar: "cal-1".into(),
        id: "pmrepeat".into(),
        title: "Weekly".into(),
        start: millis("2026-10-05T08:00:00Z"),
        end: millis("2026-10-05T08:30:00Z"),
        zone: "UTC".into(),
        busy: true,
        rules: vec!["RRULE:FREQ=WEEKLY;BYDAY=MO".into()],
        ..Event::default()
    };
    calendar
        .put_event(&local, None, true, Notify::Guests)
        .await
        .unwrap()
}

#[tokio::test]
async fn saving_a_series_with_no_repeat_tells_outlook_to_stop_repeating_it() {
    let h = outlook().await;
    let made = weekly_made_here(&h).await;
    assert!(h.fake.with(|s| s.events[&made.id].1.recurrence.is_some()));
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .put_event(
            &Event {
                rules: Vec::new(),
                ..made.clone()
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert_eq!(
        sent.get("recurrence"),
        Some(&serde_json::Value::Null),
        "{sent}"
    );
    assert!(h.fake.with(|s| s.events[&made.id].1.recurrence.is_none()));
}

#[tokio::test]
async fn an_out_of_office_made_here_goes_to_graph_as_oof_and_comes_back_as_one() {
    use mailrs_domain::calendar::{Decline, Kind};
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let away = Event {
        calendar: "cal-1".into(),
        id: "pmaway".into(),
        title: "Out of office".into(),
        start: crate::now_millis() + 86_400_000,
        end: crate::now_millis() + 2 * 86_400_000,
        zone: "UTC".into(),
        busy: true,
        kind: Kind::OutOfOffice(Decline::default()),
        ..Event::default()
    };
    let made = calendar
        .put_event(&away, None, true, Notify::Guests)
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert_eq!(sent["showAs"], "oof");
    assert_eq!(
        made.kind,
        Kind::OutOfOffice(Decline::default()),
        "Graph's answer reads back as out of office"
    );
    let page = read_all(&h).await;
    let read = page.events.iter().find(|e| e.id == made.id).unwrap();
    assert!(
        matches!(read.kind, Kind::OutOfOffice(_)),
        "the next read keeps it"
    );
    assert!(read.busy);
}

#[tokio::test]
async fn an_edit_that_leaves_the_repeat_and_the_times_sends_neither() {
    let h = outlook().await;
    let made = weekly_made_here(&h).await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .put_event(
            &Event {
                title: "Weekly, renamed".into(),
                ..made.clone()
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    for key in ["recurrence", "start", "end", "isAllDay"] {
        assert!(sent.get(key).is_none(), "{key} in {sent}");
    }
    assert_eq!(sent["subject"], "Weekly, renamed");
    assert!(h.fake.with(|s| s.events[&made.id].1.recurrence.is_some()));
}

#[tokio::test]
async fn an_edit_that_changes_the_repeat_sends_it() {
    let h = outlook().await;
    let made = weekly_made_here(&h).await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .put_event(
            &Event {
                rules: vec!["RRULE:FREQ=WEEKLY;BYDAY=TU".into()],
                ..made.clone()
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert!(sent["recurrence"].is_object(), "{sent}");
}

/// Outlook keeps more than the copy: tentative, a confidential mark and a
/// place with an address. A new title must not flatten them.
#[tokio::test]
async fn a_new_title_leaves_show_as_privacy_and_place_alone() {
    let h = outlook().await;
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "t1".into(),
            subject: Some("Talk".into()),
            start: Some(at("2026-10-06T10:00:00.0000000")),
            end: Some(at("2026-10-06T11:00:00.0000000")),
            show_as: Some("tentative".into()),
            sensitivity: Some("confidential".into()),
            location: Some(mailrs_graph::Location {
                display_name: "Room 1".into(),
            }),
            ..GraphEvent::default()
        },
    );
    let page = read_all(&h).await;
    let held = page.events.iter().find(|e| e.id == "t1").unwrap().clone();
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .put_event(
            &Event {
                title: "Talk, renamed".into(),
                ..held
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    for key in ["showAs", "sensitivity", "location"] {
        assert!(sent.get(key).is_none(), "{key} in {sent}");
    }
    let kept = h.fake.with(|s| s.events["t1"].1.clone());
    assert_eq!(
        (kept.show_as.as_deref(), kept.sensitivity.as_deref()),
        (Some("tentative"), Some("confidential"))
    );
}

/// "This event only" on an occurrence nobody changed before: Graph answers
/// with an id of its own, and the copy must keep one row for the day.
#[tokio::test]
async fn an_occurrence_changed_here_is_one_row_under_graphs_id() {
    use crate::calendar_copy::event_change::{Choice, Edit, EventChange, Undo};
    use mailrs_domain::calendar::series::RepeatScope;
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o2", "2026-10-26T09:00:00.0000000", "Standup", "occurrence"),
    );
    let copy = copy_of(&h);
    copy.refresh(h.account_id, millis("2026-10-20T00:00:00Z"))
        .await
        .unwrap();
    let (account, from) = (h.account_id, millis("2026-10-26T00:00:00Z"));
    let opened =
        h.db.read(move |c| {
            store::occurrences(
                c,
                &[account],
                from,
                from + 86_400_000,
                store::CalendarScope::Shown,
            )
        })
        .await
        .unwrap()
        .remove(0);
    let edited = Event {
        title: "Standup, long one".into(),
        ..Event::clone(&opened.event)
    };
    let change = EventChange::Edit {
        occurrence: opened,
        edited,
        how: Edit {
            seen: true,
            ..Edit::default()
        },
    };
    let choice = Choice {
        scope: Some(RepeatScope::This),
        notify: Notify::Guests,
    };
    copy.change(h.account_id, change, choice, Undo::Skip)
        .await
        .unwrap();
    copy.send(h.account_id).await.unwrap();
    assert_eq!(shown_on(&h, "2026-10-26").await, ["09:00"]);
    let waiting: i64 =
        h.db.read(move |c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM events WHERE account_id = ?1 AND pending = 1",
                [account],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(waiting, 0, "no row waits for a send that went out");
}

/// A range read of a series that still runs gives the series, not each of
/// its occurrences as an event of their own.
#[tokio::test]
async fn an_older_range_gives_the_series_whole_and_no_plain_occurrences() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekly_standup());
    h.fake.put_event(
        "cal-1",
        occurrence("o1", "2026-10-05T09:00:00.0000000", "Standup", "occurrence"),
    );
    h.fake.put_event(
        "cal-1",
        occurrence(
            "o3",
            "2026-10-19T09:00:00.0000000",
            "Standup, long",
            "exception",
        ),
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let page = calendar
        .event_range(
            "cal-1",
            millis("2026-10-01T00:00:00Z"),
            millis("2026-11-01T00:00:00Z"),
            None,
        )
        .await
        .unwrap();
    let mut ids: Vec<&str> = page.events.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["m1", "o3"], "{ids:?}");
    let master = page.events.iter().find(|e| e.id == "m1").unwrap();
    assert!(master.rules.iter().any(|r| r.starts_with("RRULE:")));
    let changed = page.events.iter().find(|e| e.id == "o3").unwrap();
    assert_eq!(changed.original_start, Some(millis("2026-10-19T09:00:00Z")));
}

/// A create whose answer was lost: Graph refuses the second one with
/// `ErrorDuplicateTransactionId`. The retry finds the event by its UID and
/// sends the body, with the edit made meanwhile, as a change of it.
#[tokio::test]
async fn a_create_retried_after_a_lost_answer_updates_the_event_it_made() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let first = Event {
        calendar: "cal-1".into(),
        id: "pmlost".into(),
        uid: "lost@penguin".into(),
        title: "Lunch".into(),
        start: millis("2026-10-06T12:00:00Z"),
        end: millis("2026-10-06T13:00:00Z"),
        zone: "UTC".into(),
        busy: true,
        ..Event::default()
    };
    calendar
        .put_event(&first, None, true, Notify::Guests)
        .await
        .unwrap();
    let retry = Event {
        title: "Lunch, later".into(),
        ..first
    };
    let made = calendar
        .put_event(&retry, None, true, Notify::Guests)
        .await
        .unwrap();
    assert_eq!(h.fake.with(|s| s.events.len()), 1);
    assert_eq!(
        h.fake
            .with(|s| s.events[&made.id].1.subject.clone())
            .as_deref(),
        Some("Lunch, later")
    );
}

/// The same with a Teams meeting asked for: the duplicate is no refusal of
/// the meeting, under either status Graph gives it.
#[tokio::test]
async fn a_teams_create_retried_after_a_lost_answer_keeps_its_meeting() {
    for conflicts in [false, true] {
        let h = outlook().await;
        h.fake.with(|s| s.duplicate_conflicts = conflicts);
        let calendar = h.sync.services().calendar.clone().unwrap();
        let event = Event {
            calendar: "cal-1".into(),
            id: "pmlost".into(),
            uid: "lost@penguin".into(),
            title: "Planning".into(),
            start: millis("2026-10-06T12:00:00Z"),
            end: millis("2026-10-06T13:00:00Z"),
            zone: "UTC".into(),
            busy: true,
            teams_request: true,
            guests: vec![mailrs_domain::calendar::Guest {
                email: "ana@example.com".into(),
                ..Default::default()
            }],
            ..Event::default()
        };
        let mut last = None;
        for _ in 0..2 {
            last = Some(
                calendar
                    .put_event(&event, None, true, Notify::Guests)
                    .await
                    .unwrap(),
            );
        }
        let made = last.unwrap();
        assert!(!made.teams_refused, "409: {conflicts}");
        assert!(made.conference.is_some(), "409: {conflicts}");
        assert_eq!(h.fake.with(|s| s.events.len()), 1);
    }
}

/// Graph takes a calendar view of five years at most: the first read of a
/// copy that went back six years asks for nothing longer, and the older
/// months come in views of their own.
#[tokio::test]
async fn a_whole_read_from_six_years_back_asks_no_view_longer_than_graph_takes() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let now = crate::now_millis();
    calendar
        .event_changes("cal-1", None, None, now - 6 * 365 * 86_400_000)
        .await
        .unwrap();
    let asks = h.fake.with(|s| s.view_asks.clone());
    assert!(asks.len() >= 2, "{asks:?}");
    for (start, end) in asks {
        let days = (millis(&end) - millis(&start)) / 86_400_000;
        assert!(days <= 1825, "{start} to {end} is {days} days");
    }
}

/// The owner's live run on 2026-10-05: Monday's occurrence moved to 08:30
/// in Outlook on the web showed at 08:00 and at 08:30.
#[tokio::test]
async fn an_occurrence_moved_in_outlook_takes_its_series_slot() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekday_series());
    h.fake
        .put_event("cal-1", moved("w1x", "2026-10-05", "08:30"));
    copy_of(&h)
        .refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    assert_eq!(shown_on(&h, "2026-10-05").await, ["08:30"]);
    assert_eq!(shown_on(&h, "2026-10-06").await, ["08:00"]);
}

/// Each exception the delta brings costs one entry in a `$batch`, twenty
/// to a request, and a round that brings none asks nothing.
#[tokio::test]
async fn the_original_starts_of_a_rounds_exceptions_come_in_one_lookup() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekday_series());
    let days: Vec<String> = (0..25)
        .map(|n| {
            (chrono::NaiveDate::from_ymd_opt(2026, 10, 5).unwrap() + chrono::Days::new(7 * n))
                .to_string()
        })
        .collect();
    for (n, day) in days.iter().enumerate() {
        h.fake
            .put_event("cal-1", moved(&format!("w1x{n}"), day, "08:30"));
    }
    let calendar = h.sync.services().calendar.clone().unwrap();
    let first = calendar
        .event_changes("cal-1", None, None, crate::now_millis() - 365 * 86_400_000)
        .await
        .unwrap();
    assert!(
        first
            .events
            .iter()
            .filter(|e| e.series.is_some())
            .all(|e| e.original_start.is_some())
    );
    let lookups = h.fake.with(|s| s.start_lookups.clone());
    assert_eq!(lookups.iter().map(Vec::len).collect::<Vec<_>>(), [25]);
    calendar
        .event_changes("cal-1", first.next_sync.as_deref(), None, 0)
        .await
        .unwrap();
    assert_eq!(
        h.fake.with(|s| s.start_lookups.len()),
        1,
        "a quiet round looks nothing up"
    );
}

/// A token from before exceptions carried their original start makes the
/// copy read the calendar whole once, which rewrites each exception.
#[tokio::test]
async fn a_token_of_the_old_shape_reads_the_calendar_whole() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let end = crate::now_millis() + 730 * 86_400_000;
    let token =
        serde_json::json!({ "end": end, "link": "fake:delta:cal-1:0", "series": [] }).to_string();
    let answer = calendar.event_changes("cal-1", Some(&token), None, 0).await;
    assert!(matches!(answer, Err(BackendError::StateLost)), "{answer:?}");
}

/// A token of shape 1 predates the organizer's shared copy rule, so the
/// calendar is read whole once to drop the answers it offered.
#[tokio::test]
async fn a_token_of_shape_one_reads_the_calendar_whole() {
    let h = outlook().await;
    let calendar = h.sync.services().calendar.clone().unwrap();
    let end = crate::now_millis() + 730 * 86_400_000;
    let token =
        serde_json::json!({ "end": end, "link": "fake:delta:cal-1:0", "series": [], "shape": 1 })
            .to_string();
    let answer = calendar.event_changes("cal-1", Some(&token), None, 0).await;
    assert!(matches!(answer, Err(BackendError::StateLost)), "{answer:?}");
}

/// The owner's store holds the moved Monday with no original start. The
/// next read after the fix puts it right with nothing for them to do.
#[tokio::test]
async fn an_exception_stored_without_its_original_start_heals_on_the_next_read() {
    let h = outlook().await;
    h.fake.put_event("cal-1", weekday_series());
    h.fake
        .put_event("cal-1", moved("w1x", "2026-10-05", "08:30"));
    let copy = copy_of(&h);
    copy.refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    let account = h.account_id;
    // What a build before the fix left behind: the row without the start
    // it replaces, under a token that names no shape.
    h.db.write(move |c| {
        c.execute(
            "UPDATE events SET original_start = NULL WHERE account_id = ?1 AND id = 'w1x'",
            [account],
        )?;
        let held = store::token(c, account, "cal-1")?.unwrap();
        let mut old: serde_json::Value = serde_json::from_str(&held).unwrap();
        old.as_object_mut().unwrap().remove("shape");
        store::set_token(c, account, "cal-1", Some(&old.to_string()), 0)
    })
    .await
    .unwrap();
    assert_eq!(
        shown_on(&h, "2026-10-05").await,
        ["08:00", "08:30"],
        "the owner's store before the fix"
    );
    copy.refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    assert_eq!(shown_on(&h, "2026-10-05").await, ["08:30"]);
}

/// A removal sends the adapter back to every series the token knows, since
/// the delta does not say whose occurrence went; those reads go twenty to
/// a `$batch` rather than one call each.
#[tokio::test]
async fn a_removal_reads_the_series_again_twenty_to_a_request() {
    let h = outlook().await;
    // 21 series and their first occurrences fit one page of the delta.
    for n in 0..21 {
        let id = format!("s{n}");
        h.fake.put_event(
            "cal-1",
            GraphEvent {
                id: id.clone(),
                ical_uid: Some(format!("{id}@x")),
                ..weekly_standup()
            },
        );
        let first = GraphEvent {
            series_master_id: Some(id.clone()),
            ..occurrence(
                &format!("{id}o"),
                "2026-10-05T09:00:00.0000000",
                "Standup",
                "occurrence",
            )
        };
        h.fake.put_event("cal-1", first);
    }
    h.fake.put_event(
        "cal-1",
        GraphEvent {
            id: "e1".into(),
            subject: Some("A".into()),
            start: Some(at("2026-10-06T10:00:00.0000000")),
            end: Some(at("2026-10-06T11:00:00.0000000")),
            ..GraphEvent::default()
        },
    );
    let calendar = h.sync.services().calendar.clone().unwrap();
    let first = calendar
        .event_changes("cal-1", None, None, crate::now_millis() - 365 * 86_400_000)
        .await
        .unwrap();
    assert_eq!(
        first.events.iter().filter(|e| !e.rules.is_empty()).count(),
        21
    );
    h.fake.delete_event("e1", None).await.unwrap();
    let next = calendar
        .event_changes("cal-1", first.next_sync.as_deref(), None, 0)
        .await
        .unwrap();
    assert_eq!(next.removed, ["e1"]);
    let reads = h
        .fake
        .with(|s| s.master_reads.iter().map(Vec::len).collect::<Vec<_>>());
    assert_eq!(reads, [20, 1, 20, 1]);
}

/// A weekly all-day series made in Berlin, as Graph answers it in UTC:
/// each day starts at 22:00 the evening before while summer time lasts.
fn berlin_all_day() -> GraphEvent {
    GraphEvent {
        id: "b1".into(),
        ical_uid: Some("berlin@contoso".into()),
        subject: Some("Remote day".into()),
        start: Some(at("2026-10-04T22:00:00.0000000")),
        end: Some(at("2026-10-05T22:00:00.0000000")),
        is_all_day: true,
        kind: Some("seriesMaster".into()),
        original_start_time_zone: Some("W. Europe Standard Time".into()),
        recurrence: Some(PatternedRecurrence {
            pattern: RecurrencePattern {
                kind: "weekly".into(),
                interval: 1,
                days_of_week: vec!["monday".into()],
                ..Default::default()
            },
            range: RecurrenceRange {
                kind: "numbered".into(),
                start_date: "2026-10-05".into(),
                number_of_occurrences: 4,
                ..Default::default()
            },
        }),
        ..GraphEvent::default()
    }
}

/// One day of `berlin_all_day`, which started on `original` (Berlin's
/// midnight in UTC) and now runs from `start` to `end`.
fn berlin_day(id: &str, kind: &str, original: &str, start: &str, end: &str) -> GraphEvent {
    GraphEvent {
        id: id.into(),
        subject: Some("Remote day".into()),
        start: Some(at(start)),
        end: Some(at(end)),
        is_all_day: true,
        kind: Some(kind.into()),
        series_master_id: Some("b1".into()),
        original_start: Some(original.into()),
        original_start_time_zone: Some("W. Europe Standard Time".into()),
        ..GraphEvent::default()
    }
}

#[tokio::test]
async fn a_day_moved_in_an_all_day_berlin_series_leaves_its_own_day() {
    let h = outlook().await;
    h.fake.put_event("cal-1", berlin_all_day());
    h.fake.put_event(
        "cal-1",
        berlin_day(
            "b1x",
            "exception",
            "2026-10-11T22:00:00Z",
            "2026-10-12T22:00:00.0000000",
            "2026-10-13T22:00:00.0000000",
        ),
    );
    copy_of(&h)
        .refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    assert_eq!(
        shown_on(&h, "2026-10-12").await,
        Vec::<String>::new(),
        "the day it moved from is empty"
    );
    assert_eq!(shown_on(&h, "2026-10-13").await, ["00:00"]);
}

#[tokio::test]
async fn deleting_one_day_of_an_all_day_berlin_series_finds_graphs_instance() {
    let h = outlook().await;
    h.fake.put_event("cal-1", berlin_all_day());
    h.fake.put_event(
        "cal-1",
        berlin_day(
            "b1o3",
            "occurrence",
            "2026-10-18T22:00:00Z",
            "2026-10-18T22:00:00.0000000",
            "2026-10-19T22:00:00.0000000",
        ),
    );
    let series = read_all(&h)
        .await
        .events
        .into_iter()
        .find(|e| e.id == "b1")
        .unwrap();
    let id = occurrence_id(&series, millis("2026-10-19T00:00:00Z"));
    h.sync
        .services()
        .calendar
        .clone()
        .unwrap()
        .remove_event("cal-1", &id, None, Notify::Guests)
        .await
        .unwrap();
    assert!(h.fake.with(|s| !s.events.contains_key("b1o3")));
}

/// A Teams meeting the account organizes: an HTML body with the join
/// block, an optional guest and a booked room.
fn teams_meeting() -> GraphEvent {
    let attendee = |address: &str, kind: &str| Attendee {
        email_address: EmailAddress {
            name: None,
            address: Some(address.into()),
        },
        status: None,
        kind: Some(kind.into()),
    };
    GraphEvent {
        id: "t1".into(),
        ical_uid: Some("teams@contoso".into()),
        subject: Some("Planning".into()),
        body: Some(mailrs_graph::ItemBody {
            content_type: "html".into(),
            content: "<html><body><p>Agenda</p><a href=\"https://teams.example/join\">Join</a></body></html>".into(),
        }),
        start: Some(at("2026-10-07T10:00:00.0000000")),
        end: Some(at("2026-10-07T11:00:00.0000000")),
        is_organizer: true,
        attendees: vec![attendee("ann@example.com", "optional"), attendee("room4@example.com", "resource")],
        ..GraphEvent::default()
    }
}

#[tokio::test]
async fn an_edit_that_leaves_the_description_keeps_graphs_html_body() {
    let h = outlook().await;
    h.fake.put_event("cal-1", teams_meeting());
    let read = read_all(&h)
        .await
        .events
        .into_iter()
        .find(|e| e.id == "t1")
        .unwrap();
    let calendar = h.sync.services().calendar.clone().unwrap();
    let later = Event {
        start: read.start + 3_600_000,
        end: read.end + 3_600_000,
        ..read.clone()
    };
    calendar
        .put_event(&later, None, false, Notify::Guests)
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert!(sent.get("body").is_none(), "{sent}");
    calendar
        .put_event(
            &Event {
                description: "New agenda".into(),
                ..read
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert_eq!(sent["body"]["content"], "New agenda");
}

#[tokio::test]
async fn an_edit_keeps_each_attendees_type() {
    let h = outlook().await;
    h.fake.put_event("cal-1", teams_meeting());
    let read = read_all(&h)
        .await
        .events
        .into_iter()
        .find(|e| e.id == "t1")
        .unwrap();
    let calendar = h.sync.services().calendar.clone().unwrap();
    calendar
        .put_event(
            &Event {
                title: "Planning, renamed".into(),
                ..read.clone()
            },
            None,
            false,
            Notify::Guests,
        )
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    assert!(
        sent.get("attendees").is_none(),
        "an unchanged guest list is left alone: {sent}"
    );
    let mut guests = read.guests.clone();
    guests.push(mailrs_domain::calendar::Guest {
        email: "bo@example.com".into(),
        ..Default::default()
    });
    calendar
        .put_event(&Event { guests, ..read }, None, false, Notify::Guests)
        .await
        .unwrap();
    let sent = h.fake.with(|s| s.event_bodies.last().cloned()).unwrap();
    let kinds: Vec<(String, String)> = sent["attendees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["emailAddress"]["address"].as_str().unwrap().to_string(),
                a["type"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want = [
        ("ann@example.com", "optional"),
        ("room4@example.com", "resource"),
        ("bo@example.com", "required"),
    ];
    assert_eq!(kinds, want.map(|(a, k)| (a.to_string(), k.to_string())));
}

/// Outlook keeps no hidden flag on its calendars, so Hide from the List
/// stays on this computer: nothing waits to go out, where a queued hide
/// came back refused with a message after every send.
#[tokio::test]
async fn hiding_an_outlook_calendar_stays_on_this_computer() {
    let h = outlook().await;
    let copy = copy_of(&h);
    copy.refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    assert!(matches!(
        copy.list_calendar(h.account_id, "cal-1", false).await,
        Ok(crate::Permitted::Done(()))
    ));
    copy.refresh(h.account_id, crate::now_millis() + 24 * 60 * 60 * 1000)
        .await
        .unwrap();
    let account = h.account_id;
    let queued =
        h.db.read(move |c| mailrs_store::calendar_list::queued_edits(c, account))
            .await
            .unwrap();
    assert!(queued.is_empty(), "{queued:?}");
    let listed =
        h.db.read(move |c| store::calendars(c, account))
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == "cal-1")
            .map(|c| c.shown);
    assert_eq!(listed, Some(false), "the calendar is off the list here");
}

/// A one-off call made in Berlin, as Graph answers it under
/// `Prefer: outlook.timezone="UTC"`: 17:30 UTC in October, with the zone it
/// was made in kept in `originalStartTimeZone`.
fn berlin_call(zone: &str) -> GraphEvent {
    GraphEvent {
        id: "s1".into(),
        ical_uid: Some("call@contoso".into()),
        subject: Some("Call".into()),
        start: Some(at("2026-10-05T17:30:00.0000000")),
        end: Some(at("2026-10-05T18:30:00.0000000")),
        kind: Some("singleInstance".into()),
        original_start_time_zone: Some(zone.into()),
        ..GraphEvent::default()
    }
}

#[tokio::test]
async fn a_one_off_event_keeps_the_zone_it_was_made_in_and_its_instants() {
    let h = outlook().await;
    h.fake
        .put_event("cal-1", berlin_call("W. Europe Standard Time"));
    let page = read_all(&h).await;
    let call = page.events.iter().find(|e| e.id == "s1").unwrap();
    assert_eq!(call.zone, "Europe/Berlin");
    assert_eq!(call.start, millis("2026-10-05T17:30:00Z"));
    assert_eq!(call.end, millis("2026-10-05T18:30:00Z"));
}

#[tokio::test]
async fn a_one_off_event_in_a_zone_the_table_lacks_reads_in_the_computers_zone() {
    let h = outlook().await;
    h.fake
        .put_event("cal-1", berlin_call("tzone://Microsoft/Custom"));
    let page = read_all(&h).await;
    let call = page.events.iter().find(|e| e.id == "s1").unwrap();
    assert_eq!(call.zone, computers_zone());
    assert_eq!(call.start, millis("2026-10-05T17:30:00Z"));
}
