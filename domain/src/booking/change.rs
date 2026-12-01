//! Several mails about one booking: which version wins, what it changed,
//! and what a short later mail leaves in place.

use serde::{Deserialize, Serialize};

use super::{Booking, Kind, Parcel, Zoned};

/// A field a reader acts on, and so one a card marks when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Start,
    End,
    Terminal,
    Gate,
    Seat,
    Room,
    Address,
    Total,
    Platform,
    Party,
    Due,
}

/// One field the last version replaced, and what it held. `part` names the
/// leg or parcel; it is empty for a booking with one part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub part: String,
    pub field: Field,
    pub was: String,
}

fn time(z: &Option<Zoned>) -> String {
    z.as_ref().map(Zoned::text).unwrap_or_default()
}

fn text(t: &Option<String>) -> String {
    t.clone().unwrap_or_default()
}

/// The fields of `kind` that matter to a reader, as comparable words.
fn facts(kind: &Kind) -> Vec<(String, Field, String)> {
    let mut out = Vec::new();
    let mut put = |part: &str, field, value: String| out.push((part.to_string(), field, value));
    match kind {
        Kind::Stay(s) => {
            put("", Field::Start, time(&s.check_in));
            put("", Field::End, time(&s.check_out));
            put("", Field::Address, text(&s.place.address));
            put("", Field::Room, s.rooms.join(", "));
        }
        Kind::Flight(t) => {
            for leg in &t.legs {
                let part = leg.key();
                put(&part, Field::Start, leg.departs.text());
                put(&part, Field::End, time(&leg.arrives));
                put(&part, Field::Terminal, text(&leg.terminal));
                put(&part, Field::Gate, text(&leg.gate));
                put(&part, Field::Seat, text(&leg.seat));
            }
        }
        Kind::Journey(j) => {
            for hop in &j.hops {
                let part = hop.key();
                put(&part, Field::Start, hop.departs.text());
                put(&part, Field::End, time(&hop.arrives));
                put(&part, Field::Platform, text(&hop.platform));
                put(&part, Field::Seat, text(&hop.seat));
            }
        }
        Kind::Order(o) => {
            put(
                "",
                Field::Total,
                o.total
                    .as_ref()
                    .map(|m| format!("{} {}", m.amount(), m.currency))
                    .unwrap_or_default(),
            );
            for parcel in &o.parcels {
                let part = parcel.tracking.clone().unwrap_or_default();
                put(&part, Field::End, time(&parcel.until));
            }
        }
        Kind::RentalCar(c) => {
            put("", Field::Start, c.pickup_at.text());
            put("", Field::End, time(&c.dropoff_at));
        }
        Kind::Ride(r) => put("", Field::Start, r.at.text()),
        Kind::Table(t) => {
            put("", Field::Start, t.at.text());
            put(
                "",
                Field::Party,
                t.party.map(|p| p.to_string()).unwrap_or_default(),
            );
        }
        Kind::Ticket(t) => {
            put("", Field::Start, t.start.text());
            put("", Field::Seat, text(&t.seat));
        }
        Kind::Appointment(a) => put("", Field::Start, a.at.text()),
        Kind::Bill(b) => {
            put("", Field::Due, time(&b.due));
            put(
                "",
                Field::Total,
                b.amount.as_ref().map(|m| m.amount()).unwrap_or_default(),
            );
        }
        Kind::Subscription(s) => put("", Field::End, time(&s.ends)),
        Kind::Code(_) | Kind::SignIn(_) | Kind::Link(_) | Kind::Deadline(_) => {}
    }
    out
}

/// The fields of `new` whose value differs from the same field of `old`,
/// each with what `old` held. A field `old` held empty is news, not a
/// change, and a part `old` lacked is a new part.
pub fn changes(old: &Kind, new: &Kind) -> Vec<Change> {
    let old = facts(old);
    facts(new)
        .into_iter()
        .filter_map(|(part, field, value)| {
            let (_, _, was) = old.iter().find(|(p, f, _)| *p == part && *f == field)?;
            (!was.is_empty() && *was != value).then(|| Change {
                part,
                field,
                was: was.clone(),
            })
        })
        .collect()
}

/// Gives `new` what `old` knew and `new` leaves out, so a short mail (a
/// cancellation, a parcel notice) does not erase the facts of a long one.
pub(super) fn fill(new: &mut Kind, old: &Kind) {
    match (new, old) {
        (Kind::Stay(n), Kind::Stay(o)) => {
            n.image = n.image.take().or_else(|| o.image.clone());
            n.check_in = n.check_in.take().or_else(|| o.check_in.clone());
            n.check_out = n.check_out.take().or_else(|| o.check_out.clone());
            n.adults = n.adults.or(o.adults);
            n.children = n.children.or(o.children);
            n.guest = n.guest.take().or_else(|| o.guest.clone());
            if n.rooms.is_empty() {
                n.rooms = o.rooms.clone();
            }
            n.place.address = n.place.address.take().or_else(|| o.place.address.clone());
            n.place.geo = n.place.geo.or(o.place.geo);
        }
        (Kind::Flight(n), Kind::Flight(o)) => {
            n.passenger = n.passenger.take().or_else(|| o.passenger.clone());
            // A mail that names one leg of a trip leaves the other legs as
            // they were.
            for was in &o.legs {
                if !n.legs.iter().any(|l| l.key() == was.key()) {
                    n.legs.push(was.clone());
                }
            }
            n.legs
                .sort_by_key(|l| l.departs.at.unwrap_or(l.departs.local * 1000));
            for leg in &mut n.legs {
                let Some(was) = o.legs.iter().find(|l| l.key() == leg.key()) else {
                    continue;
                };
                leg.airline = leg.airline.take().or_else(|| was.airline.clone());
                leg.arrives = leg.arrives.take().or_else(|| was.arrives.clone());
                leg.terminal = leg.terminal.take().or_else(|| was.terminal.clone());
                leg.gate = leg.gate.take().or_else(|| was.gate.clone());
                leg.seat = leg.seat.take().or_else(|| was.seat.clone());
                leg.cabin = leg.cabin.take().or_else(|| was.cabin.clone());
                leg.baggage = leg.baggage.take().or_else(|| was.baggage.clone());
                leg.pass = leg.pass.take().or_else(|| was.pass.clone());
            }
        }
        (Kind::Order(n), Kind::Order(o)) => {
            n.number = n.number.take().or_else(|| o.number.clone());
            n.placed = n.placed.take().or_else(|| o.placed.clone());
            n.total = n.total.take().or_else(|| o.total.clone());
            if n.items.is_empty() {
                n.items = o.items.clone();
                n.more = o.more;
            }
            // A parcel carries what its earlier mails said; one this mail
            // does not mention stays as it was.
            let single = n.parcels.len() == 1 && o.parcels.len() == 1;
            let mut used = vec![false; o.parcels.len()];
            for parcel in &mut n.parcels {
                let found = o.parcels.iter().position(|p| {
                    (p.tracking.is_some() && p.tracking == parcel.tracking) || single
                });
                if let Some(at) = found {
                    used[at] = true;
                    carry_steps(parcel, &o.parcels[at]);
                }
            }
            for (was, used) in o.parcels.iter().zip(used) {
                if !used {
                    n.parcels.push(was.clone());
                }
            }
        }
        (Kind::Journey(n), Kind::Journey(o)) => {
            for was in &o.hops {
                if !n.hops.iter().any(|h| h.key() == was.key()) {
                    n.hops.push(was.clone());
                }
            }
            n.hops
                .sort_by_key(|h| h.departs.at.unwrap_or(h.departs.local * 1000));
        }
        _ => {}
    }
}

/// A parcel keeps the date each step was first reported, never goes back a
/// step, and keeps the carrier and window an earlier mail named.
fn carry_steps(parcel: &mut Parcel, was: &Parcel) {
    for (step, date) in &was.steps {
        match parcel.steps.iter_mut().find(|(s, _)| s == step) {
            Some(known) => known.1 = known.1.min(*date),
            None => parcel.steps.push((*step, *date)),
        }
    }
    parcel.steps.sort();
    parcel.step = parcel.step.max(was.step);
    parcel.carrier = parcel.carrier.take().or_else(|| was.carrier.clone());
    parcel.tracking = parcel.tracking.take().or_else(|| was.tracking.clone());
    parcel.from = parcel.from.take().or_else(|| was.from.clone());
    parcel.until = parcel.until.take().or_else(|| was.until.clone());
    parcel.track = parcel.track.take().or_else(|| was.track.clone());
}

/// The booking after `incoming` has been filed on `current`. `None` when
/// the incoming mail is not newer than the version the booking holds: an
/// old confirmation read after a later change leaves the change in place.
/// An older mail changes nothing the booking says now, but it may hold the
/// date of a parcel step the newer mails never reported, when mail is read
/// newest first. Those dates are filed; the rest of the mail is dropped.
fn older_steps(old: &Booking, older: &Booking) -> Option<Booking> {
    let (Kind::Order(now), Kind::Order(was)) = (&old.kind, &older.kind) else {
        return None;
    };
    let mut next = old.clone();
    let Kind::Order(order) = &mut next.kind else {
        return None;
    };
    let single = now.parcels.len() == 1 && was.parcels.len() == 1;
    for parcel in &mut order.parcels {
        if let Some(early) = was
            .parcels
            .iter()
            .find(|p| (p.tracking.is_some() && p.tracking == parcel.tracking) || single)
        {
            carry_steps(parcel, early);
        }
    }
    (next.kind != old.kind).then_some(next)
}

pub fn merge(current: Option<&Booking>, mut incoming: Booking) -> Option<Booking> {
    let Some(old) = current else {
        return Some(incoming);
    };
    if incoming.version_at <= old.version_at {
        return older_steps(old, &incoming);
    }
    fill(&mut incoming.kind, &old.kind);
    incoming.before = changes(&old.kind, &incoming.kind);
    incoming.links = std::mem::take(&mut incoming.links).or(&old.links);
    Some(incoming)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::{Key, Leg, Parcel, Source, State, Stop, Tag, Trip, time};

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

    fn flight(version_at: i64, state: State, legs: Vec<Leg>) -> Booking {
        Booking {
            key: Key::new(Tag::Flight, "tap.pt", Some("ABC123"), ""),
            kind: Kind::Flight(Trip {
                passenger: None,
                legs,
            }),
            state,
            source: Source::Markup,
            verified: true,
            version_at,
            links: Default::default(),
            before: vec![],
        }
    }

    #[test]
    fn a_newer_mail_marks_what_it_replaced() {
        let first = flight(
            10,
            State::Confirmed,
            vec![leg(Some("12"), "2026-10-15T07:05")],
        );
        let next = flight(
            20,
            State::Confirmed,
            vec![leg(Some("14"), "2026-10-15T07:35")],
        );
        let merged = merge(Some(&first), next).expect("newer");
        let marks: Vec<_> = merged
            .before
            .iter()
            .map(|c| (c.field, c.was.as_str()))
            .collect();
        assert_eq!(
            marks,
            [(Field::Start, "2026-10-15 07:05"), (Field::Gate, "12")]
        );
    }

    #[test]
    fn an_older_mail_leaves_the_booking_alone() {
        let now = flight(
            20,
            State::Confirmed,
            vec![leg(Some("14"), "2026-10-15T07:05")],
        );
        let old = flight(
            10,
            State::Confirmed,
            vec![leg(Some("12"), "2026-10-15T07:05")],
        );
        assert_eq!(merge(Some(&now), old), None);
        let same_date = flight(20, State::Pending, vec![]);
        assert_eq!(merge(Some(&now), same_date), None);
    }

    #[test]
    fn a_cancellation_without_legs_keeps_the_legs_it_cancels() {
        let first = flight(
            10,
            State::Confirmed,
            vec![leg(Some("12"), "2026-10-15T07:05")],
        );
        let cancel = flight(20, State::Cancelled { on: 20 }, vec![]);
        let merged = merge(Some(&first), cancel).unwrap();
        assert!(merged.state.cancelled());
        let Kind::Flight(trip) = &merged.kind else {
            panic!()
        };
        assert_eq!(trip.legs.len(), 1);
    }

    #[test]
    fn a_gate_that_was_empty_is_news_and_not_a_change() {
        let first = flight(10, State::Confirmed, vec![leg(None, "2026-10-15T07:05")]);
        let next = flight(
            20,
            State::Confirmed,
            vec![leg(Some("14"), "2026-10-15T07:05")],
        );
        assert!(merge(Some(&first), next).unwrap().before.is_empty());
    }

    #[test]
    fn a_mail_about_one_leg_keeps_the_other_leg_of_the_trip() {
        let both = flight(
            10,
            State::Confirmed,
            vec![leg(Some("12"), "2026-10-15T07:05"), {
                let mut back = leg(Some("3"), "2026-10-18T18:00");
                back.number = "TP1359".into();
                back
            }],
        );
        let one = flight(
            20,
            State::Confirmed,
            vec![leg(Some("14"), "2026-10-15T07:05")],
        );
        let merged = merge(Some(&both), one).unwrap();
        let Kind::Flight(trip) = &merged.kind else {
            panic!()
        };
        let gates: Vec<_> = trip.legs.iter().map(|l| l.gate.as_deref()).collect();
        assert_eq!(
            gates,
            [Some("14"), Some("3")],
            "the new gate, and the return leg as it was"
        );
    }

    #[test]
    fn a_mail_about_one_parcel_keeps_the_other_parcel() {
        use crate::booking::{Order, Step};
        let parcel = |tracking: &str, step| Parcel {
            carrier: None,
            tracking: Some(tracking.into()),
            from: None,
            until: None,
            track: None,
            step,
            steps: vec![(step, 1)],
        };
        let order = |version_at, parcels| Booking {
            key: Key::new(Tag::Order, "shop.example", Some("4821"), ""),
            kind: Kind::Order(Order {
                shop: "Shop".into(),
                parcels,
                ..Default::default()
            }),
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at,
            links: Default::default(),
            before: vec![],
        };
        let two = order(
            10,
            vec![parcel("A", Step::Shipped), parcel("B", Step::Shipped)],
        );
        let update = order(20, vec![parcel("B", Step::OutForDelivery)]);
        let Kind::Order(merged) = merge(Some(&two), update).unwrap().kind else {
            panic!()
        };
        let steps: Vec<_> = merged
            .parcels
            .iter()
            .map(|p| (p.tracking.as_deref(), p.step))
            .collect();
        assert_eq!(
            steps,
            [
                (Some("B"), Step::OutForDelivery),
                (Some("A"), Step::Shipped)
            ]
        );
    }

    #[test]
    fn an_older_mail_still_gives_a_parcel_the_date_of_a_step() {
        let parcel = |step, date| Parcel {
            carrier: Some("CTT".into()),
            tracking: Some("EA1".into()),
            from: None,
            until: None,
            track: None,
            step,
            steps: vec![(step, date)],
        };
        let order = |version_at, p| Booking {
            key: Key::new(Tag::Order, "shop.example", Some("4821"), ""),
            kind: Kind::Order(crate::booking::Order {
                shop: "Shop".into(),
                parcels: vec![p],
                ..Default::default()
            }),
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at,
            links: Default::default(),
            before: vec![],
        };
        let newest = order(30, parcel(crate::booking::Step::OutForDelivery, 30));
        let older = order(20, parcel(crate::booking::Step::Shipped, 20));
        let merged = merge(Some(&newest), older).expect("the step date is filed");
        let Kind::Order(o) = &merged.kind else {
            panic!()
        };
        assert_eq!(o.parcels[0].steps.len(), 2);
        assert_eq!(merged.version_at, 30);
        assert_eq!(o.parcels[0].step, crate::booking::Step::OutForDelivery);
    }
}
