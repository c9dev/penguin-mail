//! Whether a page whose web process ended is drawn again.
//!
//! WebKit ends the process of an unseen window or pane to give its memory
//! back, and the person finds the open conversation as it was. A page that
//! brings the process down itself, with a broken image for one, would do so
//! in a loop.

use std::time::Duration;

/// How soon after a redraw a page that crashes again stays as it is.
const REDRAW_GAP: Duration = Duration::from_secs(5);

/// Whether to draw the page again. `parsed` says the page had loaded before
/// its process went, and `since` is how long ago the last redraw after a
/// crash was.
pub fn redraws(parsed: bool, since: Option<Duration>) -> bool {
    parsed && since.is_none_or(|since| since >= REDRAW_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_crashes_again_at_once_is_not_drawn_again() {
        assert!(redraws(true, None));
        assert!(!redraws(true, Some(Duration::ZERO)));
        assert!(redraws(true, Some(REDRAW_GAP)));
    }

    #[test]
    fn a_page_that_went_before_it_loaded_is_not_drawn_again() {
        assert!(!redraws(false, None));
    }
}
