//! Event reminders through ffi, against the demo core: what is posted
//! and when, and what a click on the banner or one of its buttons gives.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use mailrs_ffi::{
    PenguinMail, ReminderButtonKind, ReminderNoticeData, ReminderOutcome, ReminderPoster,
};

use super::calendar_changes::{Window, window};
use crate::common::{BOTH, demo_lock};

const MINUTE: i64 = 60_000;

/// A notification service that records what it is given and answers, from
/// the post itself, whether it took it.
pub(super) struct Desktop {
    mail: OnceLock<Arc<PenguinMail>>,
    takes: AtomicBool,
    pub(super) posted: Mutex<Vec<ReminderNoticeData>>,
    pub(super) withdrawn: Mutex<Vec<String>>,
}

impl ReminderPoster for Desktop {
    fn post(&self, notice: ReminderNoticeData) {
        let id = notice.id.clone();
        self.posted.lock().unwrap().push(notice);
        if let Some(mail) = self.mail.get() {
            mail.reminder_posted(id, self.takes.load(Ordering::SeqCst));
        }
    }

    fn withdraw(&self, ids: Vec<String>) {
        self.withdrawn.lock().unwrap().extend(ids);
    }
}

pub(super) fn desktop(w: &mut Window, takes: bool) -> Arc<Desktop> {
    let desktop = Arc::new(Desktop {
        mail: OnceLock::new(),
        takes: AtomicBool::new(takes),
        posted: Mutex::default(),
        withdrawn: Mutex::default(),
    });
    let _ = desktop.mail.set(Arc::clone(&w.running.mail));
    let mail = Arc::clone(&w.running.mail);
    let poster = Arc::clone(&desktop) as Arc<dyn ReminderPoster>;
    w.running.wait(30, mail.set_reminder_poster(poster));
    desktop
}

pub(super) fn check(w: &mut Window, at: i64) {
    let mail = Arc::clone(&w.running.mail);
    w.running.wait(30, mail.check_reminders_for_tests(at));
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// The demo's call with Rita starts 10 to 15 minutes after the demo does,
/// and its calendar reminds ten minutes before.
fn call(desktop: &Desktop) -> Option<ReminderNoticeData> {
    desktop
        .posted
        .lock()
        .unwrap()
        .iter()
        .find(|n| n.title == "Call with Rita")
        .cloned()
}

pub(super) fn choose(
    w: &mut Window,
    target: String,
    button: Option<ReminderButtonKind>,
) -> ReminderOutcome {
    let mail = Arc::clone(&w.running.mail);
    w.running
        .wait(30, mail.reminder_chosen(target, button))
        .unwrap()
}

#[test]
fn the_demos_call_reminds_ten_minutes_before() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        // The reminder can be due as the demo starts, so look back a little.
        check(&mut w, now() - 5 * MINUTE);
        assert!(call(&desktop).is_none(), "{mode:?}: not yet");
        check(&mut w, now() + 11 * MINUTE);
        let notice = call(&desktop).unwrap_or_else(|| panic!("{mode:?}: the call reminds"));
        let kinds: Vec<_> = notice.buttons.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [ReminderButtonKind::Join, ReminderButtonKind::Snooze]
        );
        assert!(notice.buttons.iter().all(|b| !b.title.is_empty()));
        let count = desktop.posted.lock().unwrap().len();
        check(&mut w, now() + 11 * MINUTE);
        assert_eq!(
            desktop.posted.lock().unwrap().len(),
            count,
            "{mode:?}: a reminder goes up once"
        );
        w.running.mail.close();
    }
}

#[test]
fn a_reminder_the_desktop_did_not_take_goes_up_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, false);
        let at = now() + 11 * MINUTE;
        check(&mut w, at);
        let offered = |d: &Desktop| {
            d.posted
                .lock()
                .unwrap()
                .iter()
                .filter(|n| n.title == "Call with Rita")
                .count()
        };
        assert!(offered(&desktop) >= 1, "{mode:?}: it was offered");
        let refused = offered(&desktop);
        desktop.takes.store(true, Ordering::SeqCst);
        check(&mut w, at);
        let taken = offered(&desktop);
        assert!(taken > refused, "{mode:?}: the refused one came again");
        check(&mut w, at);
        assert_eq!(
            offered(&desktop),
            taken,
            "{mode:?}: once taken, it stays down"
        );
        w.running.mail.close();
    }
}

#[test]
fn join_gives_the_meet_link() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        check(&mut w, now() + 11 * MINUTE);
        let notice = call(&desktop).unwrap();
        let outcome = choose(&mut w, notice.target, Some(ReminderButtonKind::Join));
        assert_eq!(
            outcome,
            ReminderOutcome::Join {
                url: "https://meet.google.com/pmd-demo-call".into()
            },
            "{mode:?}"
        );
        w.running.mail.close();
    }
}

#[test]
fn snooze_withdraws_and_posts_again_later() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        let at = now() + 11 * MINUTE;
        check(&mut w, at);
        let notice = call(&desktop).unwrap();
        let before = desktop.posted.lock().unwrap().len();
        let outcome = choose(
            &mut w,
            notice.target.clone(),
            Some(ReminderButtonKind::Snooze),
        );
        assert_eq!(outcome, ReminderOutcome::Snoozed, "{mode:?}");
        assert!(
            desktop.withdrawn.lock().unwrap().contains(&notice.id),
            "{mode:?}: the banner goes"
        );
        check(&mut w, at + 4 * MINUTE);
        assert_eq!(
            desktop.posted.lock().unwrap().len(),
            before,
            "{mode:?}: not yet"
        );
        check(&mut w, at + 5 * MINUTE + 1_000);
        let again = desktop
            .posted
            .lock()
            .unwrap()
            .iter()
            .filter(|n| n.id == notice.id)
            .count();
        assert_eq!(again, 2, "{mode:?}: five minutes later it is up again");
        w.running.mail.close();
    }
}

#[test]
fn a_click_gives_the_event_to_show() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        check(&mut w, now() + 11 * MINUTE);
        let notice = call(&desktop).unwrap();
        match choose(&mut w, notice.target, None) {
            ReminderOutcome::Show { spot } => {
                assert_eq!(
                    (spot.calendar.as_str(), spot.id.as_str()),
                    ("primary", "democallrita")
                );
            }
            other => panic!("{mode:?}: {other:?}"),
        }
        w.running.mail.close();
    }
}

#[test]
fn a_click_on_an_event_since_deleted_does_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let desktop = desktop(&mut w, true);
        check(&mut w, now() + 11 * MINUTE);
        let gone = call(&desktop)
            .unwrap()
            .target
            .replace("democallrita", "deleted");
        for button in [None, Some(ReminderButtonKind::Join)] {
            assert_eq!(
                choose(&mut w, gone.clone(), button),
                ReminderOutcome::Done,
                "{mode:?}: {button:?}"
            );
        }
        w.running.mail.close();
    }
}
