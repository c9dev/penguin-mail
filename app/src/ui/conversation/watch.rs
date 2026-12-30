//! Notices a page that has stopped answering.
//!
//! Mail can carry styles that keep the page's process busy for minutes. The
//! view asks the page for its height whenever something new is laid out, and
//! a page that runs out of [`Patience`] is ended and drawn simpler.

use std::time::Duration;

/// How often the view looks whether the answer came.
pub(crate) const TICK: Duration = Duration::from_millis(500);

/// The ticks a page on screen may still take to answer.
///
/// A tick that comes late counts for nothing: this process was busy then, or
/// the whole computer was, and the page may well have answered.
pub(crate) struct Patience(u32);

impl Patience {
    /// Five seconds for a process that has `finished` a page before. A new
    /// one gets fifteen: the first on a computer looks for GStreamer's
    /// plugins before it draws, which takes seconds and is not the mail's
    /// doing. Newsletters answered in 2.5 s on a fifth of one core.
    pub(crate) fn with(finished: bool) -> Patience {
        Patience(if finished { 10 } else { 30 })
    }

    /// Takes a tick that came `after` the one before, and says whether that
    /// was the last the page gets.
    pub(crate) fn is_over(&mut self, after: Duration) -> bool {
        self.0 -= u32::from(after < TICK + TICK / 5).min(self.0);
        self.0 == 0
    }
}

/// The question. Only a finished layout knows the answer.
pub(super) const QUESTION: &str = "String(document.documentElement.offsetHeight)";

/// The question a page has yet to answer, and the `T` it was drawn from.
/// One is out at a time: a page answers in order, so the first still says
/// whether it is stuck and on what.
pub(super) struct Watch<T> {
    out: Option<(u64, T)>,
    again: bool,
    asked: u64,
}

impl<T> Default for Watch<T> {
    fn default() -> Watch<T> {
        Watch {
            out: None,
            again: false,
            asked: 0,
        }
    }
}

impl<T> Watch<T> {
    /// The number of the question to put to the page drawn from `of`. With
    /// one still out there is none, and [`Self::answered`] says to ask then.
    pub(super) fn ask(&mut self, of: T) -> Option<u64> {
        if self.out.is_some() {
            self.again = true;
            return None;
        }
        self.asked += 1;
        self.out = Some((self.asked, of));
        Some(self.asked)
    }

    /// The page answered question `number`. Whether something was laid out
    /// since, which is worth another question.
    pub(super) fn answered(&mut self, number: u64) -> bool {
        self.late(number).is_some() && std::mem::take(&mut self.again)
    }

    /// Whether question `number` is still out.
    pub(super) fn waits(&self, number: u64) -> bool {
        self.out.as_ref().is_some_and(|(out, _)| *out == number)
    }

    /// Gives up on question `number`, if it is still out, and says what the
    /// page was drawn from.
    pub(super) fn late(&mut self, number: u64) -> Option<T> {
        self.out
            .take_if(|(out, _)| *out == number)
            .map(|(_, of)| of)
    }

    /// The page's process is gone, and what it was asked with it.
    pub(super) fn forget(&mut self) {
        self.out = None;
        self.again = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{Patience, TICK, Watch};

    #[test]
    fn only_ticks_on_time_wear_patience_out() {
        let mut patience = Patience::with(true);
        for _ in 0..9 {
            assert!(!patience.is_over(TICK));
            assert!(!patience.is_over(TICK * 2));
        }
        assert!(patience.is_over(TICK));
    }

    #[test]
    fn an_answer_ends_the_question() {
        let mut watch = Watch::default();
        let first = watch.ask("a").expect("nothing is out");
        assert!(watch.waits(first));
        assert!(!watch.answered(first));
        assert_eq!(watch.late(first), None);
    }

    /// Another conversation opened while the page is stuck is not what the
    /// page is stuck on.
    #[test]
    fn a_late_answer_blames_what_was_on_the_page_when_it_was_asked() {
        let mut watch = Watch::default();
        let first = watch.ask("hostile").expect("nothing is out");
        assert_eq!(watch.ask("innocent"), None);
        assert_eq!(watch.late(first), Some("hostile"));
    }

    #[test]
    fn what_was_laid_out_meanwhile_is_asked_about_next() {
        let mut watch = Watch::default();
        let first = watch.ask("a").expect("nothing is out");
        watch.ask("b");
        assert!(watch.answered(first));
        let second = watch.ask("b").expect("the first was answered");
        assert!(!watch.answered(first), "an old answer says nothing");
        assert_eq!(watch.late(second), Some("b"));
    }

    #[test]
    fn a_page_that_is_gone_is_asked_nothing_more() {
        let mut watch = Watch::default();
        let first = watch.ask("a").expect("nothing is out");
        watch.ask("b");
        watch.forget();
        assert!(!watch.answered(first));
        assert_eq!(watch.late(first), None);
    }
}
