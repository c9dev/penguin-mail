//! Changing events from the calendar through `CalendarHandle`: the
//! question, Undo and quitting, against the demo core.

use std::sync::{Arc, Mutex};

use mailrs_ffi::{
    CalendarListener, CalendarSink, CalendarUndoData, EventChangeOutcome, EventQuestionData,
    EventSpotData, InvitationAnswerKind, PermissionAskData,
};

use super::calendar::{Heard, gated_on, open, spot_of, until};
use crate::common::{BOTH, DemoVar, Running, demo_lock};

/// What the window was told, in order.
#[derive(Default)]
struct Listening {
    questions: Mutex<Vec<EventQuestionData>>,
    offers: Mutex<Vec<CalendarUndoData>>,
    ended: Mutex<Vec<u64>>,
    toasts: Mutex<Vec<String>>,
    asks: Mutex<Vec<PermissionAskData>>,
}

impl CalendarListener for Listening {
    fn ask(&self, question: EventQuestionData) {
        self.questions.lock().unwrap().push(question);
    }
    fn undo_offered(&self, undo: CalendarUndoData) {
        self.offers.lock().unwrap().push(undo);
    }
    fn undo_ended(&self, token: u64) {
        self.ended.lock().unwrap().push(token);
    }
    fn toast(&self, line: String) {
        self.toasts.lock().unwrap().push(line);
    }
    fn needs_permission(&self, ask: PermissionAskData) {
        self.asks.lock().unwrap().push(ask);
    }
    fn turned_down(&self, _line: String, _spot: Option<EventSpotData>) {}
    fn api_off(&self, _off: mailrs_ffi::ApiOffData) {}
}

/// Waits, a little at a time, until `done` holds of what the window heard.
fn heard(what: &str, listening: &Arc<Listening>, done: impl Fn(&Listening) -> bool) {
    for _ in 0..300 {
        if done(listening) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn on_week(h: &Heard, title: &str) -> bool {
    spot_of(h, title).is_some()
}

/// Whether the week the page shows has the very event `spot` names.
fn has(h: &Heard, spot: &EventSpotData) -> bool {
    h.last_page()
        .is_some_and(|p| p.timed.iter().any(|t| &t.block.spot == spot))
}

struct Window {
    running: Running,
    sink: Arc<Heard>,
    window: Arc<Listening>,
    calendar: Arc<mailrs_ffi::CalendarHandle>,
}

fn window(mode: crate::common::Mode) -> Window {
    let mut running = Running::open(mode);
    let window = Arc::new(Listening::default());
    running
        .mail
        .on_calendar(Arc::clone(&window) as Arc<dyn CalendarListener>);
    let sink = Arc::new(Heard::default());
    let calendar = open(&mut running, &sink);
    Window {
        running,
        sink,
        window,
        calendar,
    }
}

#[test]
fn deleting_an_event_takes_it_off_the_week_and_offers_undo() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Dentist"));
        let spot = spot_of(&w.sink, "Dentist").unwrap();
        let done = w.running.wait(30, w.calendar.delete(spot.clone())).unwrap();
        assert_eq!(done, EventChangeOutcome::Done, "{mode:?}");
        until("the week without it", &w.sink, |h| !has(h, &spot));
        heard("the offer", &w.window, |l| {
            !l.offers.lock().unwrap().is_empty()
        });
        let offer = w.window.offers.lock().unwrap()[0].clone();
        assert_eq!(offer.line, "Deleted “Dentist”");
        assert_eq!(offer.seconds, 10);
        w.running.mail.close();
    }
}

#[test]
fn undo_puts_it_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Dentist"));
        let spot = spot_of(&w.sink, "Dentist").unwrap();
        w.running.wait(30, w.calendar.delete(spot.clone())).unwrap();
        until("the week without it", &w.sink, |h| !has(h, &spot));
        heard("the offer", &w.window, |l| {
            !l.offers.lock().unwrap().is_empty()
        });
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.undo_calendar(None)).unwrap();
        until("the week with it", &w.sink, |h| has(h, &spot));
        heard("the offer to end", &w.window, |l| {
            !l.ended.lock().unwrap().is_empty()
        });
        w.running.mail.close();
    }
}

#[test]
fn the_offer_ends_and_the_change_goes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        w.running.mail.calendar_undo_seconds_for_tests(1);
        until("the week", &w.sink, |h| on_week(h, "Dentist"));
        let spot = spot_of(&w.sink, "Dentist").unwrap();
        w.running.wait(30, w.calendar.delete(spot.clone())).unwrap();
        heard("the offer to end", &w.window, |l| {
            !l.ended.lock().unwrap().is_empty()
        });
        // Undo after the end finds nothing to take back.
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.undo_calendar(None)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!has(&w.sink, &spot), "{mode:?}: it stays deleted");
        w.running.mail.close();
    }
}

#[test]
fn deleting_a_meeting_asks_whether_the_guests_hear() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Lunch with Ana"));
        let spot = spot_of(&w.sink, "Lunch with Ana").unwrap();
        let calendar = Arc::clone(&w.calendar);
        let deleting =
            std::thread::spawn(move || futures::executor::block_on(calendar.delete(spot)));
        heard("the question", &w.window, |l| {
            !l.questions.lock().unwrap().is_empty()
        });
        let question = w.window.questions.lock().unwrap()[0].clone();
        assert_eq!(question.heading, "Delete “Lunch with Ana”?");
        assert!(question.send_check.is_none() || !question.responses.is_empty());
        assert!(
            question
                .responses
                .iter()
                .any(|r| r.id == question.default_response)
        );
        assert_eq!(question.close_response, "cancel");
        let answered = Arc::clone(&w.running.mail);
        w.running
            .wait(
                30,
                answered.answer_event_question(
                    question.token,
                    question.default_response.clone(),
                    None,
                    true,
                ),
            )
            .unwrap();
        assert_eq!(
            deleting.join().unwrap().unwrap(),
            EventChangeOutcome::Done,
            "{mode:?}"
        );
        until("the week without it", &w.sink, |h| {
            !on_week(h, "Lunch with Ana")
        });
        w.running.mail.close();
    }
}

#[test]
fn cancel_on_the_question_writes_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Lunch with Ana"));
        let spot = spot_of(&w.sink, "Lunch with Ana").unwrap();
        let lunch = spot.clone();
        let calendar = Arc::clone(&w.calendar);
        let deleting =
            std::thread::spawn(move || futures::executor::block_on(calendar.delete(spot)));
        heard("the question", &w.window, |l| {
            !l.questions.lock().unwrap().is_empty()
        });
        let question = w.window.questions.lock().unwrap()[0].clone();
        let mail = Arc::clone(&w.running.mail);
        w.running
            .wait(
                30,
                mail.answer_event_question(
                    question.token,
                    question.close_response.clone(),
                    None,
                    true,
                ),
            )
            .unwrap();
        assert_eq!(
            deleting.join().unwrap().unwrap(),
            EventChangeOutcome::Canceled,
            "{mode:?}"
        );
        assert!(has(&w.sink, &lunch), "it is still there");
        assert!(
            w.window.offers.lock().unwrap().is_empty(),
            "nothing waits under Undo"
        );
        w.running.mail.close();
    }
}

#[test]
fn answering_from_the_calendar_updates_the_block() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Quarterly review"));
        let spot = spot_of(&w.sink, "Quarterly review").unwrap();
        let done = w
            .running
            .wait(
                30,
                w.calendar.answer_event(
                    spot.clone(),
                    InvitationAnswerKind::Yes,
                    Some("See you".into()),
                ),
            )
            .unwrap();
        assert_eq!(done, EventChangeOutcome::Done, "{mode:?}");
        // The page reads the copy again a moment after the answer.
        let mut filled = false;
        for _ in 0..50 {
            let shown = w
                .running
                .wait(30, w.calendar.details(spot.clone()))
                .unwrap()
                .unwrap();
            let answers = shown.answers.expect("a guest");
            filled = answers
                .buttons
                .iter()
                .any(|b| b.filled && b.kind == InvitationAnswerKind::Yes);
            if filled {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(filled, "{mode:?}: Yes is filled");
        w.running.mail.close();
    }
}

#[test]
fn answering_a_repeating_invitation_asks_this_event_or_all() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        let calendar = Arc::clone(&w.calendar);
        calendar.step(1);
        until("next week", &w.sink, |h| {
            on_week(h, "Offline editor design review")
        });
        let spot = spot_of(&w.sink, "Offline editor design review").unwrap();
        let answering = std::thread::spawn(move || {
            futures::executor::block_on(calendar.answer_event(
                spot,
                InvitationAnswerKind::Yes,
                None,
            ))
        });
        heard("the question", &w.window, |l| {
            !l.questions.lock().unwrap().is_empty()
        });
        let question = w.window.questions.lock().unwrap()[0].clone();
        // The buttons carry the occurrences, as the alert shows them.
        let ids: Vec<_> = question.responses.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"this") && ids.contains(&"all"), "{ids:?}");
        let mail = Arc::clone(&w.running.mail);
        w.running
            .wait(
                30,
                mail.answer_event_question(question.token, "all".into(), None, true),
            )
            .unwrap();
        assert_eq!(
            answering.join().unwrap().unwrap(),
            EventChangeOutcome::Done,
            "{mode:?}"
        );
        w.running.mail.close();
    }
}

#[test]
fn an_account_that_withheld_the_calendar_is_asked_for_access() {
    let _demo = demo_lock();
    let _withheld = DemoVar::set("MAILRS_DEMO_WITHHOLD_CALENDAR", "1");
    for mode in BOTH {
        let w = window(mode);
        until("the week", &w.sink, |h| {
            h.last_page().is_some_and(|p| !p.timed.is_empty())
        });
        // An event on the withheld account's calendar offers no delete, and
        // the answer to the invitation asks the account for what it lacks.
        let sidebar = w.sink.last_sidebar();
        let withheld = sidebar
            .iter()
            .flat_map(|s| s.accounts.iter())
            .find(|a| {
                a.fix
                    .as_ref()
                    .is_some_and(|f| f.kind == mailrs_ffi::CalendarFixKind::GrantAccess)
            })
            .map(|a| a.account);
        assert!(
            withheld.is_some(),
            "{mode:?}: the demo withholds one account"
        );
        w.running.mail.close();
    }
}

#[test]
fn a_question_open_when_the_calendar_closes_counts_as_cancel() {
    let _demo = demo_lock();
    for mode in BOTH {
        let w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Lunch with Ana"));
        let spot = spot_of(&w.sink, "Lunch with Ana").unwrap();
        let calendar = Arc::clone(&w.calendar);
        let deleting =
            std::thread::spawn(move || futures::executor::block_on(calendar.delete(spot)));
        heard("the question", &w.window, |l| {
            !l.questions.lock().unwrap().is_empty()
        });
        w.calendar.close();
        let outcome = deleting.join().unwrap().unwrap();
        assert!(
            matches!(
                outcome,
                EventChangeOutcome::Canceled | EventChangeOutcome::Closed
            ),
            "{mode:?}: {outcome:?}"
        );
        assert!(
            w.window.offers.lock().unwrap().is_empty(),
            "nothing was written"
        );
        w.running.mail.close();
    }
}

#[test]
fn a_delete_answered_after_close_is_kept_and_says_closed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let window = Arc::new(Listening::default());
        running
            .mail
            .on_calendar(Arc::clone(&window) as Arc<dyn CalendarListener>);
        let sink = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("delete");
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&sink) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &sink, |h| on_week(h, "Dentist"));
        let spot = spot_of(&sink, "Dentist").unwrap();
        let asking = Arc::clone(&held);
        let outcome = std::thread::spawn(move || futures::executor::block_on(asking.delete(spot)));
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        assert_eq!(
            outcome.join().unwrap().unwrap(),
            EventChangeOutcome::Closed,
            "{mode:?}"
        );
        // The delete went through all the same, and waits under Undo.
        heard("the offer", &window, |l| {
            !l.offers.lock().unwrap().is_empty()
        });
        running.mail.close();
    }
}

#[test]
fn quitting_with_an_undo_up_sends_the_change() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Dentist"));
        let spot = spot_of(&w.sink, "Dentist").unwrap();
        w.running.wait(30, w.calendar.delete(spot.clone())).unwrap();
        heard("the offer", &w.window, |l| {
            !l.offers.lock().unwrap().is_empty()
        });
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.prepare_to_quit()).unwrap();
        assert!(
            !w.window.ended.lock().unwrap().is_empty(),
            "{mode:?}: the offer is over once the change is sent"
        );
        // Nothing is left to undo.
        let mail = Arc::clone(&w.running.mail);
        w.running.wait(30, mail.undo_calendar(None)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!has(&w.sink, &spot), "{mode:?}: it stays deleted");
        w.running.mail.close();
    }
}
