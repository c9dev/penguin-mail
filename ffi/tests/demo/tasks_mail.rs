//! Tasks beside the mail, in the calendar, in reminders and after a reply,
//! through `PenguinMail` against the demo core.

use std::sync::Arc;

use mailrs_client::settings::UndoSend;
use mailrs_ffi::{
    AgendaChange, CalendarViewKind, EngineEvent, KeyPressData, ReminderButtonKind, ReminderOutcome,
    ReplyKindData, SendOutcome, SendWhenData, SpaceKind, TaskStripData, TasksKeyKind, ThreadKey,
};

use super::calendar::{Heard, open, until};
use super::calendar_changes::window;
use super::reminders::{check, choose, desktop};
use crate::common::{BOTH, Running, change_settings, demo_lock};

/// The conversation the demo task `title` was made from.
fn thread_of(running: &mut Running, title: &str) -> ThreadKey {
    let mail = Arc::clone(&running.mail);
    let threads = running.wait(30, mail.task_threads()).unwrap();
    for found in threads {
        let key = ThreadKey {
            account: found.account,
            thread_id: found.thread,
            message_id: None,
        };
        if strips(running, &key).iter().any(|s| s.title == title) {
            return key;
        }
    }
    panic!("no conversation has {title}");
}

fn strips(running: &mut Running, key: &ThreadKey) -> Vec<TaskStripData> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.task_strips(key.clone())).unwrap()
}

/// The next change the main window says with Undo.
pub(super) fn said(running: &mut Running) -> (String, u64) {
    let events = running.events.clone();
    running.wait_for(30, "a change to say", async move {
        loop {
            if let EngineEvent::TasksSaid { line, token } = events.recv().await.unwrap() {
                return (line, token);
            }
        }
    })
}

fn undo(running: &mut Running, token: u64) -> bool {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.undo_tasks(token)).unwrap()
}

#[test]
fn n_and_command_f_are_the_pages_only_while_it_shows() {
    let _demo = demo_lock();
    let press = |characters: &str, command| KeyPressData {
        key_code: 0,
        characters: characters.into(),
        command,
        shift: false,
        option: false,
        control: false,
    };
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(mail.tasks_key(press("n", false), false), None);
        running.wait(30, mail.show_space(SpaceKind::Tasks)).unwrap();
        assert_eq!(mail.tasks_key(press("n", false), false), Some(TasksKeyKind::Entry));
        assert_eq!(mail.tasks_key(press("f", true), true), Some(TasksKeyKind::Search));
        assert_eq!(mail.tasks_key(press("n", false), true), None, "typed in a field");
        running.wait(30, mail.show_space(SpaceKind::Mail)).unwrap();
        mail.close();
    }
}

#[test]
fn a_task_made_from_a_message_shows_over_it_until_it_is_taken_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let key = thread_of(&mut running, "Send Priya the offsite budget");
        let mail = Arc::clone(&running.mail);
        let form = running.wait(30, mail.new_task(key.clone())).unwrap().unwrap();
        assert!(!form.title.is_empty() && !form.lists.is_empty());
        // The form names the message it was read from, which adding links.
        let key = ThreadKey {
            message_id: Some(form.message.clone()),
            ..key
        };
        let read_again = running.wait(30, mail.new_task(key.clone())).unwrap().unwrap();
        assert_eq!(read_again.message, form.message);
        assert!(form.days.iter().any(|d| d.day == form.day), "its day is among the pills");
        let before = strips(&mut running, &key).len();
        let list = form.lists[0].id;
        let refused = mail.add_task(key.clone(), "  ".into(), None, list);
        assert!(!running.wait(30, refused).unwrap(), "a task needs a name");
        let mail = Arc::clone(&running.mail);
        let made = mail.add_task(key.clone(), "Ask about trains".into(), None, list);
        assert!(running.wait(30, made).unwrap());
        let (line, token) = said(&mut running);
        assert_eq!(line, "Added “Ask about trains”");
        let now = strips(&mut running, &key);
        assert_eq!(now.len(), before + 1);
        let strip = now.iter().find(|s| s.title == "Ask about trains").unwrap();
        assert!(strip.color.starts_with('#'));
        assert!(undo(&mut running, token));
        assert_eq!(strips(&mut running, &key).len(), before);
        assert!(!undo(&mut running, token), "an undo runs once");
        running.mail.close();
    }
}

#[test]
fn a_strips_ring_ticks_with_undo_and_the_mark_goes_with_the_last_task() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let title = "Answer Harbor Lane about the lease";
        let key = thread_of(&mut running, title);
        let id = strips(&mut running, &key)[0].id;
        let mail = Arc::clone(&running.mail);
        let marks = |running: &mut Running| running.wait(30, running.mail.clone().task_threads()).unwrap();
        let marked = marks(&mut running).len();
        assert!(running.wait(30, mail.tick_task(id)).unwrap());
        let (line, token) = said(&mut running);
        assert!(line.contains(title), "{line}");
        assert!(strips(&mut running, &key).is_empty());
        assert_eq!(marks(&mut running).len(), marked - 1);
        assert!(!running.wait(30, mail.tick_task(id)).unwrap(), "it is done already");
        assert!(undo(&mut running, token));
        assert_eq!(strips(&mut running, &key).len(), 1);
        mail.close();
    }
}

#[test]
fn a_reply_that_goes_out_ticks_its_task_with_undo() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let title = "Answer Harbor Lane about the lease";
        let key = thread_of(&mut running, title);
        let mail = Arc::clone(&running.mail);
        let mut draft = running
            .wait(30, mail.respond(ReplyKindData::Reply, key.clone(), None))
            .unwrap();
        draft.html = format!("<p>We will renew.</p>{}", draft.html);
        let sent = running.wait(30, mail.send(draft, SendWhenData::Now, None)).unwrap();
        assert_eq!(sent, SendOutcome::Handed);
        let (line, token) = said(&mut running);
        assert!(line.contains(title), "{line}");
        assert!(strips(&mut running, &key).is_empty(), "{mode:?}: the reply ticked it");
        assert!(undo(&mut running, token));
        assert_eq!(strips(&mut running, &key).len(), 1);
        mail.close();
    }
}

#[test]
fn a_day_lists_four_tasks_over_its_events_and_folds_the_rest() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        calendar.set_view(CalendarViewKind::Day);
        let lane = |h: &Heard| h.last_page().filter(|p| p.days.len() == 1).map(|p| p.tasks);
        until("the day's tasks", &heard, |h| lane(h).is_some_and(|l| l.len() == 1));
        let today = lane(&heard).unwrap().remove(0);
        assert_eq!((today.shown.len(), today.more), (4, None), "four fit");
        let page = heard.last_page().unwrap();
        assert!(page.strip.iter().all(|s| s.block.task.is_none()), "the strip holds events");

        let key = thread_of(&mut running, "Send Priya the offsite budget");
        let mail = Arc::clone(&running.mail);
        let form = running.wait(30, mail.new_task(key.clone())).unwrap().unwrap();
        let day = Some(page.days[0].day.clone());
        let made = mail.add_task(key, "One more".into(), day, form.lists[0].id);
        assert!(running.wait(30, made).unwrap());
        until("the fold", &heard, |h| {
            lane(h).is_some_and(|l| l.first().is_some_and(|d| d.rest.len() == 2))
        });
        let today = lane(&heard).unwrap().remove(0);
        assert_eq!((today.shown.len(), today.more.as_deref()), (3, Some("2 more")));

        let ring = today.shown[0].clone();
        assert!(ring.tick_name.contains(&ring.title));
        assert!(running.wait(30, mail.tick_task(ring.id)).unwrap());
        until("the ticked one gone", &heard, |h| {
            lane(h).is_some_and(|l| l.first().is_some_and(|d| d.shown.iter().all(|t| t.id != ring.id)))
        });
        mail.close();
    }
}

#[test]
fn month_and_agenda_carry_rings_and_the_sidebar_hides_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        calendar.set_view(CalendarViewKind::Month);
        calendar.resized(1400.0, 1600.0);
        let ringed = |h: &Heard| {
            h.last_page().is_some_and(|p| {
                p.weeks.iter().flat_map(|w| &w.bars).any(|b| b.block.task.is_some())
            })
        };
        until("the month's rings", &heard, ringed);
        until("the sidebar", &heard, |h| h.last_sidebar().is_some_and(|s| s.tasks));
        calendar.set_view(CalendarViewKind::Agenda);
        until("the agenda's rings", &heard, |h| {
            h.agendas.lock().unwrap().iter().any(|c| {
                let AgendaChange::Replace { days } = c else { return false };
                days.iter().flat_map(|d| &d.rows).any(|r| {
                    r.block.task.is_some() && r.subtitle.contains("Tasks")
                })
            })
        });
        calendar.set_view(CalendarViewKind::Month);
        until("the month again", &heard, ringed);
        running.wait(30, calendar.set_tasks(false)).unwrap();
        until("a month without them", &heard, |h| {
            !ringed(h) && h.last_sidebar().is_some_and(|s| !s.tasks)
        });
        running.wait(30, calendar.set_tasks(true)).unwrap();
        until("the rings back", &heard, ringed);
        running.mail.close();
    }
}

/// Today at `h`:`m` on the local clock.
fn today_at(h: u32, m: u32) -> i64 {
    chrono::Local::now()
        .date_naive()
        .and_hms_opt(h, m, 0)
        .unwrap()
        .and_local_timezone(chrono::Local)
        .earliest()
        .unwrap()
        .timestamp_millis()
}

#[test]
fn a_task_reminds_once_snoozes_and_is_ticked_from_its_reminder() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        let title = "Task: Send Priya the offsite budget";
        let posts = || {
            let posted = desktop.posted.lock().unwrap();
            posted.iter().filter(|n| n.title == title).cloned().collect::<Vec<_>>()
        };
        let late = today_at(23, 40);
        check(&mut w, late);
        check(&mut w, late);
        let first = posts();
        assert_eq!(first.len(), 1, "{mode:?}: it goes up once");
        let notice = &first[0];
        assert!(notice.body.contains("Priya"), "who it is from: {}", notice.body);
        let kinds: Vec<_> = notice.buttons.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [ReminderButtonKind::MarkDone, ReminderButtonKind::Snooze]);

        let ReminderOutcome::ShowTask { id } = choose(&mut w, notice.target.clone(), None) else {
            panic!("a click opens the task")
        };
        let snooze = Some(ReminderButtonKind::Snooze);
        assert_eq!(choose(&mut w, notice.target.clone(), snooze), ReminderOutcome::Snoozed);
        assert!(desktop.withdrawn.lock().unwrap().contains(&notice.id));
        check(&mut w, late + 4 * 60_000);
        assert_eq!(posts().len(), 1, "{mode:?}: the snooze still runs");
        check(&mut w, late + 6 * 60_000);
        assert_eq!(posts().len(), 2, "{mode:?}: it came back");

        let done = Some(ReminderButtonKind::MarkDone);
        assert_eq!(choose(&mut w, notice.target.clone(), done), ReminderOutcome::Done);
        let mail = Arc::clone(&w.running.mail);
        assert!(!w.running.wait(30, mail.tick_task(id)).unwrap(), "it is done already");
        mail.close();
    }
}

/// A notification service that takes each reminder and says so two
/// seconds later, so a check waits on it, as it may on a busy Mac.
struct SlowDesktop {
    mail: Arc<mailrs_ffi::PenguinMail>,
    posted: std::sync::Mutex<Vec<String>>,
}

impl mailrs_ffi::ReminderPoster for SlowDesktop {
    fn post(&self, notice: mailrs_ffi::ReminderNoticeData) {
        self.posted.lock().unwrap().push(notice.title);
        let mail = Arc::clone(&self.mail);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            mail.reminder_posted(notice.id, true);
        });
    }

    fn withdraw(&self, _ids: Vec<String>) {}
}

/// Waits up to `secs` for the desktop to have been given `title`.
fn shown_within(desktop: &SlowDesktop, title: &str, secs: u64) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < until {
        if desktop.posted.lock().unwrap().iter().any(|t| t == title) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

#[test]
fn a_reminder_set_while_a_check_waits_on_the_desktop_goes_up_after_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        // With no poster yet the check shows nothing, so the demo's task
        // is still due when the desktop comes.
        running.wait(30, mail.check_reminders_for_tests(today_at(23, 40)));
        let desktop = Arc::new(SlowDesktop {
            mail: Arc::clone(&mail),
            posted: std::sync::Mutex::default(),
        });
        let poster = Arc::clone(&desktop) as Arc<dyn mailrs_ffi::ReminderPoster>;
        running.wait(30, mail.set_reminder_poster(poster));
        let first = "Task: Send Priya the offsite budget";
        assert!(shown_within(&desktop, first, 10), "{mode:?}: the due task goes up");

        // The check waits for the desktop's answer while this one is set.
        let (tasks, drawn) = super::tasks::opened(&mut running);
        assert!(running.wait(30, tasks.add("Water the plants today".into())).unwrap());
        let row = drawn.now().rows.into_iter().find(|r| r.title == "Water the plants");
        let id = row.expect("the new task is today's").id;
        let remind = mailrs_ffi::TaskEditData::Remind { at: Some("23:30".into()) };
        running.wait(30, tasks.edit(id, remind)).unwrap();
        assert!(
            shown_within(&desktop, "Task: Water the plants", 15),
            "{mode:?}: it goes up once the check ends, not a minute later"
        );
        mail.close();
    }
}
