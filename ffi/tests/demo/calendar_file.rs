//! Calendar files opened with the app: their card, the calendars the
//! events can go on, adding them, and what an open file does when it is
//! opened again.

use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    CalendarButtonKind, CalendarFileSink, FileStampData, InvitationCardData, ReopenKind,
    calendar_file_plan,
};

const TWO: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
    DTSTART:20261105T083000Z\r\nDTEND:20261105T093000Z\r\nSUMMARY:Review\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:b@x\r\nDTSTART:20261106T083000Z\r\nDTEND:20261106T093000Z\r\n\
    SUMMARY:Retro\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[derive(Default)]
struct Heard {
    cards: Vec<Option<InvitationCardData>>,
    problems: Vec<(String, String)>,
    notes: Vec<Option<String>>,
    toasts: Vec<String>,
}

struct Recorder(Arc<Mutex<Heard>>);

impl CalendarFileSink for Recorder {
    fn card(&self, card: Option<InvitationCardData>) {
        self.0.lock().unwrap().cards.push(card);
    }
    fn problem(&self, title: String, why: String) {
        self.0.lock().unwrap().problems.push((title, why));
    }
    fn note(&self, note: Option<String>) {
        self.0.lock().unwrap().notes.push(note);
    }
    fn toast(&self, text: String) {
        self.0.lock().unwrap().toasts.push(text);
    }
}

fn write(dir: &tempfile::TempDir, name: &str, text: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().into_owned()
}

fn until(running: &mut Running, what: &str, done: impl Fn() -> bool) {
    for _ in 0..300 {
        if done() {
            return;
        }
        running.wait(30, async {});
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("{what}: nothing came");
}

#[test]
fn a_calendar_file_shows_its_card_and_adds_to_the_chosen_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "invite.ics", TWO);
        let heard = Arc::new(Mutex::new(Heard::default()));
        let handle = Arc::clone(&running.mail)
            .open_calendar_file(path, Arc::new(Recorder(Arc::clone(&heard))));
        until(&mut running, "the calendars", || {
            heard
                .lock()
                .unwrap()
                .cards
                .iter()
                .flatten()
                .any(|card| !card.targets.is_empty())
        });
        let card = heard
            .lock()
            .unwrap()
            .cards
            .iter()
            .flatten()
            .rfind(|card| !card.targets.is_empty())
            .cloned()
            .unwrap();
        assert_eq!(card.title, "2 events", "{mode:?}");
        assert_eq!(card.events.len(), 2, "{mode:?}");
        assert!(!card.answerable, "{mode:?}: a file has nobody to answer to");
        assert_eq!(card.calendar, CalendarButtonKind::Add, "{mode:?}");
        let target = card.targets[0].clone();
        let adding = Arc::clone(&handle);
        let said = running
            .wait(30, async move {
                adding
                    .add(target.account, target.calendar, Vec::new())
                    .await
            })
            .expect("the events are added");
        assert_eq!(said, "", "{mode:?}: nothing was left out");
        until(&mut running, "the card to say where they went", || {
            heard
                .lock()
                .unwrap()
                .cards
                .iter()
                .flatten()
                .any(|card| card.calendar == CalendarButtonKind::Show)
        });
        let last = heard
            .lock()
            .unwrap()
            .cards
            .last()
            .cloned()
            .flatten()
            .unwrap();
        assert!(
            last.went
                .as_deref()
                .is_some_and(|w| w.starts_with("Added 2 events to ")),
            "{mode:?}: {:?}",
            last.went
        );
    }
}

#[test]
fn every_calendar_the_card_offers_takes_the_events() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "invite.ics", TWO);
    let heard = Arc::new(Mutex::new(Heard::default()));
    let handle = Arc::clone(&running.mail)
        .open_calendar_file(path, Arc::new(Recorder(Arc::clone(&heard))));
    let offered = || {
        let heard = heard.lock().unwrap();
        let card = heard.cards.iter().flatten().next_back();
        card.map(|card| card.targets.clone()).unwrap_or_default()
    };
    until(&mut running, "the calendars", || !offered().is_empty());
    let refused: Vec<_> = offered()
        .into_iter()
        .filter_map(|target| {
            let (adding, label) = (Arc::clone(&handle), target.label);
            let said = running.wait(30, async move {
                adding
                    .add(target.account, target.calendar, Vec::new())
                    .await
            });
            (said.as_deref() != Ok("")).then_some((label, said))
        })
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

#[test]
fn a_file_with_no_events_says_why_in_its_window() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "empty.ics",
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n",
        );
        let heard = Arc::new(Mutex::new(Heard::default()));
        let _handle = Arc::clone(&running.mail)
            .open_calendar_file(path, Arc::new(Recorder(Arc::clone(&heard))));
        until(&mut running, "the problem", || {
            !heard.lock().unwrap().problems.is_empty()
        });
        assert_eq!(
            heard.lock().unwrap().problems[0],
            (
                "No Events in This File".to_string(),
                "Penguin Mail found no event to add in it.".to_string()
            ),
            "{mode:?}"
        );
        assert!(
            heard.lock().unwrap().cards.iter().all(Option::is_none),
            "{mode:?}"
        );
    }
}

#[test]
fn the_plan_raises_an_unchanged_file_and_replaces_a_changed_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "invite.ics", TWO);
    let fresh = calendar_file_plan(path.clone(), None);
    assert_eq!(fresh.reopen, ReopenKind::Fresh);
    assert!(!fresh.stamp.missing);
    assert_eq!(fresh.stamp.len, TWO.len() as u64);
    assert!(
        fresh.path.ends_with("invite.ics"),
        "the path is the one the file is known by: {}",
        fresh.path
    );
    let again = calendar_file_plan(path.clone(), Some(fresh.stamp.clone()));
    assert_eq!(again.reopen, ReopenKind::Raise);
    std::fs::write(&path, format!("{TWO}\r\n")).unwrap();
    let changed = calendar_file_plan(path, Some(fresh.stamp.clone()));
    assert_eq!(changed.reopen, ReopenKind::Replace);
    assert_ne!(changed.stamp, fresh.stamp);
}

#[test]
fn a_file_that_was_never_there_is_the_same_file_both_times() {
    let missing = "/nonexistent/folder/gone.ics".to_string();
    let first = calendar_file_plan(missing.clone(), None);
    assert!(first.stamp.missing);
    let stamp: FileStampData = first.stamp;
    assert_eq!(
        calendar_file_plan(missing, Some(stamp)).reopen,
        ReopenKind::Raise
    );
}
