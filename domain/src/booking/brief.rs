//! What a list row needs from a booking, as data: the kind, the state and
//! two or three facts. The app turns it into words in the reader's language,
//! and drawing a row parses at most [`BRIEF_LIMIT`] bytes of JSON, never the
//! whole booking.

use serde::{Deserialize, Serialize};

use super::{Booking, Clock, Day, Kind, Money, Step, Tag};

/// The most bytes of JSON a brief takes in the store.
pub const BRIEF_LIMIT: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub tag: Tag,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    pub gist: Gist,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "g", rename_all = "snake_case")]
pub enum Gist {
    /// A stay: the first and last day.
    Stay {
        from: Day,
        to: Option<Day>,
    },
    /// A flight or a journey: the first leg, and the day the last one
    /// leaves when the trip has more than one.
    Trip {
        day: Day,
        from: String,
        dep: Option<Clock>,
        to: String,
        arr: Option<Clock>,
        back: Option<Day>,
    },
    /// An order or a parcel.
    Parcel {
        number: Option<String>,
        total: Option<Money>,
        arrives: Option<(Day, Option<Clock>)>,
        carrier: Option<String>,
        step: Option<Step>,
    },
    /// Something at a time: a rental, a ride, a table, a ticket, an
    /// appointment, a deadline.
    When {
        day: Day,
        clock: Option<Clock>,
        what: String,
    },
    /// A bill or a subscription.
    Due {
        day: Option<Day>,
        amount: Option<Money>,
        what: String,
        paid: bool,
    },
    Code {
        code: String,
        service: String,
    },
    Notice {
        service: String,
    },
}

fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

impl Gist {
    fn shorten(&mut self, limit: usize) {
        match self {
            Gist::Trip { from, to, .. } => {
                *from = cut(from, limit);
                *to = cut(to, limit);
            }
            Gist::Parcel {
                number, carrier, ..
            } => {
                for text in [number, carrier].into_iter().flatten() {
                    *text = cut(text, limit);
                }
            }
            Gist::When { what, .. } | Gist::Due { what, .. } => *what = cut(what, limit),
            Gist::Code { code, service } => {
                *code = cut(code, limit);
                *service = cut(service, limit);
            }
            Gist::Notice { service } => *service = cut(service, limit),
            Gist::Stay { .. } => {}
        }
    }
}

impl Brief {
    /// The JSON the store keeps: strings cut until it fits [`BRIEF_LIMIT`].
    pub fn to_json(&self) -> String {
        let mut brief = self.clone();
        for limit in [40, 24, 12, 6] {
            brief.gist.shorten(limit);
            if let Ok(json) = serde_json::to_string(&brief)
                && json.len() <= BRIEF_LIMIT
            {
                return json;
            }
        }
        serde_json::to_string(&brief).unwrap_or_default()
    }
}

impl Booking {
    pub fn brief(&self) -> Brief {
        let day = |z: &super::Zoned| z.day();
        let gist = match &self.kind {
            Kind::Stay(s) => s.check_in.as_ref().and_then(day).map(|from| Gist::Stay {
                from,
                to: s.check_out.as_ref().and_then(day),
            }),
            Kind::Flight(t) => t.legs.first().and_then(|first| {
                Some(Gist::Trip {
                    day: first.departs.day()?,
                    from: first.from.code.clone(),
                    dep: first.departs.clock(),
                    to: first.to.code.clone(),
                    arr: first.arrives.as_ref().and_then(|a| a.clock()),
                    back: t
                        .legs
                        .last()
                        .and_then(|last| last.departs.day())
                        .filter(|back| t.legs.len() > 1 && Some(*back) != first.departs.day()),
                })
            }),
            Kind::Journey(j) => j.hops.first().and_then(|first| {
                Some(Gist::Trip {
                    day: first.departs.day()?,
                    from: first.from.name.clone(),
                    dep: first.departs.clock(),
                    to: first.to.name.clone(),
                    arr: first.arrives.as_ref().and_then(|a| a.clock()),
                    back: j
                        .hops
                        .last()
                        .and_then(|last| last.departs.day())
                        .filter(|back| j.hops.len() > 1 && Some(*back) != first.departs.day()),
                })
            }),
            Kind::Order(o) => {
                let parcel = o.parcels.first();
                Some(Gist::Parcel {
                    number: o.number.clone(),
                    total: o.total.clone(),
                    arrives: parcel
                        .and_then(|p| p.until.as_ref())
                        .and_then(|u| Some((u.day()?, u.clock()))),
                    carrier: parcel.and_then(|p| p.carrier.clone()),
                    step: parcel.map(|p| p.step),
                })
            }
            Kind::RentalCar(c) => timed(&c.pickup_at, &c.company),
            Kind::Ride(r) => timed(&r.at, &r.service),
            Kind::Table(t) => timed(&t.at, &t.place.name),
            Kind::Ticket(t) => timed(&t.start, &t.event),
            Kind::Appointment(a) => timed(&a.at, &a.who),
            Kind::Deadline(d) => timed(&d.due, &d.what),
            Kind::Bill(b) => Some(Gist::Due {
                day: b.due.as_ref().and_then(day),
                amount: b.amount.clone(),
                what: b.biller.clone(),
                paid: b.paid,
            }),
            Kind::Subscription(s) => Some(Gist::Due {
                day: s.ends.as_ref().and_then(day),
                amount: s.amount.clone(),
                what: s.service.clone(),
                paid: false,
            }),
            Kind::Code(c) => Some(Gist::Code {
                code: c.code.clone(),
                service: c.service.clone(),
            }),
            Kind::SignIn(s) => Some(Gist::Notice {
                service: s.service.clone(),
            }),
            Kind::Link(l) => Some(Gist::Notice {
                service: l.service.clone(),
            }),
        };
        Brief {
            tag: self.kind.tag(),
            cancelled: self.state.cancelled(),
            gist: gist.unwrap_or(Gist::Notice {
                service: String::new(),
            }),
        }
    }
}

fn timed(at: &super::Zoned, what: &str) -> Option<Gist> {
    Some(Gist::When {
        day: at.day()?,
        clock: at.clock(),
        what: what.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::{Leg, Place, Source, State, Stay, Stop, Trip, Zoned, time};

    fn at(text: &str) -> Zoned {
        Zoned::new(time::parse(text).unwrap(), None)
    }

    fn booking(kind: Kind) -> Booking {
        Booking {
            key: crate::booking::Key::new(kind.tag(), "example.com", Some("R1"), ""),
            kind,
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at: 0,
            links: Default::default(),
            before: vec![],
        }
    }

    fn leg(from: &str, to: &str, dep: &str, arr: &str) -> Leg {
        Leg {
            airline: None,
            airline_code: Some("TP".into()),
            number: "TP1352".into(),
            from: Stop {
                code: from.into(),
                city: None,
            },
            to: Stop {
                code: to.into(),
                city: None,
            },
            departs: at(dep),
            arrives: Some(at(arr)),
            terminal: None,
            gate: None,
            seat: None,
            cabin: None,
            baggage: None,
            pass: None,
        }
    }

    #[test]
    fn a_return_flight_gives_the_outbound_leg_and_the_day_back() {
        let trip = booking(Kind::Flight(Trip {
            passenger: None,
            legs: vec![
                leg("LIS", "LHR", "2026-10-15T07:05", "2026-10-15T09:45"),
                leg("LHR", "LIS", "2026-10-18T18:00", "2026-10-18T20:40"),
            ],
        }));
        let Gist::Trip {
            from,
            dep,
            to,
            arr,
            back,
            ..
        } = trip.brief().gist
        else {
            panic!("a trip")
        };
        assert_eq!(
            (from.as_str(), dep, to.as_str(), arr),
            ("LIS", Some(425), "LHR", Some(585))
        );
        assert_eq!(back, at("2026-10-18T00:00").day());
    }

    #[test]
    fn a_stay_gives_both_days() {
        let stay = booking(Kind::Stay(Stay {
            place: Place {
                name: "Hotel Aurora".into(),
                ..Default::default()
            },
            check_in: Some(at("2026-10-16")),
            check_out: Some(at("2026-10-19")),
            ..Default::default()
        }));
        let Gist::Stay { from, to } = stay.brief().gist else {
            panic!("a stay")
        };
        assert_eq!(to.map(|d| d.0 - from.0), Some(3));
    }

    #[test]
    fn a_brief_fits_its_limit_however_long_the_names_are() {
        let long = "Aeroporto Internacional ".repeat(10);
        let brief = Brief {
            tag: Tag::Flight,
            cancelled: true,
            gist: Gist::Trip {
                day: Day(20_000),
                from: long.clone(),
                dep: Some(425),
                to: long,
                arr: Some(585),
                back: Some(Day(20_003)),
            },
        };
        let json = brief.to_json();
        assert!(json.len() <= BRIEF_LIMIT, "{} bytes", json.len());
        assert!(serde_json::from_str::<Brief>(&json).is_ok());
    }
}
