//! One recorded mail action as its Undo sees it, from the moment it
//! starts.
//!
//! The action runs while its toast already offers Undo, so Undo can come
//! before the action has a place on the undo stack. [`Run`] answers what
//! a press of Undo does then: reverse the record now, wait for the action
//! to end, or nothing, since the action failed, recorded nothing or was
//! undone already. The GTK window and `ffi` keep one per action.

use std::cell::Cell;

use mailrs_sync::Recorded;

/// One recorded action, from the moment it starts.
pub struct Run {
    state: Cell<State>,
    /// Undo was pressed before the action ended.
    undo_wanted: Cell<bool>,
    /// The conversations or messages it was asked to change, then the
    /// ones it changed once it ends.
    count: Cell<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    /// On the undo stack, under this record.
    Recorded(Recorded),
    /// Failed, recorded nothing, or undone already.
    Gone,
}

/// What a press of Undo does to one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undo {
    /// Reverse this record now.
    Now(Recorded),
    /// The action still runs; it is reversed when it ends.
    Later,
    Nothing,
}

impl Run {
    /// An action asked to change `count` conversations or messages.
    pub fn new(count: usize) -> Run {
        Run {
            state: Cell::new(State::Running),
            undo_wanted: Cell::new(false),
            count: Cell::new(count),
        }
    }

    pub fn running(&self) -> bool {
        self.state.get() == State::Running
    }

    /// How many conversations or messages it was asked to change, or once
    /// it ended, changed.
    pub fn count(&self) -> usize {
        self.count.get()
    }

    /// Sets how many it changed, and answers the count it had before.
    pub fn changed(&self, count: usize) -> usize {
        self.count.replace(count)
    }

    /// The action ended. Answers the record to undo now when Undo was
    /// pressed while it ran.
    pub fn finish(&self, recorded: Option<Recorded>) -> Option<Recorded> {
        if self.undo_wanted.get() {
            self.state.set(State::Gone);
            return recorded;
        }
        self.state
            .set(recorded.map_or(State::Gone, State::Recorded));
        None
    }

    pub fn undo(&self) -> Undo {
        match self.state.get() {
            State::Running => {
                self.undo_wanted.set(true);
                Undo::Later
            }
            State::Recorded(recorded) => {
                self.state.set(State::Gone);
                Undo::Now(recorded)
            }
            State::Gone => Undo::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_pressed_while_the_action_runs_waits_for_it() {
        let run = Run::new(1);
        assert_eq!(run.undo(), Undo::Later, "nothing to undo yet");
        let recorded = record();
        assert_eq!(
            run.finish(Some(recorded)),
            Some(recorded),
            "undone once it ends"
        );
        assert_eq!(run.undo(), Undo::Nothing, "and only once");
    }

    #[test]
    fn undo_after_the_action_ended_takes_its_own_record() {
        let run = Run::new(1);
        let recorded = record();
        assert_eq!(run.finish(Some(recorded)), None);
        assert_eq!(run.undo(), Undo::Now(recorded));
        assert_eq!(run.undo(), Undo::Nothing);
    }

    #[test]
    fn a_failed_action_leaves_nothing_to_undo() {
        let run = Run::new(1);
        assert_eq!(run.finish(None), None);
        assert_eq!(run.undo(), Undo::Nothing);
    }

    fn record() -> Recorded {
        Recorded::for_tests(7)
    }
}
