//! When the seasonal art moves and for how long. The front ends keep the
//! clock; the lengths and the rules are here.

use super::anim::Ease;

/// How long the confetti runs: its longest delay and its duration.
pub const BURST_SECONDS: f64 = 2.2;
/// The scene fades in over this long, as the mockup's `.scene-wrap`.
const FADE_SECONDS: f64 = 0.4;
/// How long the art plays after it comes into view. Then the last frame
/// stays, so an idle window costs no frames.
pub const SETTLE_SECONDS: f64 = 8.0;

/// Whether decorations move: the person's Moving Decorations switch is on
/// and the system does not ask for less motion.
pub fn moves(motion: bool, less_motion: bool) -> bool {
    motion && !less_motion
}

/// Whether the art has played long enough to stop. A burst of confetti
/// finishes first.
pub fn settled(elapsed: f64, burst_on: bool) -> bool {
    elapsed >= SETTLE_SECONDS && !burst_on
}

/// Whether a burst that began `since` seconds ago still shows.
pub fn bursting(since: f64) -> bool {
    since < BURST_SECONDS
}

/// How far the scene has faded in after `elapsed` seconds.
pub fn fade(elapsed: f64) -> f64 {
    Ease::Bezier(0.0, 0.0, 0.58, 1.0).at((elapsed / FADE_SECONDS).min(1.0))
}

/// Whether a list that now shows `empty` rows earns a burst: the inbox has
/// just emptied, which each refresh of one already empty is not.
pub fn inbox_emptied(was_empty: bool, empty: bool, inbox: bool) -> bool {
    inbox && empty && !was_empty
}

/// The penguin on the edge of the Next event card, in pixels.
pub mod corner {
    use super::Ease;

    /// The mark's width.
    pub const WIDTH: i32 = 54;
    /// The mark's own picture leaves a little clear room under its feet;
    /// this lowers it so they rest on the card's edge.
    pub const LOWER: i32 = 6;
    /// The shortest sidebar that has room for the row beside the card.
    pub const TALL_ENOUGH: i32 = 520;
    /// How far it starts below its place.
    const SINK: f64 = 26.0;
    const HOP_MS: f64 = 1100.0;
    const WAIT_MS: f64 = 300.0;
    /// How long the hop takes, with the wait before it.
    pub const TOTAL_MS: f64 = WAIT_MS + HOP_MS;

    /// How far below its place the penguin stands, `progress` of the way
    /// through [`TOTAL_MS`].
    pub fn sunk(progress: f64) -> f64 {
        let t = ((progress * TOTAL_MS - WAIT_MS) / HOP_MS).clamp(0.0, 1.0);
        SINK * (1.0 - Ease::Bezier(0.34, 1.56, 0.64, 1.0).at(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_art_plays_for_its_time_and_then_stands_still() {
        assert!(!settled(0.0, false));
        assert!(!settled(SETTLE_SECONDS - 0.1, false));
        assert!(settled(SETTLE_SECONDS, false));
        assert!(settled(SETTLE_SECONDS + 30.0, false));
    }

    #[test]
    fn a_burst_of_confetti_plays_out_before_the_art_settles() {
        assert!(!settled(SETTLE_SECONDS + 1.0, true));
        assert!(settled(SETTLE_SECONDS + 1.0, false));
    }

    #[test]
    fn a_system_that_asks_for_less_motion_keeps_everything_still() {
        assert!(moves(true, false));
        assert!(!moves(true, true));
        assert!(!moves(false, false));
    }

    #[test]
    fn only_an_inbox_that_just_emptied_earns_confetti() {
        assert!(inbox_emptied(false, true, true));
        assert!(!inbox_emptied(true, true, true), "it was empty already");
        assert!(!inbox_emptied(false, true, false), "not an inbox");
        assert!(!inbox_emptied(false, false, true));
    }

    #[test]
    fn the_scene_fades_in_once() {
        assert!(fade(0.0).abs() < 1e-6);
        assert!((fade(0.4) - 1.0).abs() < 1e-6);
        assert!((fade(60.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_penguin_waits_hops_past_its_place_and_lands() {
        assert!((corner::sunk(0.0) - 26.0).abs() < 1e-6);
        assert!((corner::sunk(300.0 / 1400.0) - 26.0).abs() < 1e-6, "still waiting");
        assert!(corner::sunk(0.6) < 0.0, "the hop overshoots");
        assert!(corner::sunk(1.0).abs() < 1e-6);
    }
}
