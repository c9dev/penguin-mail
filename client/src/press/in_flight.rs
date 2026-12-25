//! Mail actions on their way to the server, as a window shows them.
//!
//! An action changes the store and then waits for the server, which can
//! take a while behind a sync pass or a slow connection. The window does
//! not wait with it. The rows the action takes out of the list leave at
//! once and stay out of every refresh until the action ends, and its
//! toast shows at once with an Undo that reverses that action and no
//! later one. Undo pressed while the action still runs, on the toast or
//! with the keyboard, waits for it. Quick actions of one kind share a
//! toast, "Moved 3 conversations to Trash", whose Undo takes all of them
//! back.
//!
//! This holds what is the same in every window: the GTK window and
//! the Mac app each keep their own toast widget and ask this what it says.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use mailrs_domain::{Target, ThreadSummary};
use mailrs_sync::{MailAction, Outcome, Recorded};

use super::aftermath::covers;
use super::undo::{Run, Undo};

/// How long an action's toast stays, in seconds.
pub const TOAST_SECONDS: u32 = 5;

/// The actions one toast speaks for.
pub struct Group {
    pub action: MailAction,
    /// The toast's own words, which stand alone; `None` when it is worded
    /// by count.
    pub message: Option<String>,
    pub runs: Rc<RefCell<Vec<Rc<Run>>>>,
}

impl Group {
    /// How many conversations or messages the toast counts.
    pub fn count(&self) -> usize {
        self.runs.borrow().iter().map(|run| run.count()).sum()
    }

    /// Whether `run` is one of the actions the toast speaks for.
    pub fn holds(&self, run: &Rc<Run>) -> bool {
        self.runs.borrow().iter().any(|held| Rc::ptr_eq(held, run))
    }
}

/// A running action's rows, held out of the list.
struct Held {
    id: u64,
    targets: Vec<Target>,
}

#[derive(Default)]
pub struct InFlight {
    next: Cell<u64>,
    leaving: RefCell<Vec<Held>>,
    shown: RefCell<Option<Group>>,
    /// The newest recorded action, which the keyboard's Undo reaches.
    newest: RefCell<Option<Rc<Run>>>,
}

/// One action's rows in [`InFlight`]'s list of held rows.
#[derive(Debug, Clone, Copy)]
pub struct Leaving(u64);

/// What an action's ending does to the toast that speaks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retitle {
    /// The toast stays as it is, or the action had none.
    Keep,
    /// The actions it speaks for changed nothing: the toast goes.
    Take,
    /// The toast counts `count` now, in the same action's words.
    Count { action: MailAction, count: usize },
}

/// What the end of one action comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub retitle: Retitle,
    /// Undo was pressed while it ran: reverse this record now.
    pub undo_now: Option<Recorded>,
}

/// What a press of a toast's Undo comes to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pressed {
    /// The records to reverse now, newest action first.
    pub now: Vec<Recorded>,
    /// None is ready yet, but one still runs and is reversed when it ends.
    pub later: bool,
}

impl InFlight {
    /// Holds `targets` out of the list until [`Self::arrived`].
    pub fn leave(&self, targets: &[Target]) -> Leaving {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.leaving.borrow_mut().push(Held {
            id,
            targets: targets.to_vec(),
        });
        Leaving(id)
    }

    /// The action ended: its rows list again where the store has them.
    pub fn arrived(&self, leaving: Leaving) {
        self.leaving
            .borrow_mut()
            .retain(|held| held.id != leaving.0);
    }

    /// Drops the rows running actions took out.
    pub fn keep_out(&self, rows: Vec<ThreadSummary>) -> Vec<ThreadSummary> {
        let leaving = self.leaving.borrow();
        if leaving.is_empty() {
            return rows;
        }
        rows.into_iter()
            .filter(|row| {
                !leaving
                    .iter()
                    .any(|held| held.targets.iter().any(|target| covers(target, row)))
            })
            .collect()
    }

    /// Leaves the keyboard's Undo to the top of the undo stack, after
    /// something other than the window's own buttons acted or undid.
    pub fn forget_newest(&self) {
        self.newest.replace(None);
    }

    /// Presses Undo on the newest action the person took, by when they
    /// took it and not by when it ended, so a slow account that finishes
    /// last does not come first.
    pub fn undo_newest(&self) -> Undo {
        self.newest
            .borrow()
            .as_ref()
            .map_or(Undo::Nothing, |run| run.undo())
    }

    /// Starts showing a recorded action for `count` rows: a toast of its
    /// own, or the one on screen counting it too. `message` words the toast
    /// in place of the count, and such a toast stands alone. Answers the
    /// run, and whether it joined the toast on screen.
    pub fn announce(
        &self,
        action: &MailAction,
        count: usize,
        message: Option<String>,
    ) -> (Rc<Run>, bool) {
        let run = Rc::new(Run::new(count));
        self.newest.replace(Some(Rc::clone(&run)));
        let joined = self.join(action, message.is_none(), &run);
        let (runs, joined) = match joined {
            Some(runs) => (runs, true),
            None => (Rc::new(RefCell::new(vec![Rc::clone(&run)])), false),
        };
        self.shown.replace(Some(Group {
            action: action.clone(),
            message,
            runs,
        }));
        (run, joined)
    }

    /// The actions the toast on screen speaks for, with `run` added, when
    /// `run` joins it: the same action, worded by count.
    fn join(
        &self,
        action: &MailAction,
        worded_by_count: bool,
        run: &Rc<Run>,
    ) -> Option<Rc<RefCell<Vec<Rc<Run>>>>> {
        let shown = self.shown.borrow();
        let on_screen = shown.as_ref()?;
        if !(worded_by_count && on_screen.message.is_none() && on_screen.action == *action) {
            return None;
        }
        on_screen.runs.borrow_mut().push(Rc::clone(run));
        Some(Rc::clone(&on_screen.runs))
    }

    /// What the toast on screen speaks for, if one is up.
    pub fn with_shown<T>(&self, read: impl FnOnce(&Group) -> T) -> Option<T> {
        self.shown.borrow().as_ref().map(read)
    }

    /// Takes the toast on screen down, if any, and answers what it spoke
    /// for.
    pub fn take_down(&self) -> Option<Group> {
        self.shown.borrow_mut().take()
    }

    /// The action behind `run` ended with `outcome`: what its toast does,
    /// and whether Undo was pressed while it ran.
    pub fn ran(&self, run: &Rc<Run>, outcome: &Outcome) -> Ran {
        let undo_now = run.finish(outcome.recorded);
        let was = run.changed(outcome.done.len());
        let retitle = {
            let shown = self.shown.borrow();
            shown
                .as_ref()
                .filter(|group| group.holds(run))
                .map(|group| (group.count(), group.action.clone(), group.message.is_none()))
        };
        let retitle = match retitle {
            Some((0, ..)) => Retitle::Take,
            Some((count, action, true)) if count != was => Retitle::Count { action, count },
            _ => Retitle::Keep,
        };
        Ran { retitle, undo_now }
    }
}

/// A press of Undo on a toast that speaks for `runs`: each action it
/// speaks for, newest first. One still running is undone when it ends.
pub fn press_undo(runs: &[Rc<Run>]) -> Pressed {
    let pressed: Vec<Undo> = runs.iter().rev().map(|run| run.undo()).collect();
    let now: Vec<Recorded> = pressed
        .iter()
        .filter_map(|p| match p {
            Undo::Now(recorded) => Some(*recorded),
            _ => None,
        })
        .collect();
    let later = now.is_empty() && pressed.contains(&Undo::Later);
    Pressed { now, later }
}

#[cfg(test)]
mod tests {
    use mailrs_sync::TriageAction;

    use super::*;

    fn record() -> Recorded {
        Recorded::for_tests(7)
    }

    fn archive() -> MailAction {
        MailAction::Triage(TriageAction::Archive)
    }

    #[test]
    fn the_keyboard_undoes_the_newest_action_though_an_older_one_ended_last() {
        let in_flight = InFlight::default();
        let (slow, _) = in_flight.announce(&archive(), 1, None);
        let (fast, _) = in_flight.announce(&archive(), 1, None);
        let newest = Recorded::for_tests(2);
        fast.finish(Some(newest));
        slow.finish(Some(Recorded::for_tests(1)));
        assert_eq!(in_flight.undo_newest(), Undo::Now(newest));
        assert_eq!(
            in_flight.undo_newest(),
            Undo::Nothing,
            "then the undo stack answers"
        );
    }

    #[test]
    fn after_the_assistant_acts_the_keyboard_leaves_an_older_action_alone() {
        let in_flight = InFlight::default();
        let (run, _) = in_flight.announce(&archive(), 1, None);
        run.finish(Some(record()));
        in_flight.forget_newest();
        assert_eq!(in_flight.undo_newest(), Undo::Nothing);
    }

    #[test]
    fn rows_stay_out_until_their_action_arrives() {
        let in_flight = InFlight::default();
        let row = |id: &str| ThreadSummary {
            account_id: 1,
            id: id.into(),
            ..Default::default()
        };
        let leaving = in_flight.leave(&[Target::thread(1, "t1")]);
        let kept = in_flight.keep_out(vec![row("t1"), row("t2")]);
        assert_eq!(
            kept.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["t2"]
        );
        in_flight.arrived(leaving);
        assert_eq!(in_flight.keep_out(vec![row("t1")]).len(), 1);
    }

    #[test]
    fn two_quick_actions_of_one_kind_share_a_toast_and_its_undo() {
        let in_flight = InFlight::default();
        let (first, joined) = in_flight.announce(&archive(), 2, None);
        assert!(!joined);
        let (second, joined) = in_flight.announce(&archive(), 1, None);
        assert!(joined, "the same action, worded by count, joins");
        assert_eq!(in_flight.with_shown(Group::count), Some(3));
        first.finish(Some(Recorded::for_tests(1)));
        second.finish(Some(Recorded::for_tests(2)));
        let runs = in_flight.with_shown(|g| g.runs.borrow().clone()).unwrap();
        let pressed = press_undo(&runs);
        assert_eq!(
            pressed.now,
            [Recorded::for_tests(2), Recorded::for_tests(1)],
            "newest first"
        );
    }

    #[test]
    fn another_action_or_its_own_words_start_a_toast_of_their_own() {
        let in_flight = InFlight::default();
        in_flight.announce(&archive(), 1, None);
        let trash = MailAction::Triage(TriageAction::Trash);
        let (_, joined) = in_flight.announce(&trash, 1, None);
        assert!(!joined, "another action");
        let (_, joined) = in_flight.announce(&trash, 1, Some("Snoozed".into()));
        assert!(!joined, "words of its own stand alone");
        let (_, joined) = in_flight.announce(&trash, 1, None);
        assert!(!joined, "and nothing joins a toast that stands alone");
    }

    #[test]
    fn an_ending_recounts_the_toast_or_takes_it_down() {
        let in_flight = InFlight::default();
        let (run, _) = in_flight.announce(&archive(), 3, None);
        let outcome = Outcome {
            recorded: Some(record()),
            ..Outcome::default()
        };
        let ran = in_flight.ran(&run, &outcome);
        assert_eq!(ran.retitle, Retitle::Take, "none changed: no toast");
        assert_eq!(ran.undo_now, None);
    }

    #[test]
    fn undo_pressed_while_the_action_runs_waits_for_it() {
        let in_flight = InFlight::default();
        let (run, _) = in_flight.announce(&archive(), 1, None);
        let runs = in_flight.with_shown(|g| g.runs.borrow().clone()).unwrap();
        assert_eq!(
            press_undo(&runs),
            Pressed {
                now: vec![],
                later: true
            }
        );
        let outcome = Outcome {
            recorded: Some(record()),
            ..Outcome::default()
        };
        assert_eq!(
            in_flight.ran(&run, &outcome).undo_now,
            Some(record()),
            "undone as it ends"
        );
    }
}
