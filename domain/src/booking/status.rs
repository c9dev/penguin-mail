//! What later mail from the airline says about a flight: late, on a new
//! gate, or as scheduled. The store keeps one [`LegStatus`] per leg, and a
//! card draws a [`Pill`] from it.

use serde::{Deserialize, Serialize};

use super::change::{Field, changes};
use super::{Booking, Kind, Zoned};

/// A delay under this many minutes draws no pill.
pub const MIN_DELAY: i64 = 5;

/// What later mails said of one leg.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegStatus {
    /// The departure the earliest mail gave. A delay counts from here, so
    /// a second delay adds to the first.
    pub planned: Zoned,
    /// Minutes the departure now lies after `planned`.
    pub delay: i64,
    /// A later mail moved the gate or the terminal.
    pub gate_changed: bool,
}

/// The status pill of a flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    OnTime,
    Delayed(i64),
    GateChanged,
}

impl LegStatus {
    pub fn pill(&self) -> Pill {
        if self.delay >= MIN_DELAY {
            Pill::Delayed(self.delay)
        } else if self.gate_changed {
            Pill::GateChanged
        } else {
            Pill::OnTime
        }
    }
}

fn minutes(from: &Zoned, to: &Zoned) -> i64 {
    match (from.at, to.at) {
        (Some(a), Some(b)) => (b - a) / 60_000,
        _ => (to.local - from.local) / 60,
    }
}

fn earlier<'a>(a: &'a Zoned, b: &'a Zoned) -> &'a Zoned {
    if minutes(a, b) < 0 { b } else { a }
}

/// The status of each leg that `spoke` names and `older` also holds, once
/// `newer` has replaced `older`. `known` is what the store holds already.
/// A leg whose times and gate did not change is on time, unless an earlier
/// mail already said otherwise.
pub fn update(
    older: &Booking,
    newer: &Booking,
    spoke: &Booking,
    known: &[(String, LegStatus)],
) -> Vec<(String, LegStatus)> {
    let (Kind::Flight(was), Kind::Flight(now), Kind::Flight(said)) =
        (&older.kind, &newer.kind, &spoke.kind)
    else {
        return Vec::new();
    };
    let moved = changes(&older.kind, &newer.kind);
    said.legs
        .iter()
        .filter_map(|leg| {
            let key = leg.key();
            let before = was.legs.iter().find(|l| l.key() == key)?;
            let after = now.legs.iter().find(|l| l.key() == key)?;
            let prev = known.iter().find(|(k, _)| *k == key).map(|(_, s)| s);
            let planned = prev.map_or(&before.departs, |p| earlier(&p.planned, &before.departs));
            let touched = |f: Field| moved.iter().any(|c| c.part == key && c.field == f);
            Some((
                key.clone(),
                LegStatus {
                    planned: planned.clone(),
                    delay: minutes(planned, &after.departs).max(0),
                    gate_changed: prev.is_some_and(|p| p.gate_changed)
                        || touched(Field::Gate)
                        || touched(Field::Terminal),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::{Key, Leg, Source, State, Stop, Tag, Trip, time};

    fn leg(gate: Option<&str>, dep: &str) -> Leg {
        Leg {
            airline: Some("TAP".into()),
            airline_code: Some("TP".into()),
            number: "TP1352".into(),
            from: Stop {
                code: "LIS".into(),
                city: None,
            },
            to: Stop {
                code: "LHR".into(),
                city: None,
            },
            departs: Zoned::new(time::parse(dep).unwrap(), None),
            arrives: None,
            terminal: None,
            gate: gate.map(str::to_string),
            seat: None,
            cabin: None,
            baggage: None,
            pass: None,
        }
    }

    fn flight(version_at: i64, legs: Vec<Leg>) -> Booking {
        Booking {
            key: Key::new(Tag::Flight, "tap.pt", Some("ABC123"), ""),
            kind: Kind::Flight(Trip {
                passenger: None,
                legs,
            }),
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at,
            links: Default::default(),
            before: vec![],
        }
    }

    fn one(old: &Leg, new: &Leg, known: &[(String, LegStatus)]) -> Option<LegStatus> {
        let (a, b) = (flight(10, vec![old.clone()]), flight(20, vec![new.clone()]));
        update(&a, &b, &b, known).pop().map(|(_, s)| s)
    }

    #[test]
    fn a_later_time_is_a_delay_counted_from_the_first_schedule() {
        let first = leg(Some("12"), "2026-10-15T07:05+01:00");
        let late = leg(Some("12"), "2026-10-15T07:30+01:00");
        let status = one(&first, &late, &[]).unwrap();
        assert_eq!(status.pill(), Pill::Delayed(25));
        let later = leg(Some("12"), "2026-10-15T07:45+01:00");
        let key = first.key();
        let status = one(&late, &later, &[(key, status)]).unwrap();
        assert_eq!(status.pill(), Pill::Delayed(40));
    }

    #[test]
    fn a_new_gate_alone_is_a_gate_change() {
        let first = leg(Some("12"), "2026-10-15T07:05+01:00");
        let moved = leg(Some("14"), "2026-10-15T07:05+01:00");
        assert_eq!(one(&first, &moved, &[]).unwrap().pill(), Pill::GateChanged);
    }

    #[test]
    fn a_delay_under_five_minutes_draws_no_delay_pill() {
        let first = leg(None, "2026-10-15T07:05+01:00");
        let nudged = leg(None, "2026-10-15T07:09+01:00");
        assert_eq!(one(&first, &nudged, &[]).unwrap().pill(), Pill::OnTime);
    }

    #[test]
    fn a_mail_that_changes_nothing_says_on_time_and_keeps_an_earlier_delay() {
        let first = leg(None, "2026-10-15T07:05+01:00");
        assert_eq!(one(&first, &first, &[]).unwrap().pill(), Pill::OnTime);
        let late = leg(None, "2026-10-15T07:30+01:00");
        let known = one(&first, &late, &[]).unwrap();
        let again = one(&late, &late, &[(first.key(), known)]).unwrap();
        assert_eq!(again.pill(), Pill::Delayed(25));
    }

    #[test]
    fn a_leg_the_mail_does_not_name_gets_no_status() {
        let first = leg(None, "2026-10-15T07:05+01:00");
        let mut back = leg(None, "2026-10-18T18:00+01:00");
        back.number = "TP1359".into();
        let old = flight(10, vec![first.clone(), back]);
        let said = flight(20, vec![first]);
        let merged = old.clone();
        let out = update(&old, &merged, &said, &[]);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_time_that_moves_earlier_is_not_a_delay() {
        let first = leg(None, "2026-10-15T07:05+01:00");
        let early = leg(None, "2026-10-15T06:40+01:00");
        assert_eq!(one(&first, &early, &[]).unwrap().pill(), Pill::OnTime);
    }
}
