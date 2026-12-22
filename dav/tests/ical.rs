//! A VCALENDAR resource read into Penguin Mail's events, and written back
//! with only the edited lines changed.

use mailrs_dav::ical::{
    answer, answer_occurrence, answer_scheduled, cancel_occurrence, read_resource, write_event,
    write_event_notifying,
};
use mailrs_domain::calendar::{Event, Notify, Reminder, ReminderMethod, Status};
use mailrs_domain::invitation::Answer;

const ME: &[String] = &[];
const NOW: i64 = 1_790_000_000_000;

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path)
        .unwrap()
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
}

fn me() -> Vec<String> {
    vec!["me@fastmail.com".to_string()]
}

/// 2026-10-05 09:30 in Lisbon, which is 08:30 UTC under summer time.
const MONDAY_0930: i64 = 1_791_189_000_000;

#[test]
fn a_series_reads_as_its_master_and_its_changed_occurrence() {
    let read = read_resource(
        &fixture("google-series.ics"),
        "/cal/work/",
        "/cal/work/standup.ics",
        "\"7\"",
        &me(),
    )
    .unwrap();
    assert_eq!(read.series.as_deref(), Some("standup"));
    let master = &read.events[0];
    assert_eq!(master.id, "standup");
    assert_eq!(master.uid, "standup-2026@google.com");
    assert_eq!(master.etag, "\"7\"");
    assert_eq!(master.calendar, "/cal/work/");
    assert_eq!(master.start, MONDAY_0930);
    assert_eq!(master.end - master.start, 15 * 60_000);
    assert_eq!(master.zone, "Europe/Lisbon");
    assert_eq!(master.place, "Room 4, second floor");
    assert_eq!(master.rules.len(), 2, "{:?}", master.rules);
    assert!(master.rules[0].starts_with("RRULE:FREQ=WEEKLY"));
    assert!(master.rules[1].starts_with("EXDATE;TZID=Europe/Lisbon:20261012T093000"));
    assert_eq!(master.my_answer, None, "NEEDS-ACTION is no answer yet");
    assert_eq!(master.organizer.as_deref(), Some("ann@example.com"));
    assert_eq!(
        master.reminders,
        Some(vec![Reminder {
            minutes: 10,
            method: ReminderMethod::Notification
        }])
    );
    let moved = &read.events[1];
    assert_eq!(moved.series.as_deref(), Some("standup"));
    assert_eq!(moved.original_start, Some(MONDAY_0930 + 2 * 24 * 3_600_000));
    assert_eq!(moved.id, "standup_20261007T083000Z");
    assert_eq!(moved.my_answer, Some(Answer::Yes));
}

#[test]
fn an_all_day_apple_event_is_free_private_and_two_days_long() {
    let read = read_resource(
        &fixture("apple-event.ics"),
        "/cal/home/",
        "/cal/home/9A4C.ics",
        "e1",
        ME,
    )
    .unwrap();
    let trip = &read.events[0];
    assert!(trip.all_day);
    assert_eq!(trip.zone, "UTC");
    assert_eq!(trip.end - trip.start, 2 * 24 * 3_600_000);
    assert!(!trip.busy);
    assert!(trip.private);
    assert_eq!(read.series, None);
}

#[test]
fn a_windows_zone_name_resolves_by_its_offsets() {
    let read = read_resource(&fixture("windows-zone.ics"), "/c/", "/c/w.ics", "e", ME).unwrap();
    let event = &read.events[0];
    // 14:00 at +02:00 on 20 October 2026.
    assert_eq!(event.start, 1_792_497_600_000);
    assert!(event.zone.starts_with("Europe/"), "{}", event.zone);
}

#[test]
fn an_edit_keeps_every_line_it_did_not_touch() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/cal/work/", "/cal/work/standup.ics", "\"7\"", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.title = "Standup (short)".into();
    let written = write_event(Some(&text), &master, &me(), NOW).unwrap();
    for kept in [
        "X-WR-CALNAME:Work",
        "X-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij",
        "X-NUM-GUESTS=0",
        "X-WR-ALARMUID:1C3E0D6B-7F6A-4C1E-9A2B-3F1E8C9D0A11",
        "RECURRENCE-ID;TZID=Europe/Lisbon:20261007T093000",
        "SUMMARY:Standup\\, moved",
    ] {
        assert!(written.contains(kept), "lost {kept}:\n{written}");
    }
    assert!(written.contains("SUMMARY:Standup (short)"));
    assert_eq!(
        written.matches("BEGIN:VALARM").count(),
        1,
        "an unchanged reminder is not rewritten"
    );
    let again = read_resource(
        &written,
        "/cal/work/",
        "/cal/work/standup.ics",
        "\"8\"",
        &me(),
    )
    .unwrap();
    assert_eq!(again.events[0].title, "Standup (short)");
    assert_eq!(again.events[0].rules, read.events[0].rules);
}

#[test]
fn a_new_changed_occurrence_joins_the_resource_under_its_recurrence_id() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/cal/work/", "/cal/work/standup.ics", "\"7\"", &me()).unwrap();
    let master = &read.events[0];
    let original = master.start + 7 * 24 * 3_600_000 + 2 * 24 * 3_600_000; // Wednesday 14 October
    let mut moved = master.clone();
    moved.rules.clear();
    moved.series = Some(master.id.clone());
    moved.original_start = Some(original);
    moved.start = original + 3_600_000;
    moved.end = moved.start + 15 * 60_000;
    let written = write_event(Some(&text), &moved, &me(), NOW).unwrap();
    assert!(
        written.contains("RECURRENCE-ID;TZID=Europe/Lisbon:20261014T093000"),
        "{written}"
    );
    let again = read_resource(
        &written,
        "/cal/work/",
        "/cal/work/standup.ics",
        "\"8\"",
        &me(),
    )
    .unwrap();
    assert_eq!(again.events.len(), 3);
}

#[test]
fn a_new_event_is_a_whole_calendar_with_its_zone() {
    let mut event = mailrs_domain::calendar::Event {
        calendar: "/cal/work/".into(),
        id: "pmabc".into(),
        uid: "pmabc@penguin-mail".into(),
        start: MONDAY_0930,
        end: MONDAY_0930 + 3_600_000,
        zone: "Europe/Lisbon".into(),
        title: "Lunch".into(),
        busy: true,
        status: Status::Confirmed,
        ..Default::default()
    };
    event.reminders = Some(vec![Reminder {
        minutes: 5,
        method: ReminderMethod::Notification,
    }]);
    let written = write_event(None, &event, &me(), NOW).unwrap();
    assert!(written.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(written.contains("PRODID:-//Penguin Mail//EN"));
    assert!(
        written.contains("BEGIN:VTIMEZONE"),
        "a TZID the file names gets its VTIMEZONE"
    );
    assert!(written.contains("DTSTART;TZID=Europe/Lisbon:20261005T093000"));
    assert!(written.contains("TRIGGER:-PT5M"));
    let read = read_resource(&written, "/cal/work/", "/cal/work/pmabc.ics", "e", &me()).unwrap();
    assert_eq!(read.events[0].start, MONDAY_0930);
}

#[test]
fn cancelling_an_occurrence_adds_an_exdate_and_drops_its_change() {
    let text = fixture("google-series.ics");
    let moved_original = MONDAY_0930 + 2 * 24 * 3_600_000;
    let written = cancel_occurrence(&text, moved_original, NOW)
        .unwrap()
        .expect("the series stays");
    assert!(
        written.contains("EXDATE;TZID=Europe/Lisbon:20261007T093000"),
        "{written}"
    );
    assert!(!written.contains("RECURRENCE-ID"));
}

#[test]
fn an_answer_marks_my_attendee_and_keeps_the_server_quiet() {
    let text = fixture("google-series.ics");
    let written = answer(&text, &me(), Answer::No, NOW)
        .unwrap()
        .expect("I am a guest");
    assert!(written.contains("PARTSTAT=DECLINED"), "{written}");
    assert!(written.contains("SCHEDULE-AGENT=CLIENT"));
    assert!(
        written.contains("PARTSTAT=ACCEPTED:mailto:ann@example.com"),
        "Ann's answer stays hers"
    );
    assert_eq!(
        answer(&text, &["nobody@example.com".to_string()], Answer::Yes, NOW).unwrap(),
        None
    );
}

#[test]
fn an_occurrence_answer_marks_only_that_occurrence() {
    let text = fixture("google-series.ics");
    let moved_original = MONDAY_0930 + 2 * 24 * 3_600_000;
    let written = answer_occurrence(&text, &me(), Answer::No, moved_original, NOW, false)
        .unwrap()
        .expect("I am a guest");
    let read = read_resource(&written, "/cal/work/", "/cal/work/standup.ics", "e", &me()).unwrap();
    assert_eq!(
        read.events.len(),
        2,
        "the changed occurrence is answered in place"
    );
    assert_eq!(
        read.events[0].my_answer, None,
        "the series stays unanswered"
    );
    assert_eq!(read.events[1].my_answer, Some(Answer::No));
    let week_later = MONDAY_0930 + 14 * 24 * 3_600_000;
    let written = answer_occurrence(&text, &me(), Answer::Yes, week_later, NOW, false)
        .unwrap()
        .expect("I am a guest");
    assert!(
        written.contains("RECURRENCE-ID;TZID=Europe/Lisbon:20261019T093000"),
        "{written}"
    );
    let read = read_resource(&written, "/cal/work/", "/cal/work/standup.ics", "e", &me()).unwrap();
    let new = read
        .events
        .iter()
        .find(|e| e.original_start == Some(week_later))
        .expect("an occurrence made from the series");
    assert_eq!(
        (new.start, new.end - new.start, new.my_answer),
        (week_later, 15 * 60_000, Some(Answer::Yes))
    );
    assert!(new.rules.is_empty(), "{:?}", new.rules);
    assert_eq!(read.events[0].my_answer, None);
}

#[test]
fn the_sequence_and_the_attachments_are_read() {
    let text = fixture("google-series.ics").replace(
        "SEQUENCE:2\r\n",
        "SEQUENCE:2\r\nATTACH;FMTTYPE=application/pdf;FILENAME=agenda.pdf:https://files.example.com/agenda.pdf\r\n",
    );
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    assert_eq!(read.events[0].sequence, 2);
    let files = read.events[0].attachments.as_ref().expect("read, so Some");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].file_url, "https://files.example.com/agenda.pdf");
    assert_eq!(files[0].mime_type, "application/pdf");
    assert_eq!(files[0].title, "agenda.pdf");
    let none = read_resource(&fixture("apple-event.ics"), "/c/", "/c/a.ics", "e", ME).unwrap();
    assert_eq!(none.events[0].attachments, Some(vec![]));
}

#[test]
fn an_edit_leaves_attach_lines_as_the_server_sent_them() {
    let text = fixture("google-series.ics").replace(
        "SEQUENCE:2\r\n",
        "SEQUENCE:2\r\nATTACH;FMTTYPE=application/pdf:https://files.example.com/agenda.pdf\r\n",
    );
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.title = "Changed".into();
    let written = write_event(Some(&text), &master, &me(), NOW).unwrap();
    assert!(
        written.contains("ATTACH;FMTTYPE=application/pdf:https://files.example.com/agenda.pdf"),
        "{written}"
    );
}

#[test]
fn telling_nobody_marks_every_attendee_client_scheduled() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.title = "Changed".into();
    let quiet = write_event_notifying(Some(&text), &master, &me(), NOW, Notify::Nobody).unwrap();
    assert_eq!(quiet.matches("SCHEDULE-AGENT=CLIENT").count(), 2, "{quiet}");
    let loud = write_event_notifying(Some(&text), &master, &me(), NOW, Notify::Guests).unwrap();
    assert!(!loud.contains("SCHEDULE-AGENT"), "{loud}");
}

/// A quiet change marks the guests `SCHEDULE-AGENT=CLIENT`. A later change
/// that tells them must clear it, or the server tells nobody.
#[test]
fn a_loud_change_after_a_quiet_one_clears_the_mark() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.reminders = Some(vec![]);
    let quiet = write_event_notifying(Some(&text), &master, &me(), NOW, Notify::Nobody).unwrap();
    assert!(quiet.contains("SCHEDULE-AGENT=CLIENT"), "{quiet}");
    let again = read_resource(&quiet, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut moved = again.events[0].clone();
    moved.start += 3_600_000;
    moved.end += 3_600_000;
    let loud = write_event_notifying(Some(&quiet), &moved, &me(), NOW, Notify::Guests).unwrap();
    assert!(!loud.contains("SCHEDULE-AGENT"), "{loud}");
}

/// A day changed for the first time starts as the series: the guests keep
/// their answers, the organizer stays, and the lines nobody here reads stay.
#[test]
fn a_new_changed_occurrence_keeps_what_the_series_holds() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let master = &read.events[0];
    let original = MONDAY_0930 + 14 * 86_400_000;
    let one = Event {
        original_start: Some(original),
        start: original,
        end: original + 15 * 60_000,
        title: "Standup, long".into(),
        ..master.clone()
    };
    let written = write_event_notifying(Some(&text), &one, &me(), NOW, Notify::Guests).unwrap();
    assert_eq!(
        written
            .matches("ORGANIZER;CN=Ann:mailto:ann@example.com")
            .count(),
        3,
        "{written}"
    );
    assert!(
        !written.contains("ORGANIZER:mailto:me@fastmail.com"),
        "{written}"
    );
    assert_eq!(
        written
            .matches("PARTSTAT=ACCEPTED:mailto:ann@example.com")
            .count(),
        2,
        "{written}"
    );
    assert_eq!(
        written.matches("X-GOOGLE-CONFERENCE").count(),
        2,
        "{written}"
    );
    assert_eq!(written.matches("BEGIN:VALARM").count(), 2, "{written}");
}

/// Moving the series moves its changed days with it, or each would name a
/// time the series no longer makes and show beside a fresh occurrence.
#[test]
fn moving_a_series_moves_the_recurrence_ids_of_its_changed_days() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.start += 3_600_000;
    master.end += 3_600_000;
    let written = write_event_notifying(Some(&text), &master, &me(), NOW, Notify::Guests).unwrap();
    assert!(
        written.contains("RECURRENCE-ID;TZID=Europe/Lisbon:20261007T103000"),
        "{written}"
    );
    assert!(
        !written.contains("RECURRENCE-ID;TZID=Europe/Lisbon:20261007T093000"),
        "{written}"
    );
}

#[test]
fn an_answer_for_a_scheduling_server_leaves_the_scheduling_to_it() {
    let text = fixture("google-series.ics");
    let written = answer_scheduled(&text, &me(), Answer::Yes, NOW, true)
        .unwrap()
        .expect("I am a guest");
    assert!(written.contains("PARTSTAT=ACCEPTED"), "{written}");
    assert!(!written.contains("SCHEDULE-AGENT"), "{written}");
}

#[test]
fn an_edit_by_the_organizer_raises_the_sequence() {
    let text = fixture("google-series.ics");
    let ann = vec!["ann@example.com".to_string()];
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &ann).unwrap();
    let mut master = read.events[0].clone();
    master.title = "Standup (short)".into();
    let written = write_event(Some(&text), &master, &ann, NOW).unwrap();
    assert_eq!(written.matches("SEQUENCE:2").count(), 0, "{written}");
    assert_eq!(written.matches("SEQUENCE:3").count(), 2, "{written}");
}

#[test]
fn an_edit_by_a_guest_keeps_the_organizer_sequence() {
    let text = fixture("google-series.ics");
    let read = read_resource(&text, "/c/", "/c/standup.ics", "e", &me()).unwrap();
    let mut master = read.events[0].clone();
    master.title = "Standup (short)".into();
    let written = write_event(Some(&text), &master, &me(), NOW).unwrap();
    assert!(written.contains("SUMMARY:Standup (short)"), "{written}");
    assert_eq!(written.matches("SEQUENCE:2").count(), 1, "{written}");
    assert_eq!(written.matches("SEQUENCE:3").count(), 1, "{written}");
}

#[test]
fn an_answer_keeps_the_organizer_sequence() {
    let text = fixture("google-series.ics");
    let written = answer_scheduled(&text, &me(), Answer::Yes, NOW, true)
        .unwrap()
        .expect("I am a guest");
    assert_eq!(written.matches("SEQUENCE:2").count(), 1, "{written}");
    assert_eq!(written.matches("SEQUENCE:3").count(), 1, "{written}");
    assert!(!written.contains("SEQUENCE:4"), "{written}");
}

#[test]
fn an_edit_to_an_event_without_guests_raises_the_sequence() {
    let text = fixture("apple-event.ics");
    let read = read_resource(&text, "/c/", "/c/a.ics", "e", ME).unwrap();
    let mut event = read.events[0].clone();
    event.title = "Renamed".into();
    let written = write_event(Some(&text), &event, ME, NOW).unwrap();
    let before = read.events[0].sequence;
    let after = read_resource(&written, "/c/", "/c/a.ics", "e", ME)
        .unwrap()
        .events[0]
        .sequence;
    assert_eq!(after, before + 1, "{written}");
}

#[test]
fn an_outlook_exdate_in_a_windows_zone_keeps_the_series_repeating() {
    let text = fixture("windows-zone.ics").replace(
        "SUMMARY:Call\r\n",
        "SUMMARY:Call\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nEXDATE;TZID=\"W. Europe Standard Time\":20261027T140000\r\n",
    );
    let read = read_resource(&text, "/c/", "/c/w.ics", "e", ME).unwrap();
    let event = &read.events[0];
    assert!(
        event.rules[1].starts_with(&format!("EXDATE;TZID={}:", event.zone)),
        "{:?}",
        event.rules
    );
    let week = 7 * 24 * 3_600_000;
    let shown = mailrs_domain::calendar::expand(event, event.start, event.start + 5 * week);
    assert_eq!(shown.len(), 3, "four weeks less the one skipped: {shown:?}");
}

fn feed(name: &str) -> mailrs_dav::ical::Feed {
    mailrs_dav::ical::read_feed(&fixture(name), "cal").unwrap()
}

#[test]
fn a_google_holiday_feed_reads_as_all_day_events_under_ids_without_underscores() {
    let feed = feed("google-us-holidays.ics");
    assert_eq!(feed.name.as_deref(), Some("Holidays in United States"));
    assert_eq!(feed.events.len(), 24);
    assert!(feed.events.iter().all(|e| e.all_day));
    assert!(feed.events.iter().all(|e| !e.id.contains('_')));
    assert!(feed.series.is_empty());
    assert_eq!(feed.events[0].title, "Martin Luther King Jr. Day");
}

#[test]
fn a_team_feed_keeps_its_series_exception_exdate_zone_and_refresh() {
    let feed = feed("team-feed.ics");
    assert_eq!(feed.name.as_deref(), Some("Team schedule"));
    assert_eq!(feed.zone.as_deref(), Some("Europe/Lisbon"));
    assert_eq!(feed.refresh, Some(12 * 3600));
    assert_eq!(feed.series, ["standup-1@example.test"]);
    let master = feed
        .events
        .iter()
        .find(|e| e.id == "standup-1@example.test")
        .unwrap();
    assert!(master.rules.iter().any(|r| r.starts_with("RRULE")));
    assert!(master.rules.iter().any(|r| r.starts_with("EXDATE")));
    assert_eq!(master.zone, "Europe/Lisbon");
    let changed: Vec<_> = feed.events.iter().filter(|e| e.series.is_some()).collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].title, "Stand-up (late)");
    assert!(
        feed.events
            .iter()
            .any(|e| e.all_day && e.title == "Offsite")
    );
}

#[test]
fn a_published_ttl_counts_when_no_refresh_interval_is_given() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-PUBLISHED-TTL:PT24H\r\nEND:VCALENDAR\r\n";
    assert_eq!(
        mailrs_dav::ical::read_feed(text, "c").unwrap().refresh,
        Some(86_400)
    );
}

#[test]
fn a_refresh_interval_too_big_to_count_is_no_interval() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nREFRESH-INTERVAL;VALUE=DURATION:P9999999999999999D\r\nEND:VCALENDAR\r\n";
    assert_eq!(
        mailrs_dav::ical::read_feed(text, "c").unwrap().refresh,
        None
    );
}

#[test]
fn a_google_feed_in_portuguese_keeps_its_name_and_accents() {
    let feed = feed("google-pt-holidays.ics");
    assert_eq!(feed.name.as_deref(), Some("Feriados em Portugal"));
    assert_eq!(feed.events.len(), 12);
    assert!(feed.events.iter().all(|e| e.all_day && !e.id.contains('_')));
}
