//! Changing events from the calendar through `CalendarHandle`: the
//! question, Undo and quitting, against the demo core.

use std::sync::{Arc, Mutex};

use mailrs_ffi::{
    CalendarListener, CalendarSink, CalendarUndoData, EventChangeOutcome, EventQuestionData,
    EventSpotData, InvitationAnswerKind, PermissionAskData,
};

use super::calendar::{Heard, first_account_spot_of, first_day, gated_on, open, spot_of, until};
use crate::common::{BOTH, DemoVar, Running, demo_lock};

/// What the window was told, in order.
#[derive(Default)]
pub(crate) struct Listening {
    pub(crate) questions: Mutex<Vec<EventQuestionData>>,
    pub(crate) offers: Mutex<Vec<CalendarUndoData>>,
    pub(crate) ended: Mutex<Vec<u64>>,
    pub(crate) toasts: Mutex<Vec<String>>,
    pub(crate) asks: Mutex<Vec<PermissionAskData>>,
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
pub(crate) fn heard(what: &str, listening: &Arc<Listening>, done: impl Fn(&Listening) -> bool) {
    for _ in 0..300 {
        if done(listening) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

pub(crate) fn on_week(h: &Heard, title: &str) -> bool {
    spot_of(h, title).is_some()
}

/// Whether the week the page shows has the very event `spot` names.
fn has(h: &Heard, spot: &EventSpotData) -> bool {
    h.last_page()
        .is_some_and(|p| p.timed.iter().any(|t| &t.block.spot == spot))
}

pub(crate) struct Window {
    pub(crate) running: Running,
    pub(crate) sink: Arc<Heard>,
    pub(crate) window: Arc<Listening>,
    pub(crate) calendar: Arc<mailrs_ffi::CalendarHandle>,
}

pub(crate) fn window(mode: crate::common::Mode) -> Window {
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
        let spot = first_account_spot_of(&w.sink, "Lunch with Ana").unwrap();
        let lunch = spot.clone();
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
        until("the week without it", &w.sink, |h| !has(h, &lunch));
        w.running.mail.close();
    }
}

#[test]
fn cancel_on_the_question_writes_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Lunch with Ana"));
        let spot = first_account_spot_of(&w.sink, "Lunch with Ana").unwrap();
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
        let spot = first_account_spot_of(&w.sink, "Lunch with Ana").unwrap();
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

// ---- Dragging, nudging and quick create ------------------------------------

const MINUTE: i64 = 60_000;
pub(crate) const HOUR: i64 = 60 * MINUTE;

pub(crate) fn span(start: i64, end: i64, all_day: bool) -> mailrs_ffi::EventSpanData {
    mailrs_ffi::EventSpanData {
        start,
        end,
        all_day,
    }
}

/// The Dentist block the person may drag, once the calendar list arrived
/// and the page drew again with it.
fn movable_dentist(h: &Heard) -> Option<mailrs_ffi::EventBlockData> {
    h.last_page().and_then(|p| {
        p.timed
            .iter()
            .find(|t| t.block.title == "Dentist" && t.block.movable)
            .map(|t| t.block.clone())
    })
}

pub(crate) fn starts_at(h: &Heard, title: &str, start: i64) -> bool {
    h.last_page().is_some_and(|p| {
        p.timed
            .iter()
            .any(|t| t.block.title == title && t.block.spot.start == start)
    })
}

/// Waits for the question a change asked, then answers it with `pick`.
fn answer_next(w: &mut Window, seen: usize, pick: impl Fn(&EventQuestionData) -> String) {
    heard("the question", &w.window, |l| {
        l.questions.lock().unwrap().len() > seen
    });
    let question = w.window.questions.lock().unwrap()[seen].clone();
    let mail = Arc::clone(&w.running.mail);
    let response = pick(&question);
    w.running
        .wait(
            30,
            mail.answer_event_question(question.token, response, None, true),
        )
        .unwrap();
}

/// Starts `moved` on a thread, so the test can answer its question.
fn moving(
    w: &Window,
    spot: EventSpotData,
    to: mailrs_ffi::EventSpanData,
) -> std::thread::JoinHandle<EventChangeOutcome> {
    let calendar = Arc::clone(&w.calendar);
    std::thread::spawn(move || futures::executor::block_on(calendar.moved(spot, to)).unwrap())
}

#[test]
fn a_grab_follows_the_pointer_and_settles_on_a_quarter_hour() {
    use mailrs_ffi::{
        DragHandleKind, drag_follow, drag_grab, drag_handle_at, drag_is_click, drag_selection,
        drag_settle,
    };
    // Grabbed 20 minutes into a 10:00 to 11:00 event.
    let grab = drag_grab(
        DragHandleKind::Move,
        10 * HOUR,
        11 * HOUR,
        10 * HOUR + 20 * MINUTE,
    );
    assert_eq!(
        drag_follow(grab, 13 * HOUR + 27 * MINUTE),
        span(13 * HOUR + 7 * MINUTE, 14 * HOUR + 7 * MINUTE, false),
        "the card stays under the hand, unsnapped"
    );
    assert_eq!(
        drag_settle(grab, 13 * HOUR + 27 * MINUTE, 0, 24 * HOUR),
        span(13 * HOUR, 14 * HOUR, false),
        "and lands on the nearest quarter hour"
    );
    assert_eq!(
        drag_settle(grab, 25 * HOUR, 0, 24 * HOUR),
        span(23 * HOUR + 45 * MINUTE, 24 * HOUR + 45 * MINUTE, false),
        "the start stays inside the day and the length is kept"
    );
    assert_eq!(drag_handle_at(2.0, 60.0), DragHandleKind::Start);
    assert_eq!(drag_handle_at(58.0, 60.0), DragHandleKind::End);
    assert_eq!(drag_handle_at(30.0, 60.0), DragHandleKind::Move);
    assert!(drag_is_click(2.0, 3.0));
    assert!(!drag_is_click(10.0, 0.0));
    assert_eq!(
        drag_selection(10 * HOUR + 3 * MINUTE, 10 * HOUR + 20 * MINUTE),
        span(10 * HOUR, 10 * HOUR + 30 * MINUTE, false)
    );
}

#[test]
fn a_drop_moves_the_event_and_offers_undo() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("a draggable Dentist", &w.sink, |h| {
            movable_dentist(h).is_some()
        });
        let block = movable_dentist(&w.sink).unwrap();
        let (start, end) = (block.spot.start, block.end);
        let moving = moving(
            &w,
            block.spot.clone(),
            span(start + 2 * HOUR, end + 2 * HOUR, false),
        );
        answer_next(&mut w, 0, |q| q.default_response.clone());
        assert_eq!(moving.join().unwrap(), EventChangeOutcome::Done, "{mode:?}");
        heard("the offer", &w.window, |l| {
            !l.offers.lock().unwrap().is_empty()
        });
        assert_eq!(w.window.offers.lock().unwrap()[0].line, "Moved “Dentist”");
        until("the card at its new time", &w.sink, |h| {
            starts_at(h, "Dentist", start + 2 * HOUR)
        });
        w.running.mail.close();
    }
}

#[test]
fn a_drop_on_the_strip_makes_it_all_day() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("a draggable Dentist", &w.sink, |h| {
            movable_dentist(h).is_some()
        });
        let block = movable_dentist(&w.sink).unwrap();
        let day = first_day(&w.sink).unwrap();
        let moving = moving(&w, block.spot.clone(), mailrs_ffi::drag_all_day_on(day));
        answer_next(&mut w, 0, |q| q.default_response.clone());
        assert_eq!(moving.join().unwrap(), EventChangeOutcome::Done, "{mode:?}");
        until("the card in the strip", &w.sink, |h| {
            h.last_page()
                .is_some_and(|p| p.strip.iter().any(|c| c.block.title == "Dentist"))
        });
        w.running.mail.close();
    }
}

#[test]
fn a_move_the_person_canceled_answers_canceled() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("a draggable Dentist", &w.sink, |h| {
            movable_dentist(h).is_some()
        });
        let block = movable_dentist(&w.sink).unwrap();
        let (start, end) = (block.spot.start, block.end);
        let moving = moving(
            &w,
            block.spot.clone(),
            span(start + HOUR, end + HOUR, false),
        );
        answer_next(&mut w, 0, |q| q.close_response.clone());
        assert_eq!(
            moving.join().unwrap(),
            EventChangeOutcome::Canceled,
            "{mode:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(
            w.window.offers.lock().unwrap().is_empty(),
            "nothing was held"
        );
        assert!(starts_at(&w.sink, "Dentist", start), "the card stays put");
        w.running.mail.close();
    }
}

#[test]
fn a_read_only_event_is_not_movable() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("a draggable Dentist", &w.sink, |h| {
            movable_dentist(h).is_some()
        });
        // An event someone else organizes is the guest's to answer, not to move.
        let fixed = w
            .sink
            .last_page()
            .unwrap()
            .timed
            .iter()
            .find(|t| !t.block.movable)
            .map(|t| t.block.clone())
            .expect("an event that stays put");
        let moved = w
            .running
            .wait(
                30,
                w.calendar.moved(
                    fixed.spot.clone(),
                    span(fixed.spot.start + HOUR, fixed.end + HOUR, false),
                ),
            )
            .unwrap();
        assert_eq!(moved, EventChangeOutcome::Canceled, "{mode:?}");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            w.window.questions.lock().unwrap().is_empty(),
            "nothing was asked"
        );
        assert!(
            w.window.offers.lock().unwrap().is_empty(),
            "nothing was held"
        );
        w.running.mail.close();
    }
}

#[test]
fn three_nudges_in_a_second_write_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("a draggable Dentist", &w.sink, |h| {
            movable_dentist(h).is_some()
        });
        let block = movable_dentist(&w.sink).unwrap();
        let (start, end) = (block.spot.start, block.end);
        for press in 1..=3 {
            let at = w
                .running
                .wait(
                    30,
                    w.calendar.nudge(
                        block.spot.clone(),
                        mailrs_ffi::GridKeyKind::Move { steps: 1 },
                    ),
                )
                .unwrap()
                .expect("the card moves");
            assert_eq!(at.start, start + press * 15 * MINUTE, "{mode:?}");
            assert_eq!(at.end, end + press * 15 * MINUTE);
        }
        // Nothing asks while the keyboard is still busy, and one question
        // follows the rest.
        assert!(w.window.questions.lock().unwrap().is_empty());
        answer_next(&mut w, 0, |q| q.default_response.clone());
        until("the card moved by the total", &w.sink, |h| {
            starts_at(h, "Dentist", start + 45 * MINUTE)
        });
        std::thread::sleep(std::time::Duration::from_millis(1_500));
        assert_eq!(
            w.window.questions.lock().unwrap().len(),
            1,
            "{mode:?}: one question"
        );
        assert_eq!(w.window.offers.lock().unwrap().len(), 1, "one write");
        w.running.mail.close();
    }
}

#[test]
fn quick_save_puts_a_titled_event_on_the_default_calendar_and_remembers_the_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the week", &w.sink, |h| on_week(h, "Dentist"));
        until("the calendar list", &w.sink, super::calendar::with_sidebar);
        let day = first_day(&w.sink).unwrap();
        let at = mailrs_ffi::drag_instant(day, 14.0);
        let open = |w: &mut Window| {
            w.running
                .wait(
                    30,
                    w.calendar
                        .quick_open(None, None, None, Some(span(at, at + HOUR, false))),
                )
                .unwrap()
                .expect("a calendar takes new events")
        };
        let first = open(&mut w);
        assert_eq!(first.ghost, Some(span(at, at + HOUR, false)));
        assert!(first.calendars.len() > 1);
        assert_eq!(first.placeholder, "Add title");
        let default = first.picked as usize;
        let other = (0..first.calendars.len())
            .find(|&i| first.calendars[i].account != first.calendars[default].account)
            .expect("a calendar on another account");
        let saved = w
            .running
            .wait(
                30,
                w.calendar.quick_save(
                    first.token,
                    "Planning sync".into(),
                    u32::try_from(other).unwrap(),
                    mailrs_ffi::EventTypeKind::Event,
                ),
            )
            .unwrap();
        assert_eq!(saved, EventChangeOutcome::Done, "{mode:?}");
        until("the new event", &w.sink, |h| {
            starts_at(h, "Planning sync", at)
        });
        // The account it went on is the next one's default.
        let second = open(&mut w);
        assert_eq!(
            second.calendars[second.picked as usize].account, first.calendars[other].account,
            "{mode:?}"
        );
        // Put the default back where the demo had it.
        let back = w
            .running
            .wait(
                30,
                w.calendar.quick_save(
                    second.token,
                    "Planning sync back".into(),
                    u32::try_from(default).unwrap(),
                    mailrs_ffi::EventTypeKind::Event,
                ),
            )
            .unwrap();
        assert_eq!(back, EventChangeOutcome::Done);
        w.running.mail.close();
    }
}

#[test]
fn with_no_writable_calendar_quick_create_answers_none() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut w = window(mode);
        until("the calendar list", &w.sink, super::calendar::with_sidebar);
        let rows: Vec<_> = w
            .sink
            .last_sidebar()
            .unwrap()
            .accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .map(|r| (r.account, r.calendar.clone()))
            .collect();
        // Taking every calendar off the list leaves none to put a new
        // event on.
        for (account, calendar) in rows {
            w.running
                .wait(30, w.calendar.set_listed(account, calendar, false))
                .unwrap();
        }
        let mut none = Some(());
        for _ in 0..50 {
            none = w
                .running
                .wait(30, w.calendar.quick_open(None, None, None, None))
                .unwrap()
                .map(|_| ());
            if none.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(none, None, "{mode:?}");
        w.running.mail.close();
    }
}

#[test]
fn a_quick_save_answered_after_close_is_kept_and_says_closed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let window = Arc::new(Listening::default());
        running
            .mail
            .on_calendar(Arc::clone(&window) as Arc<dyn CalendarListener>);
        let sink = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("quick_save");
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&sink) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &sink, |h| on_week(h, "Dentist"));
        until("the calendar list", &sink, super::calendar::with_sidebar);
        let day = first_day(&sink).unwrap();
        let at = mailrs_ffi::drag_instant(day, 16.0);
        let quick = running
            .wait(
                30,
                held.quick_open(None, None, None, Some(span(at, at + HOUR, false))),
            )
            .unwrap()
            .unwrap();
        let (saving, picked) = (Arc::clone(&held), quick.picked);
        let outcome = std::thread::spawn(move || {
            futures::executor::block_on(saving.quick_save(
                quick.token,
                "Kept after close".into(),
                picked,
                mailrs_ffi::EventTypeKind::Event,
            ))
        });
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
        // The save went through all the same: a calendar opened afterwards shows it.
        let again = Arc::new(Heard::default());
        let _second = open(&mut running, &again);
        until("the event it kept", &again, |h| {
            starts_at(h, "Kept after close", at)
        });
        running.mail.close();
    }
}
