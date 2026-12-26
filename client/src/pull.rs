//! Pull to check for mail: a slow touchpad pull past the top of the message
//! list runs Check for Mail. The rule lives here; each frontend hands it the
//! scrolling and draws how far the pull has come.
use std::time::{Duration, Instant};

use mailrs_domain::translate::gettext;

/// How far a pull travels, in logical pixels.
const DISTANCE: f64 = 140.0;
/// How long it takes at least, so a quick flick to the top checks nothing.
const MIN_PULL_TIME: Duration = Duration::from_millis(350);

/// One gesture over the list, from the fingers' first touch to the last.
#[derive(Debug, Default)]
pub struct Pull {
    active: bool,
    distance: f64,
    since: Option<Instant>,
    fired: bool,
}

impl Pull {
    /// The fingers went down.
    pub fn begin(&mut self) {
        *self = Self {
            active: true,
            ..Self::default()
        };
    }

    /// The fingers moved by `dx` and `dy` pixels, up being negative, with
    /// the list at its top or not. True once per gesture, when the pull is
    /// far and slow enough to check for mail.
    pub fn scroll(&mut self, at_top: bool, dx: f64, dy: f64, now: Instant) -> bool {
        if !self.active || self.fired {
            return false;
        }
        if !at_top || !dx.is_finite() || !dy.is_finite() || dy >= 0.0 || dx.abs() > dy.abs() {
            self.distance = 0.0;
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        self.distance = (self.distance - dy).min(DISTANCE);
        self.fired = self.distance >= DISTANCE && now.duration_since(since) >= MIN_PULL_TIME;
        self.fired
    }

    /// The fingers lifted, or the list went away.
    pub fn end(&mut self) {
        *self = Self::default();
    }

    /// How much of the way the pull has come, none to 1. The indicator
    /// shows while it is above none.
    pub fn fraction(&self) -> f64 {
        self.distance / DISTANCE
    }

    /// What the indicator says.
    pub fn words(&self) -> String {
        if self.fired {
            gettext("Checking for mail")
        } else {
            gettext("Pull to check for mail")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pull_needs_both_distance_and_time_and_fires_once() {
        let mut pull = Pull::default();
        let start = Instant::now();
        assert!(!pull.scroll(true, 0.0, -500.0, start));
        pull.begin();
        assert!(!pull.scroll(true, 0.0, -70.0, start));
        assert!(!pull.scroll(true, 0.0, -69.0, start + MIN_PULL_TIME));
        assert_eq!(pull.words(), "Pull to check for mail");
        assert!(pull.scroll(true, 0.0, -1.0, start + MIN_PULL_TIME));
        assert_eq!((pull.fraction(), pull.words().as_str()), (1.0, "Checking for mail"));
        assert!(!pull.scroll(true, 0.0, -500.0, start + MIN_PULL_TIME));
    }

    #[test]
    fn a_fast_flick_never_checks_even_when_it_travels_far() {
        let mut pull = Pull::default();
        let start = Instant::now();
        pull.begin();
        assert!(!pull.scroll(true, 0.0, -400.0, start));
        assert!(!pull.scroll(true, 0.0, -400.0, start + Duration::from_millis(100)));
        pull = Pull::default();
        assert!(!pull.scroll(true, 0.0, -400.0, start + Duration::from_secs(1)));
    }

    #[test]
    fn scrolling_to_the_top_does_not_count_toward_the_pull_time() {
        let mut pull = Pull::default();
        let start = Instant::now();
        pull.begin();
        assert!(!pull.scroll(false, 0.0, -500.0, start));
        let top = start + Duration::from_secs(2);
        assert!(!pull.scroll(true, 0.0, -500.0, top));
        assert!(!pull.scroll(true, 0.0, -10.0, top + Duration::from_millis(100)));
        assert!(pull.scroll(true, 0.0, -10.0, top + MIN_PULL_TIME));
    }

    #[test]
    fn changing_direction_or_leaving_the_top_resets_distance_and_time() {
        let start = Instant::now();
        for (at_top, dx, dy) in [
            (true, 80.0, -20.0),
            (true, 0.0, 1.0),
            (false, 0.0, -5.0),
            (true, f64::NAN, -5.0),
        ] {
            let mut pull = Pull::default();
            pull.begin();
            assert!(!pull.scroll(true, 0.0, -100.0, start));
            assert!(!pull.scroll(at_top, dx, dy, start + MIN_PULL_TIME));
            assert_eq!(pull.distance, 0.0);
            assert!(pull.since.is_none());
            assert!(!pull.scroll(true, 0.0, -500.0, start + MIN_PULL_TIME));
        }
    }
    #[test]
    fn lifting_the_fingers_takes_the_indicator_down() {
        let mut pull = Pull::default();
        pull.begin();
        pull.scroll(true, 0.0, -70.0, Instant::now());
        assert_eq!(pull.fraction(), 0.5);
        pull.end();
        assert_eq!(pull.fraction(), 0.0);
        assert!(!pull.scroll(true, 0.0, -70.0, Instant::now()));
        assert_eq!(pull.fraction(), 0.0, "a new pull needs a new touch");
    }
}
