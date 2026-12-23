//! The mockup's CSS keyframes, as numbers. `scripts/seasonal-art.mjs`
//! reads each moving group's animation name, duration, delay and easing
//! from the mockup's stylesheet; this turns a name and a time into the
//! group's pose. Nothing here touches GTK, so the curves run under unit
//! tests.

/// How far through an interval the value has got, given how far through
/// time: a CSS timing function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ease {
    Linear,
    /// The two control points of a cubic Bezier.
    Bezier(f64, f64, f64, f64),
    /// `steps(n)`, jumping at the end of each step.
    Steps(u32),
}

impl Ease {
    pub const EASE: Ease = Ease::Bezier(0.25, 0.1, 0.25, 1.0);
    pub const IN_OUT: Ease = Ease::Bezier(0.42, 0.0, 0.58, 1.0);
    pub const IN: Ease = Ease::Bezier(0.42, 0.0, 1.0, 1.0);

    /// Reads what the stylesheet gave: a keyword, `cubic-bezier(...)` or
    /// `steps(n)`. Anything else is plain `ease`, CSS's default.
    pub fn parse(text: &str) -> Ease {
        let text = text.trim();
        match text {
            "linear" => return Ease::Linear,
            "ease-in-out" => return Ease::IN_OUT,
            "ease-in" => return Ease::IN,
            "ease-out" => return Ease::Bezier(0.0, 0.0, 0.58, 1.0),
            _ => {}
        }
        let numbers = |prefix: &str| -> Option<Vec<f64>> {
            let inner = text.strip_prefix(prefix)?.strip_suffix(')')?;
            inner.split(',').map(|n| n.trim().parse().ok()).collect()
        };
        if let Some(n) = numbers("cubic-bezier(").filter(|n| n.len() == 4) {
            return Ease::Bezier(n[0], n[1], n[2], n[3]);
        }
        if let Some(n) = numbers("steps(").filter(|n| !n.is_empty() && n[0] >= 1.0) {
            return Ease::Steps(n[0] as u32);
        }
        Ease::EASE
    }

    pub fn at(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::Steps(n) => (x * f64::from(n)).floor() / f64::from(n),
            Ease::Bezier(x1, y1, x2, y2) => {
                // Solve x(t) = x for t by bisection, then read y(t). The
                // curve's x never decreases for the control points CSS
                // allows, and 40 halvings are finer than a pixel of motion.
                let at = |a: f64, b: f64, t: f64| {
                    let u = 1.0 - t;
                    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
                };
                let (mut low, mut high) = (0.0, 1.0);
                for _ in 0..40 {
                    let mid = (low + high) / 2.0;
                    if at(x1, x2, mid) < x {
                        low = mid;
                    } else {
                        high = mid;
                    }
                }
                at(y1, y2, (low + high) / 2.0)
            }
        }
    }
}

/// The animations the mockup's stylesheet names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fall,
    Wob,
    Rock,
    Twinkle,
    Sway,
    Hop,
    Blink,
    Wave,
    Enter,
    Pop,
    Rise,
    Flap,
    Fly,
    Flicker,
    Peek,
    Burst,
}

impl Kind {
    pub fn named(name: &str) -> Option<Kind> {
        Some(match name {
            "fall" => Kind::Fall,
            "wob" => Kind::Wob,
            "rock" => Kind::Rock,
            "twinkle" => Kind::Twinkle,
            "sway" => Kind::Sway,
            "hop" => Kind::Hop,
            "blink" => Kind::Blink,
            "wave" => Kind::Wave,
            "enter" => Kind::Enter,
            "pop" => Kind::Pop,
            "rise-h" => Kind::Rise,
            "flap" => Kind::Flap,
            "fly" => Kind::Fly,
            "flicker" => Kind::Flicker,
            "peek" => Kind::Peek,
            "burst" => Kind::Burst,
            _ => return None,
        })
    }
}

/// Where a group is at one moment: CSS's `translate rotate scale`, then
/// opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub tx: f64,
    pub ty: f64,
    pub rot: f64,
    pub sx: f64,
    pub sy: f64,
    pub opacity: f64,
}

impl Pose {
    pub const REST: Pose = Pose {
        tx: 0.0,
        ty: 0.0,
        rot: 0.0,
        sx: 1.0,
        sy: 1.0,
        opacity: 1.0,
    };
}

/// One keyframe: where in the cycle, the transform there, and the easing
/// to the next one when the keyframe sets its own.
type Key<T> = (f64, T, Option<Ease>);

/// A transform as (translate x, translate y, rotate, scale x, scale y).
type Move = (f64, f64, f64, f64, f64);
const ID: Move = (0.0, 0.0, 0.0, 1.0, 1.0);

/// The value between the two keyframes around `at`, with each interval
/// eased by its own function or `ease`.
fn between<T: Copy>(keys: &[Key<T>], at: f64, ease: Ease, mix: impl Fn(T, T, f64) -> T) -> T {
    let last = keys.len() - 1;
    if at <= keys[0].0 {
        return keys[0].1;
    }
    for pair in keys.windows(2) {
        let ((from_at, from, own), (to_at, to, _)) = (pair[0], pair[1]);
        if at <= to_at {
            let span = to_at - from_at;
            let x = if span > 0.0 {
                (at - from_at) / span
            } else {
                1.0
            };
            return mix(from, to, own.unwrap_or(ease).at(x));
        }
    }
    keys[last].1
}

fn mix_move(a: Move, b: Move, x: f64) -> Move {
    let m = |p: f64, q: f64| p + (q - p) * x;
    (
        m(a.0, b.0),
        m(a.1, b.1),
        m(a.2, b.2),
        m(a.3, b.3),
        m(a.4, b.4),
    )
}

fn mix_one(a: f64, b: f64, x: f64) -> f64 {
    a + (b - a) * x
}

/// One moving group: which animation, its timing, where it turns, and
/// the numbers a burst piece carries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anim {
    pub kind: Kind,
    pub duration: f64,
    pub delay: f64,
    pub ease: Ease,
    pub alternate: bool,
    pub infinite: bool,
    /// Holds the first keyframe before the delay ends and the last after
    /// the end: CSS `fill-mode: both`.
    pub fill: bool,
    pub origin: (f32, f32),
    /// A burst piece's end: x and y travel, and turn in degrees.
    pub end: (f64, f64, f64),
}

impl Anim {
    /// The pose at `seconds` since the scene began.
    pub fn pose(&self, seconds: f64) -> Pose {
        let run = seconds - self.delay;
        if run < 0.0 && !self.fill {
            return Pose::REST;
        }
        let run = run.max(0.0);
        let cycles = if self.duration > 0.0 {
            run / self.duration
        } else {
            0.0
        };
        let (index, mut within) = if !self.infinite && cycles >= 1.0 {
            (0.0, 1.0)
        } else {
            (cycles.floor(), cycles.fract())
        };
        if !self.infinite && cycles >= 1.0 && !self.fill {
            return Pose::REST;
        }
        if self.alternate && index as u64 % 2 == 1 {
            within = 1.0 - within;
        }
        self.sample(within)
    }

    /// The pose a fraction of the way through one cycle.
    fn sample(&self, at: f64) -> Pose {
        let ease = self.ease;
        let one = |keys: &[Key<f64>]| between(keys, at, ease, mix_one);
        let go = |keys: &[Key<Move>]| between(keys, at, ease, mix_move);
        let moved = |(tx, ty, rot, sx, sy): Move| Pose {
            tx,
            ty,
            rot,
            sx,
            sy,
            opacity: 1.0,
        };
        let faded = |opacity: f64| Pose {
            opacity,
            ..Pose::REST
        };
        match self.kind {
            Kind::Fall => moved(go(&[
                (0.0, ID, None),
                (1.0, (0.0, 330.0, 0.0, 1.0, 1.0), None),
            ])),
            Kind::Wob => moved(go(&[
                (0.0, (-16.0, 0.0, 0.0, 1.0, 1.0), None),
                (1.0, (16.0, 0.0, 0.0, 1.0, 1.0), None),
            ])),
            Kind::Rock => moved(go(&[
                (0.0, (0.0, 0.0, -9.0, 1.0, 1.0), None),
                (1.0, (0.0, 0.0, 9.0, 1.0, 1.0), None),
            ])),
            Kind::Sway => moved(go(&[
                (0.0, (0.0, 0.0, -13.0, 1.0, 1.0), None),
                (1.0, (0.0, 0.0, 13.0, 1.0, 1.0), None),
            ])),
            Kind::Wave => moved(go(&[
                (0.0, (0.0, 0.0, -14.0, 1.0, 1.0), None),
                (1.0, (0.0, 0.0, 16.0, 1.0, 1.0), None),
            ])),
            Kind::Twinkle => faded(one(&[(0.0, 0.08, None), (1.0, 1.0, None)])),
            Kind::Hop => moved(go(&[
                (0.0, ID, Some(Ease::IN_OUT)),
                (0.26, (0.0, -6.0, 0.0, 1.0, 1.0), None),
                (0.52, ID, Some(Ease::IN_OUT)),
                (
                    0.60,
                    (0.0, 0.0, 0.0, 1.08, 0.9),
                    Some(Ease::Bezier(0.2, 0.8, 0.3, 1.0)),
                ),
                (
                    0.72,
                    (0.0, -34.0, 0.0, 0.95, 1.07),
                    Some(Ease::Bezier(0.6, 0.0, 0.9, 0.4)),
                ),
                (
                    0.84,
                    (0.0, 0.0, 0.0, 1.1, 0.88),
                    Some(Ease::Bezier(0.3, 1.6, 0.6, 1.0)),
                ),
                (0.92, ID, None),
                (1.0, ID, None),
            ])),
            Kind::Blink => moved(go(&[
                (0.0, ID, None),
                (0.90, ID, None),
                (0.93, (0.0, 0.0, 0.0, 1.0, 0.1), None),
                (0.95, (0.0, 0.0, 0.0, 1.0, 0.1), None),
                (1.0, ID, None),
            ])),
            Kind::Enter => {
                let m = moved(go(&[
                    (0.0, (0.0, 46.0, 0.0, 0.82, 0.82), None),
                    (1.0, ID, None),
                ]));
                Pose {
                    opacity: one(&[(0.0, 0.0, None), (0.4, 1.0, None), (1.0, 1.0, None)])
                        .clamp(0.0, 1.0),
                    ..m
                }
            }
            Kind::Pop => {
                let m = moved(go(&[
                    (0.0, (0.0, 0.0, 0.0, 0.15, 0.15), None),
                    (0.55, ID, None),
                    (1.0, (0.0, 0.0, 0.0, 1.12, 1.12), None),
                ]));
                Pose {
                    opacity: one(&[
                        (0.0, 0.0, None),
                        (0.12, 1.0, None),
                        (0.55, 1.0, None),
                        (1.0, 0.0, None),
                    ])
                    .clamp(0.0, 1.0),
                    ..m
                }
            }
            Kind::Rise => {
                let m = moved(go(&[
                    (0.0, (0.0, 40.0, 0.0, 0.6, 0.6), None),
                    (1.0, (0.0, -150.0, 0.0, 1.1, 1.1), None),
                ]));
                Pose {
                    opacity: one(&[(0.0, 0.0, None), (0.2, 1.0, None), (1.0, 0.0, None)]),
                    ..m
                }
            }
            Kind::Flap => moved(go(&[
                (0.0, ID, None),
                (1.0, (0.0, 0.0, 0.0, 1.0, 0.45), None),
            ])),
            Kind::Fly => moved(go(&[
                (0.0, (-80.0, 20.0, 0.0, 1.0, 1.0), None),
                (0.5, (120.0, -14.0, 0.0, 1.0, 1.0), None),
                (1.0, (320.0, 18.0, 0.0, 1.0, 1.0), None),
            ])),
            Kind::Flicker => faded(one(&[
                (0.0, 0.9, None),
                (0.3, 0.55, None),
                (0.6, 1.0, None),
                (0.8, 0.7, None),
                (1.0, 0.9, None),
            ])),
            Kind::Peek => moved(go(&[
                (0.0, (0.0, 16.0, 0.0, 1.0, 1.0), None),
                (0.30, (0.0, 16.0, 0.0, 1.0, 1.0), None),
                (0.45, ID, None),
                (0.80, ID, None),
                (0.95, (0.0, 16.0, 0.0, 1.0, 1.0), None),
                (1.0, (0.0, 16.0, 0.0, 1.0, 1.0), None),
            ])),
            Kind::Burst => {
                let (dx, dy, turn) = self.end;
                let m = moved(go(&[
                    (0.0, ID, None),
                    (1.0, (dx, dy, turn, 1.0, 1.0), None),
                ]));
                Pose {
                    opacity: one(&[(0.0, 1.0, None), (0.7, 1.0, None), (1.0, 0.0, None)]),
                    ..m
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anim(kind: Kind, duration: f64, ease: Ease) -> Anim {
        Anim {
            kind,
            duration,
            delay: 0.0,
            ease,
            alternate: false,
            infinite: true,
            fill: false,
            origin: (0.0, 0.0),
            end: (0.0, 0.0, 0.0),
        }
    }

    #[test]
    fn easings_read_from_the_stylesheet() {
        assert_eq!(Ease::parse("linear"), Ease::Linear);
        assert_eq!(Ease::parse("ease-in-out"), Ease::IN_OUT);
        assert_eq!(
            Ease::parse("cubic-bezier(0.34, 1.56, 0.64, 1)"),
            Ease::Bezier(0.34, 1.56, 0.64, 1.0)
        );
        assert_eq!(Ease::parse("steps(6)"), Ease::Steps(6));
        assert_eq!(Ease::parse("whatever"), Ease::EASE);
    }

    #[test]
    fn easings_start_at_zero_and_end_at_one() {
        for ease in [
            Ease::Linear,
            Ease::EASE,
            Ease::IN_OUT,
            Ease::IN,
            Ease::Steps(4),
        ] {
            assert!(ease.at(0.0).abs() < 1e-6, "{ease:?}");
        }
        for ease in [Ease::Linear, Ease::EASE, Ease::IN_OUT, Ease::IN] {
            assert!((ease.at(1.0) - 1.0).abs() < 1e-6, "{ease:?}");
        }
        // The overshooting curve of the entrance goes past one on the way.
        assert!(Ease::Bezier(0.34, 1.56, 0.64, 1.0).at(0.5) > 1.0);
    }

    #[test]
    fn steps_hold_their_value_until_the_next_step() {
        assert_eq!(Ease::Steps(6).at(0.1), 0.0);
        assert!((Ease::Steps(6).at(0.2) - 1.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn the_hop_rests_most_of_the_time_and_leaps_at_seventy_two_percent() {
        let hop = anim(Kind::Hop, 3.4, Ease::EASE);
        assert_eq!(hop.pose(0.0), Pose::REST);
        let top = hop.pose(3.4 * 0.72);
        assert!((top.ty + 34.0).abs() < 1e-6);
        assert!((top.sx - 0.95).abs() < 1e-6 && (top.sy - 1.07).abs() < 1e-6);
        assert_eq!(hop.pose(3.4 * 0.95), Pose::REST);
        // A whole cycle later it is the same.
        assert_eq!(hop.pose(3.4 * 2.0), Pose::REST);
    }

    #[test]
    fn the_entrance_ends_at_rest_and_holds_there() {
        let mut enter = anim(Kind::Enter, 0.9, Ease::Bezier(0.34, 1.56, 0.64, 1.0));
        enter.infinite = false;
        enter.fill = true;
        assert_eq!(enter.pose(0.0).opacity, 0.0);
        assert_eq!(enter.pose(5.0), Pose::REST);
        assert!(enter.pose(0.1).ty > 0.0);
    }

    #[test]
    fn a_negative_delay_starts_part_way_in() {
        let mut sway = anim(Kind::Sway, 3.2, Ease::IN_OUT);
        sway.alternate = true;
        let plain = sway.pose(0.0).rot;
        sway.delay = -1.6;
        assert!((plain + 13.0).abs() < 1e-6);
        assert!(sway.pose(0.0).rot.abs() < 1e-6, "half way is straight down");
    }

    #[test]
    fn alternate_runs_forward_then_back() {
        let mut rock = anim(Kind::Rock, 2.0, Ease::Linear);
        rock.alternate = true;
        assert!(
            (rock.pose(2.0).rot - 9.0).abs() < 1e-6,
            "end of the first leg"
        );
        assert!((rock.pose(3.0).rot).abs() < 1e-6, "half way back");
        assert!((rock.pose(4.0).rot + 9.0).abs() < 1e-6, "home again");
    }

    #[test]
    fn falling_runs_the_height_of_the_scene_then_starts_again() {
        let fall = anim(Kind::Fall, 10.0, Ease::Linear);
        assert!((fall.pose(5.0).ty - 165.0).abs() < 1e-6);
        assert!(fall.pose(10.0).ty.abs() < 1e-6);
    }

    #[test]
    fn a_burst_flies_out_and_fades_after_its_delay() {
        let mut burst = anim(Kind::Burst, 1.6, Ease::Bezier(0.15, 0.8, 0.3, 1.0));
        burst.infinite = false;
        burst.fill = true;
        burst.delay = 0.4;
        burst.end = (100.0, -50.0, 90.0);
        assert_eq!(burst.pose(0.0), Pose::REST, "waits where it starts");
        let gone = burst.pose(0.4 + 1.6);
        assert!((gone.tx - 100.0).abs() < 1e-6 && gone.opacity.abs() < 1e-6);
        assert_eq!(burst.pose(0.4 + 0.5 * 1.6).opacity, 1.0);
    }

    #[test]
    fn the_flicker_jumps_between_levels() {
        let flicker = anim(Kind::Flicker, 1.6, Ease::Steps(6));
        let first = flicker.pose(0.0).opacity;
        let later = flicker.pose(1.6 * 0.29).opacity;
        assert!((first - 0.9).abs() < 1e-6);
        assert!(later < first && later > 0.55, "steps toward the next level");
    }
}
