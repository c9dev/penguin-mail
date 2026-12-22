//! The event editor through `EventEditorHandle`, against the demo core.

use std::sync::Arc;

use mailrs_ffi::{
    EventEditorHandle, EventEditorHold, EventFormData, EventPartKind, EventTypeKind, RepeatEndKind,
};

use mailrs_ffi::UploadStateKind;

use super::calendar::{first_day, series_spot_of, spot_of, until, with_sidebar};
use super::calendar_changes::{HOUR, Window, heard, on_week, span, starts_at, window};
use crate::common::{BOTH, DemoVar, demo_lock};

/// Holds an editor's answers until the test lets them go.
struct Gate {
    only: &'static str,
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl EventEditorHold for Gate {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != self.only {
            return None;
        }
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            // The sender closing lets every held answer go.
            let _ = release.recv().await;
        }))
    }
}

fn gate(
    only: &'static str,
) -> (
    Arc<Gate>,
    async_channel::Receiver<()>,
    async_channel::Sender<()>,
) {
    let (reached, reaching) = async_channel::unbounded();
    let (let_go, release) = async_channel::bounded(1);
    (
        Arc::new(Gate {
            only,
            reached,
            release,
        }),
        reaching,
        let_go,
    )
}

/// A window with its week drawn and its calendar list in, where an editor
/// can know the calendars.
fn ready(mode: crate::common::Mode) -> Window {
    let w = window(mode);
    until("the week", &w.sink, |h| on_week(h, "Dentist"));
    until("the calendar list", &w.sink, with_sidebar);
    w
}

fn new_editor(w: &mut Window) -> Arc<EventEditorHandle> {
    w.running
        .wait(30, w.calendar.new_event(None))
        .unwrap()
        .expect("a calendar takes new events")
}

fn form_of(w: &mut Window, editor: &Arc<EventEditorHandle>) -> EventFormData {
    w.running.wait(30, editor.form()).unwrap()
}

fn index_of(form: &EventFormData, calendar: &str) -> u32 {
    form.calendars
        .iter()
        .position(|c| c.name == calendar)
        .unwrap_or_else(|| panic!("{calendar} is on offer")) as u32
}

#[test]
fn a_new_event_opens_on_the_default_calendar_with_its_reminders() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let form = form_of(&mut w, &editor);
        assert!(!form.closed);
        assert_eq!(form.heading, "New Event", "{mode:?}");
        assert!(!form.can_save, "it has no title yet");
        assert_eq!(form.calendars[form.calendar as usize].name, "Personal");
        assert!(!form.calendar_locked);
        assert_eq!(form.reminders.len(), 1, "{mode:?}: the calendar's own");
        assert_eq!(form.reminders[0].minutes, 10);
        assert_eq!(
            form.reminders_note.as_deref(),
            Some("Uses the calendar's default")
        );
        assert!(form.locked.is_empty());
        w.running.mail.close();
    }
}

#[test]
fn save_needs_a_title() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        assert!(!w.running.wait(30, editor.save()).unwrap(), "{mode:?}");
        assert!(!w.running.wait(30, editor.set_title("   ".into())).unwrap());
        assert!(!w.running.wait(30, editor.save()).unwrap());
        assert!(
            w.running
                .wait(30, editor.set_title("Standup".into()))
                .unwrap()
        );
        assert!(form_of(&mut w, &editor).can_save);
        w.running.mail.close();
    }
}

#[test]
fn moving_the_start_moves_the_end() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let first = form_of(&mut w, &editor);
        // A new event starts at the next half hour, which late in the evening
        // runs past midnight. Start from a morning, whatever the hour is.
        let before = w
            .running
            .wait(30, editor.set_start(first.start_day.clone(), 10 * 60))
            .unwrap();
        let length = before.end_minutes as i64 - before.start_minutes as i64;
        assert!(length > 0 && before.start_day == before.end_day, "{mode:?}");
        let form = w
            .running
            .wait(30, editor.set_start(before.start_day.clone(), 14 * 60))
            .unwrap();
        assert_eq!(form.start_minutes, 14 * 60);
        assert_eq!(i64::from(form.end_minutes), 14 * 60 + length, "{mode:?}");
        w.running.mail.close();
    }
}

#[test]
fn all_day_hides_the_times_and_the_zone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        assert!(form_of(&mut w, &editor).zone.is_some(), "{mode:?}");
        let form = w.running.wait(30, editor.set_all_day(true)).unwrap();
        assert!(form.all_day);
        assert!(form.zone.is_none());
        assert!(form.start_tag.is_none() && form.end_tag.is_none());
        let form = w.running.wait(30, editor.set_all_day(false)).unwrap();
        assert!(form.zone.is_some(), "{mode:?}: timed again");
        w.running.mail.close();
    }
}

#[test]
fn a_custom_repeat_reads_back_in_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let mut custom = w.running.wait(30, editor.custom_repeat()).unwrap();
        assert_eq!(custom.every, 1);
        assert_eq!(custom.days.len(), 7);
        assert_eq!(custom.ends, RepeatEndKind::Never);
        custom.every = 2;
        custom.ends = RepeatEndKind::AfterTimes;
        custom.times = 3;
        let words = mailrs_ffi::custom_repeat_words(custom.clone());
        assert!(!words.is_empty());
        let form = w
            .running
            .wait(30, editor.set_custom_repeat(custom.clone()))
            .unwrap();
        assert_eq!(form.repeat as usize, form.repeats.len() - 1, "{mode:?}");
        assert_eq!(form.repeat_note.as_deref(), Some(words.as_str()));
        let again = w.running.wait(30, editor.custom_repeat()).unwrap();
        assert_eq!((again.every, again.times), (2, 3));
        assert_eq!(again.ends, RepeatEndKind::AfterTimes);
        w.running.mail.close();
    }
}

#[test]
fn a_guest_typed_wrong_comes_back_with_rusts_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let answer = w
            .running
            .wait(30, editor.add_guests("ana@example.com, nope".into()))
            .unwrap();
        assert_eq!(answer.left, "nope", "{mode:?}");
        assert_eq!(answer.wrong.as_deref(), Some("Not an address: nope"));
        assert_eq!(answer.form.guests.len(), 1);
        assert!(answer.form.guests[0].removable);
        assert_eq!(
            answer.form.guests[0].remove_title.as_deref(),
            Some("Remove ana@example.com")
        );
        let form = w.running.wait(30, editor.remove_guest(0)).unwrap();
        assert!(form.guests.is_empty());
        w.running.mail.close();
    }
}

#[test]
fn a_calendar_pick_takes_that_calendars_reminders() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let form = form_of(&mut w, &editor);
        assert_eq!(form.reminders.len(), 1);
        let family = index_of(&form, "Family");
        let form = w.running.wait(30, editor.set_calendar(family)).unwrap();
        assert_eq!(form.calendar, family);
        assert!(
            form.reminders.is_empty(),
            "{mode:?}: Family keeps none of its own"
        );
        let personal = index_of(&form, "Personal");
        let form = w.running.wait(30, editor.set_calendar(personal)).unwrap();
        assert_eq!(form.reminders.len(), 1);
        // The person's own reminders stay where they put them.
        let form = w.running.wait(30, editor.add_reminder()).unwrap();
        assert_eq!(form.reminders.len(), 2);
        assert!(form.reminders_note.is_none());
        let form = w.running.wait(30, editor.set_calendar(family)).unwrap();
        assert_eq!(
            form.reminders.len(),
            2,
            "{mode:?}: theirs, not the calendar's"
        );
        w.running.mail.close();
    }
}

#[test]
fn a_saved_event_shows_on_the_week() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let day = first_day(&w.sink).unwrap();
        w.running
            .wait(30, editor.set_title("From the editor".into()))
            .unwrap();
        let form = w
            .running
            .wait(30, editor.set_start(day.clone(), 17 * 60))
            .unwrap();
        assert_eq!(form.start_day, day);
        assert!(w.running.wait(30, editor.save()).unwrap(), "{mode:?}");
        until("the new event", &w.sink, |h| on_week(h, "From the editor"));
        w.running.mail.close();
    }
}

#[test]
fn saving_one_of_a_series_asks_which_events() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        until("the series", &w.sink, |h| series_spot_of(h).is_some());
        let spot = series_spot_of(&w.sink).unwrap();
        let editor = w
            .running
            .wait(30, w.calendar.edit(spot))
            .unwrap()
            .expect("the event opens");
        let form = form_of(&mut w, &editor);
        assert_eq!(form.heading, "Edit Event");
        assert_eq!(form.title, "Sprint planning");
        w.running
            .wait(30, editor.set_title("Sprint planning, longer".into()))
            .unwrap();
        assert!(w.running.wait(30, editor.save()).unwrap(), "{mode:?}");
        heard("the question", &w.window, |l| {
            !l.questions.lock().unwrap().is_empty()
        });
        let question = w.window.questions.lock().unwrap()[0].clone();
        assert_eq!(question.heading, "Change a repeating event", "{mode:?}");
        let ids: Vec<&str> = question.responses.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["cancel", "this", "following", "all"]);
        w.running.mail.close();
    }
}

#[test]
fn an_event_someone_else_organizes_opens_limited() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        until("the review", &w.sink, |h| on_week(h, "Quarterly review"));
        let spot = spot_of(&w.sink, "Quarterly review").unwrap();
        let editor = w
            .running
            .wait(30, w.calendar.edit(spot))
            .unwrap()
            .expect("the event opens");
        let form = form_of(&mut w, &editor);
        let line = form.organizer.expect("it says who organizes it");
        assert!(line.contains("Rita"), "{mode:?}: {line}");
        for part in [
            EventPartKind::Title,
            EventPartKind::When,
            EventPartKind::Repeat,
            EventPartKind::Place,
            EventPartKind::Guests,
        ] {
            assert!(form.locked.contains(&part), "{part:?} is the organizer's");
        }
        for part in [
            EventPartKind::Reminders,
            EventPartKind::Busy,
            EventPartKind::Color,
        ] {
            assert!(!form.locked.contains(&part), "{part:?} is the guest's own");
        }
        w.running.mail.close();
    }
}

#[test]
fn quick_creates_more_details_open_with_what_was_typed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let day = first_day(&w.sink).unwrap();
        let at = mailrs_ffi::drag_instant(day, 18.0);
        let quick = w
            .running
            .wait(
                30,
                w.calendar
                    .quick_open(None, None, None, Some(span(at, at + HOUR, false))),
            )
            .unwrap()
            .unwrap();
        let editor = w
            .running
            .wait(
                30,
                w.calendar.quick_more(
                    quick.token,
                    "Typed so far".into(),
                    quick.picked,
                    EventTypeKind::Event,
                ),
            )
            .unwrap()
            .expect("the editor opens");
        let form = form_of(&mut w, &editor);
        assert_eq!(form.title, "Typed so far", "{mode:?}");
        assert!(form.can_save);
        // The popover's token went with it.
        let none = w
            .running
            .wait(
                30,
                w.calendar
                    .quick_more(quick.token, "Again".into(), 0, EventTypeKind::Event),
            )
            .unwrap();
        assert!(none.is_none());
        assert!(!starts_at(&w.sink, "Typed so far", at), "nothing was saved");
        w.running.mail.close();
    }
}

#[test]
fn a_save_then_a_close_is_still_written() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let editor = new_editor(&mut w);
        let day = first_day(&w.sink).unwrap();
        w.running
            .wait(30, editor.set_title("Kept after close".into()))
            .unwrap();
        w.running.wait(30, editor.set_start(day, 19 * 60)).unwrap();
        assert!(w.running.wait(30, editor.save()).unwrap());
        editor.close();
        drop(editor);
        until("the event it kept", &w.sink, |h| {
            on_week(h, "Kept after close")
        });
        w.running.mail.close();
    }
}

#[test]
fn closing_the_editor_drops_a_form_on_its_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let (hold, reaching, let_go) = gate("form");
        let editor = w
            .running
            .wait(30, w.calendar.new_event_holding(None, hold))
            .unwrap()
            .expect("a calendar takes new events");
        let asking = Arc::clone(&editor);
        let answer =
            std::thread::spawn(move || futures::executor::block_on(asking.set_all_day(true)));
        w.running.wait(30, async { reaching.recv().await }).unwrap();
        editor.close();
        // The owner has heard the close once it answers something else.
        let mail = Arc::clone(&w.running.mail);
        assert!(!w.running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        let form = answer.join().unwrap().unwrap();
        assert!(
            form.closed,
            "{mode:?}: the form came to a sheet that is gone"
        );
        w.running.mail.close();
    }
}

// ---- Files ----------------------------------------------------------------

/// A file to attach, written for the test and taken away with it.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn file(name: &str, bytes: usize) -> Scratch {
        let dir = std::env::temp_dir().join(format!("penguin-editor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, vec![b'x'; bytes]).unwrap();
        Scratch(path)
    }

    fn path(&self) -> String {
        self.0.display().to_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Reads the form again, a little at a time, until `done` holds of it.
fn form_until(
    w: &mut Window,
    editor: &Arc<EventEditorHandle>,
    what: &str,
    done: impl Fn(&EventFormData) -> bool,
) -> EventFormData {
    for _ in 0..100 {
        let form = w.running.wait(30, editor.uploads()).unwrap();
        if done(&form) {
            return form;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn attaching_a_file_lists_it_while_it_goes_up() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Plan.odp", 2048);
        let (hold, reaching, let_go) = gate("upload");
        let editor = w
            .running
            .wait(30, w.calendar.new_event_holding(None, hold))
            .unwrap()
            .expect("a calendar takes new events");
        let form = form_of(&mut w, &editor);
        assert_eq!(form.attach.as_deref(), Some("Attach File…"), "{mode:?}");
        assert!(form.files.is_empty());
        let form = w.running.wait(30, editor.attach(file.path())).unwrap();
        assert_eq!(form.files.len(), 1);
        let row = &form.files[0];
        assert_eq!(row.title, "Plan.odp");
        assert_eq!(row.state, UploadStateKind::Uploading);
        assert!(row.upload.is_some());
        assert_eq!(
            row.cancel_title.as_deref(),
            Some("Cancel upload of Plan.odp")
        );
        w.running.wait(30, async { reaching.recv().await }).unwrap();
        let_go.close();
        let form = form_until(&mut w, &editor, "the file on Drive", |f| {
            f.files
                .first()
                .is_some_and(|r| r.state == UploadStateKind::Attached)
        });
        assert!(
            form.files[0]
                .url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
        );
        assert!(form.files[0].upload.is_none());
        w.running.mail.close();
    }
}

#[test]
fn a_canceled_upload_leaves_the_list_and_stays_off_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Cancel.odp", 64);
        let (hold, reaching, let_go) = gate("upload");
        let editor = w
            .running
            .wait(30, w.calendar.new_event_holding(None, hold))
            .unwrap()
            .unwrap();
        let form = w.running.wait(30, editor.attach(file.path())).unwrap();
        let id = form.files[0].upload.expect("it is uploading");
        let form = w.running.wait(30, editor.cancel_upload(id)).unwrap();
        assert!(form.files.is_empty(), "{mode:?}");
        let _ = reaching;
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(
            form_of(&mut w, &editor).files.is_empty(),
            "{mode:?}: it stays off"
        );
        w.running.mail.close();
    }
}

#[test]
fn an_account_without_drive_is_asked_for_access() {
    let _demo = demo_lock();
    let _withheld = DemoVar::set("MAILRS_DEMO_WITHHOLD_DRIVE", "1");
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Asked.odp", 64);
        let editor = new_editor(&mut w);
        w.running.wait(30, editor.attach(file.path())).unwrap();
        heard("the ask", &w.window, |l| !l.asks.lock().unwrap().is_empty());
        let form = form_until(&mut w, &editor, "no file listed", |f| f.files.is_empty());
        assert!(form.files.is_empty(), "{mode:?}: no file joined the event");
        w.running.mail.close();
    }
}

#[test]
fn a_guest_gets_no_attach_button() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        until("the review", &w.sink, |h| on_week(h, "Quarterly review"));
        let spot = spot_of(&w.sink, "Quarterly review").unwrap();
        let editor = w
            .running
            .wait(30, w.calendar.edit(spot))
            .unwrap()
            .expect("the event opens");
        let form = form_of(&mut w, &editor);
        assert!(form.attach.is_none(), "{mode:?}");
        let deck = form
            .files
            .iter()
            .find(|f| f.title == "Quarterly review deck")
            .expect("the deck is listed");
        assert!(deck.share.is_none() && deck.remove_title.is_none());
        w.running.mail.close();
    }
}

#[test]
fn unticking_share_keeps_the_file_to_the_organizer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Shared.odp", 64);
        let editor = new_editor(&mut w);
        w.running
            .wait(30, editor.add_guests("ana@example.com".into()))
            .unwrap();
        w.running.wait(30, editor.attach(file.path())).unwrap();
        let form = form_until(&mut w, &editor, "the file on Drive", |f| {
            f.files
                .first()
                .is_some_and(|r| r.state == UploadStateKind::Attached)
        });
        assert_eq!(form.files[0].share, Some(true), "{mode:?}");
        assert_eq!(
            form.files[0].note.as_deref(),
            Some("Guests can open this file")
        );
        let form = w.running.wait(30, editor.set_share(0, false)).unwrap();
        assert_eq!(form.files[0].share, Some(false));
        assert_eq!(
            form.files[0].note.as_deref(),
            Some("Not shared with the guests")
        );
        let form = w.running.wait(30, editor.detach(0)).unwrap();
        assert!(form.files.is_empty());
        w.running.mail.close();
    }
}

#[test]
fn an_upload_that_ends_after_the_sheet_closed_attaches_nothing() {
    let _demo = demo_lock();
    let _withheld = DemoVar::set("MAILRS_DEMO_WITHHOLD_DRIVE", "1");
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Late.odp", 64);
        let (hold, reaching, let_go) = gate("upload");
        let editor = w
            .running
            .wait(30, w.calendar.new_event_holding(None, hold))
            .unwrap()
            .unwrap();
        w.running.wait(30, editor.attach(file.path())).unwrap();
        w.running.wait(30, async { reaching.recv().await }).unwrap();
        editor.close();
        // The owner has heard the close once it answers something else.
        let mail = Arc::clone(&w.running.mail);
        assert!(!w.running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(700));
        assert!(
            w.window.asks.lock().unwrap().is_empty(),
            "{mode:?}: the answer came to a sheet that is gone and asked for nothing"
        );
        w.running.mail.close();
    }
}

#[test]
fn an_upload_in_flight_does_not_hold_quit() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let file = Scratch::file("Slow.odp", 64);
        let (hold, reaching, let_go) = gate("upload");
        let editor = w
            .running
            .wait(30, w.calendar.new_event_holding(None, hold))
            .unwrap()
            .unwrap();
        w.running.wait(30, editor.attach(file.path())).unwrap();
        w.running.wait(30, async { reaching.recv().await }).unwrap();
        let started = std::time::Instant::now();
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.prepare_to_quit()).unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{mode:?}: quit did not wait for the upload"
        );
        drop(let_go);
        w.running.mail.close();
    }
}

#[test]
fn new_focus_time_and_out_of_office_open_the_editor_on_their_type() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let bar = w.sink.last_bar().expect("the bar is drawn");
        let kinds: Vec<EventTypeKind> = bar.new_event.types.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                EventTypeKind::Event,
                EventTypeKind::FocusTime,
                EventTypeKind::OutOfOffice
            ],
            "{mode:?}: the demo's Google calendar takes all three"
        );
        for kind in [EventTypeKind::FocusTime, EventTypeKind::OutOfOffice] {
            let editor = w
                .running
                .wait(30, w.calendar.new_event(Some(kind)))
                .unwrap()
                .expect("a calendar takes the type");
            let form = form_of(&mut w, &editor);
            let chosen = form.kind.map(|at| form.kinds[at as usize].kind);
            assert_eq!(chosen, Some(kind), "{mode:?}: {form:?}");
            editor.close();
        }
        w.running.mail.close();
    }
}
