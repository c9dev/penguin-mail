//! The next-event card, against the demo core.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mailrs_ffi::{CalendarHold, NextEventData};

use super::calendar::{until, with_sidebar};
use super::calendar_changes::{Window, on_week, window};
use crate::common::{BOTH, demo_lock};

fn next(w: &mut Window) -> Option<NextEventData> {
    let mail = Arc::clone(&w.running.mail);
    w.running.wait(30, mail.next_event()).unwrap()
}

/// Reads the card a little at a time until `done` holds of it.
fn card_until(
    w: &mut Window,
    what: &str,
    done: impl Fn(&Option<NextEventData>) -> bool,
) -> Option<NextEventData> {
    for _ in 0..150 {
        let card = next(w);
        if done(&card) {
            return card;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

/// Whether the card shows nothing, or an event of another calendar than
/// the one named: what else is on at the hour the test runs is not the
/// test's to know.
fn off(account: i64, calendar: &str) -> impl Fn(&Option<NextEventData>) -> bool {
    let calendar = calendar.to_string();
    move |card| {
        card.as_ref().is_none_or(|card| {
            (card.spot.account, card.spot.calendar.as_str()) != (account, calendar.as_str())
        })
    }
}

fn ready(mode: crate::common::Mode) -> Window {
    let w = window(mode);
    until("the week", &w.sink, |h| on_week(h, "Dentist"));
    until("the calendar list", &w.sink, with_sidebar);
    w
}

#[test]
fn the_demo_shows_its_next_event_in_its_color() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let card = card_until(&mut w, "the card", Option::is_some).unwrap();
        // The demo's own event is blue. At a few hours of the week another
        // one starts as soon, such as Thursday's dentist at 10:00, and the
        // card has the color that event has on the page.
        let color = if card.spot.id == "demo-next-event" {
            "#3584e4".to_string()
        } else {
            let page = w.sink.last_page().expect("the week is on the page");
            let on_page = page.timed.iter().find(|t| t.block.spot == card.spot);
            on_page.expect("the event is on the page").block.color.clone()
        };
        assert_eq!(card.color, color, "{mode:?}: the event's own color");
        assert!(card.when.starts_with("Next · in "), "{}", card.when);
        assert!(card.what.contains(" · "), "{}", card.what);
        assert!(card.spoken.contains(&card.what) && card.spoken.contains(&card.when));
        w.running.mail.close();
    }
}

#[test]
fn hiding_its_calendar_takes_the_card_down() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let card = card_until(&mut w, "the card", Option::is_some).unwrap();
        let (account, calendar) = (card.spot.account, card.spot.calendar.clone());
        w.running
            .wait(30, w.calendar.set_shown(account, calendar.clone(), false))
            .unwrap();
        card_until(&mut w, "no card of that calendar", off(account, &calendar));
        w.running
            .wait(30, w.calendar.set_shown(account, calendar, true))
            .unwrap();
        card_until(&mut w, "the card back", Option::is_some);
        w.running.mail.close();
    }
}

#[test]
fn a_tick_reads_the_card_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let before = card_until(&mut w, "the card", Option::is_some).unwrap();
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.next_event_tick_for_tests());
        let after = next(&mut w).unwrap();
        assert_eq!(after.spot, before.spot, "{mode:?}: the same event");
        w.running.mail.close();
    }
}

/// Holds the first read until the test lets it go.
struct FirstRead {
    reads: AtomicUsize,
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl CalendarHold for FirstRead {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != "read" || self.reads.fetch_add(1, Ordering::SeqCst) != 0 {
            return None;
        }
        let (reached, release) = (self.reached.clone(), self.release.clone());
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn an_older_read_that_lands_late_is_dropped() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let card = card_until(&mut w, "the card", Option::is_some).unwrap();
        let (reached, reaching) = async_channel::unbounded();
        let (let_go, release) = async_channel::bounded(1);
        let hold = Arc::new(FirstRead {
            reads: AtomicUsize::new(0),
            reached,
            release,
        });
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.hold_next_event_for_tests(hold));
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.refresh_next_event_for_tests());
        // The first read has the card; it waits to be drawn.
        w.running.wait(30, async { reaching.recv().await }).unwrap();
        let (account, calendar) = (card.spot.account, card.spot.calendar.clone());
        let calendar_name = calendar.clone();
        w.running
            .wait(30, w.calendar.set_shown(account, calendar, false))
            .unwrap();
        card_until(
            &mut w,
            "no card of that calendar",
            off(account, &calendar_name),
        );
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(
            off(account, &calendar_name)(&next(&mut w)),
            "{mode:?}: the older read did not put the card back"
        );
        w.running.mail.close();
    }
}

#[test]
fn a_calendar_setting_redraws_an_open_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let before = w.sink.pages.lock().unwrap().len();
        let mail = Arc::clone(&w.running.mail);
        let settings = w
            .running
            .wait(30, async move { mail.open_settings().await })
            .expect("settings open");
        w.running
            .wait(30, async move {
                settings.set_choice("week-start".into(), 1).await
            })
            .expect("the week start changes");
        until("the page drawn again", &w.sink, |h| {
            h.pages.lock().unwrap().len() > before
        });
        w.running.mail.close();
    }
}

#[test]
fn a_refresh_ends_when_its_pass_ended() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = ready(mode);
        let mail = Arc::clone(&w.running.mail);
        // The call comes back only once the pass has run.
        w.running
            .wait(30, async move { mail.refresh_calendars().await });
        w.running.mail.close();
    }
}
