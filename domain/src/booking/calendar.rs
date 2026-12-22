//! What a booking puts on a calendar and where it takes the person: the
//! events of a stay, a flight or a table as an `.ics` file, when to remind
//! about a bill, and the place a map opens on.

use chrono::{DateTime, Local, NaiveDate};
use sha2::{Digest, Sha256};

use super::time::Zone;
use super::{Booking, Kind, Place, Zoned};
use crate::EpochMillis;
use crate::translate::{fill, gettext};

/// One event of a booking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Empty for a stay, the leg's key for a flight.
    pub part: String,
    /// Stable for the booking and its part, so adding twice leaves one.
    pub uid: String,
    pub summary: String,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub start: Zoned,
    pub end: Option<Zoned>,
}

fn uid(b: &Booking, part: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(format!(
        "{}|{}|{}|{part}",
        b.key.tag.as_str(),
        b.key.sender,
        b.key.reference
    ));
    let digest = hash.finalize();
    let hex: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    format!("booking-{hex}@penguin-mail")
}

fn place_line(place: &Place) -> Option<String> {
    match (place.name.is_empty(), &place.address) {
        (false, Some(a)) => Some(format!("{}, {a}", place.name)),
        (false, None) => Some(place.name.clone()),
        (true, Some(a)) => Some(a.clone()),
        (true, None) => None,
    }
}

fn notes(b: &Booking) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(code) = b.key.given() {
        lines.push(fill(&gettext("Reference {code}"), &[("code", code)]));
    }
    if let Some(url) = &b.links.manage {
        lines.push(url.as_str().to_string());
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The events the booking puts on a calendar: none for an order or an
/// account notice.
pub fn events(b: &Booking) -> Vec<Event> {
    let make = |part: &str,
                summary: String,
                location: Option<String>,
                start: &Zoned,
                end: Option<Zoned>| Event {
        part: part.to_string(),
        uid: uid(b, part),
        summary,
        location,
        notes: notes(b),
        start: start.clone(),
        end,
    };
    match &b.kind {
        Kind::Stay(s) => match &s.check_in {
            Some(a) => vec![make(
                "",
                fill(&gettext("Stay at {name}"), &[("name", &s.place.name)]),
                place_line(&s.place),
                a,
                s.check_out.clone(),
            )],
            None => vec![],
        },
        Kind::Flight(t) => t
            .legs
            .iter()
            .map(|leg| {
                make(
                    &leg.key(),
                    format!(
                        "{} {}, {}",
                        leg.airline.as_deref().unwrap_or_default(),
                        leg.number,
                        fill(
                            &gettext("{from} to {to}"),
                            &[("from", &leg.from.code), ("to", &leg.to.code)]
                        )
                    )
                    .trim()
                    .to_string(),
                    Some(match &leg.terminal {
                        Some(t) => format!(
                            "{} ({})",
                            leg.from.city.as_deref().unwrap_or(&leg.from.code),
                            fill(&gettext("Terminal {terminal}"), &[("terminal", t)])
                        ),
                        None => leg
                            .from
                            .city
                            .clone()
                            .unwrap_or_else(|| leg.from.code.clone()),
                    }),
                    &leg.departs,
                    leg.arrives.clone(),
                )
            })
            .collect(),
        Kind::Journey(j) => j
            .hops
            .iter()
            .map(|h| {
                make(
                    &h.key(),
                    format!(
                        "{}, {}",
                        [h.carrier.clone(), h.number.clone()]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                            .join(" "),
                        fill(
                            &gettext("{from} to {to}"),
                            &[("from", &h.from.name), ("to", &h.to.name)]
                        )
                    ),
                    place_line(&h.from),
                    &h.departs,
                    h.arrives.clone(),
                )
            })
            .collect(),
        Kind::RentalCar(c) => vec![make(
            "",
            fill(&gettext("Car: {company}"), &[("company", &c.company)]),
            place_line(&c.pickup),
            &c.pickup_at,
            c.dropoff_at.clone(),
        )],
        Kind::Ride(r) => vec![make(
            "",
            fill(&gettext("Ride: {service}"), &[("service", &r.service)]),
            place_line(&r.pickup),
            &r.at,
            None,
        )],
        Kind::Table(t) => vec![make(
            "",
            t.place.name.clone(),
            place_line(&t.place),
            &t.at,
            None,
        )],
        Kind::Ticket(t) => vec![make(
            "",
            t.event.clone(),
            t.venue.as_ref().and_then(place_line),
            &t.start,
            t.end.clone(),
        )],
        Kind::Appointment(a) => vec![make(
            "",
            a.what.clone().unwrap_or_else(|| a.who.clone()),
            a.place.as_ref().and_then(place_line),
            &a.at,
            None,
        )],
        Kind::Deadline(d) => vec![make("", d.what.clone(), None, &d.due, None)],
        _ => vec![],
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace('\n', "\\n")
}

/// `20261211T150000Z`, `20261211T150000` or `20261211`, as the clock
/// the sender gave says.
fn stamp(z: &Zoned) -> (String, bool) {
    if z.date_only {
        let d = DateTime::from_timestamp(z.local, 0).map(|n| n.format("%Y%m%d").to_string());
        return (d.unwrap_or_default(), true);
    }
    match (&z.zone, z.at) {
        (Zone::Unknown, _) | (_, None) => (
            DateTime::from_timestamp(z.local, 0)
                .map(|n| n.format("%Y%m%dT%H%M%S").to_string())
                .unwrap_or_default(),
            false,
        ),
        (_, Some(at)) => (
            DateTime::from_timestamp(at / 1000, 0)
                .map(|n| n.format("%Y%m%dT%H%M%SZ").to_string())
                .unwrap_or_default(),
            false,
        ),
    }
}

/// The booking as an iCalendar file, or `None` when it has no event.
pub fn ics(b: &Booking, now: EpochMillis) -> Option<String> {
    let events = events(b);
    if events.is_empty() {
        return None;
    }
    let mut out = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Penguin Mail//Booking//EN\r\nCALSCALE:GREGORIAN\r\n",
    );
    let created = DateTime::from_timestamp(now / 1000, 0)?.format("%Y%m%dT%H%M%SZ");
    for event in events {
        // A stay with an hour on one end and none on the other is all day.
        let dated = |z: &Zoned| Zoned {
            date_only: true,
            ..z.clone()
        };
        let all_day = event.start.date_only || event.end.as_ref().is_some_and(|e| e.date_only);
        let (start, end) = match all_day {
            true => (dated(&event.start), event.end.as_ref().map(dated)),
            false => (event.start.clone(), event.end.clone()),
        };
        let (start, day) = stamp(&start);
        out.push_str("BEGIN:VEVENT\r\n");
        out.push_str(&format!("UID:{}\r\nDTSTAMP:{created}\r\n", event.uid));
        let value = if day { ";VALUE=DATE" } else { "" };
        out.push_str(&format!("DTSTART{value}:{start}\r\n"));
        match (&end, day) {
            (Some(end), _) => out.push_str(&format!("DTEND{value}:{}\r\n", stamp(end).0)),
            (None, true) => {}
            // A visit with no end lasts an hour.
            (None, false) => {
                let hour = Zoned {
                    local: event.start.local + 3600,
                    at: event.start.at.map(|a| a + 3_600_000),
                    zone: event.start.zone.clone(),
                    date_only: false,
                };
                out.push_str(&format!("DTEND:{}\r\n", stamp(&hour).0));
            }
        }
        out.push_str(&format!("SUMMARY:{}\r\n", escape(&event.summary)));
        if let Some(l) = &event.location {
            out.push_str(&format!("LOCATION:{}\r\n", escape(l)));
        }
        if let Some(n) = &event.notes {
            out.push_str(&format!("DESCRIPTION:{}\r\n", escape(n)));
        }
        out.push_str("END:VEVENT\r\n");
    }
    out.push_str("END:VCALENDAR\r\n");
    Some(out)
}

/// When to remind about a bill, a renewal or a deadline: at 09:00 local
/// time some days before its date, or in an hour when that has passed.
/// `None` for a booking with no date.
pub fn remind_at(b: &Booking, now: EpochMillis) -> Option<EpochMillis> {
    let (date, before) = match &b.kind {
        Kind::Bill(x) => (x.due.as_ref()?, 2),
        Kind::Subscription(s) => (s.ends.as_ref()?, if s.trial { 1 } else { 3 }),
        Kind::Deadline(d) => (&d.due, 3),
        _ => return None,
    };
    let day: NaiveDate = DateTime::from_timestamp(date.local, 0)?.date_naive();
    let at = day
        .checked_sub_days(chrono::Days::new(before))?
        .and_hms_opt(9, 0, 0)?
        .and_local_timezone(Local)
        .earliest()?
        .timestamp_millis();
    Some(match at > now {
        true => at,
        false => now + 3_600_000,
    })
}

/// Where a map should open for the booking: the text to search, and the
/// coordinates in degrees when the markup gave them.
pub fn place_of(b: &Booking) -> Option<(String, Option<(f64, f64)>)> {
    let place = match &b.kind {
        Kind::Stay(s) => &s.place,
        Kind::RentalCar(c) => &c.pickup,
        Kind::Table(t) => &t.place,
        Kind::Ticket(t) => t.venue.as_ref()?,
        Kind::Appointment(a) => a.place.as_ref()?,
        Kind::Ride(r) => &r.pickup,
        _ => return None,
    };
    let text = place_line(place)?;
    let geo = place
        .geo
        .map(|(lat, lon)| (f64::from(lat) / 1e6, f64::from(lon) / 1e6));
    Some((text, geo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::{Key, Leg, Links, Source, State, Stay, Stop, Trip, time};
    use chrono::TimeZone;

    fn at(text: &str, zone: Option<chrono_tz::Tz>) -> Zoned {
        Zoned::new(time::parse(text).unwrap(), zone)
    }

    fn booking(kind: Kind) -> Booking {
        Booking {
            key: Key::new(kind.tag(), "casa.example", Some("K7QX2M"), ""),
            kind,
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at: 0,
            links: Links::default(),
            before: vec![],
        }
    }

    #[test]
    fn a_stay_is_one_all_day_event_with_a_stable_uid() {
        let stay = booking(Kind::Stay(Stay {
            place: Place {
                name: "Casa; do, Miradouro".into(),
                address: Some("Rua 1".into()),
                geo: Some((41_145_900, -8_614_100)),
            },
            check_in: Some(at("2026-12-11", None)),
            check_out: Some(at("2026-12-14", None)),
            ..Default::default()
        }));
        let text = ics(&stay, 1_796_040_000_000).unwrap();
        assert!(text.contains("DTSTART;VALUE=DATE:20261211\r\nDTEND;VALUE=DATE:20261214\r\n"));
        assert!(text.contains("SUMMARY:Stay at Casa\\; do\\, Miradouro"));
        assert_eq!(
            ics(&stay, 5)
                .unwrap()
                .lines()
                .find(|l| l.starts_with("UID")),
            text.lines().find(|l| l.starts_with("UID"))
        );
        assert_eq!(place_of(&stay).unwrap().1, Some((41.1459, -8.6141)));
    }

    #[test]
    fn a_return_flight_is_one_timed_event_a_leg_in_utc() {
        let leg = |n: &str, from: &str, to: &str, dep: &str| Leg {
            airline: Some("Lusa Air".into()),
            airline_code: Some("LU".into()),
            number: n.into(),
            from: Stop {
                code: from.into(),
                city: Some("Lisbon".into()),
            },
            to: Stop {
                code: to.into(),
                city: None,
            },
            departs: at(dep, Some(chrono_tz::Europe::Lisbon)),
            arrives: None,
            terminal: Some("1".into()),
            gate: None,
            seat: None,
            cabin: None,
            baggage: None,
            pass: None,
        };
        let trip = booking(Kind::Flight(Trip {
            passenger: None,
            legs: vec![
                leg("LU1352", "LIS", "LHR", "2026-10-15T07:05:00+01:00"),
                leg("LU1359", "LHR", "LIS", "2026-10-18T18:00:00+01:00"),
            ],
        }));
        let text = ics(&trip, 1_796_040_000_000).unwrap();
        assert_eq!(text.matches("BEGIN:VEVENT").count(), 2);
        assert!(text.contains("DTSTART:20261015T060500Z\r\nDTEND:20261015T070500Z"));
        assert!(text.contains("SUMMARY:Lusa Air LU1352\\, LIS to LHR"));
        let found = events(&trip);
        let keys: Vec<_> = found.iter().map(|e| e.part.as_str()).collect();
        let legs = match &trip.kind {
            Kind::Flight(t) => t.legs.iter().map(Leg::key).collect::<Vec<_>>(),
            _ => unreachable!(),
        };
        assert_eq!(keys, legs.iter().map(String::as_str).collect::<Vec<_>>());
        assert_ne!(found[0].uid, found[1].uid);
    }

    #[test]
    fn an_order_has_no_event_and_a_bill_a_reminder_two_days_before() {
        use crate::booking::{Bill, Money};
        let bill = booking(Kind::Bill(Bill {
            biller: "Lume".into(),
            amount: Money::parse("64.20", "EUR"),
            due: Some(at("2026-12-04", None)),
            paid: false,
        }));
        let now = 1_796_040_000_000;
        let when = remind_at(&bill, now).unwrap();
        let local = Local.timestamp_millis_opt(when).single().unwrap();
        assert_eq!(
            local.format("%Y-%m-%d %H:%M").to_string(),
            "2026-12-02 09:00"
        );
        assert_eq!(
            remind_at(&bill, when + 1),
            Some(when + 1 + 3_600_000),
            "a date gone by reminds in an hour"
        );
        assert!(ics(&bill, now).is_none());
    }

    #[test]
    fn a_stay_with_a_check_out_hour_but_no_check_in_hour_is_all_day() {
        let stay = booking(Kind::Stay(Stay {
            place: Place {
                name: "Casa".into(),
                address: None,
                geo: None,
            },
            check_in: Some(at("2026-10-15", None)),
            check_out: Some(at("2026-10-18T11:00", None)),
            ..Default::default()
        }));
        let text = ics(&stay, 1_796_040_000_000).unwrap();
        assert!(text.contains("DTSTART;VALUE=DATE:20261015\r\nDTEND;VALUE=DATE:20261018\r\n"));
    }

    #[test]
    fn a_due_date_at_the_edge_of_time_gives_no_reminder() {
        use crate::booking::Bill;
        let due = Zoned {
            local: chrono::NaiveDate::MIN
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp(),
            at: None,
            zone: Zone::Unknown,
            date_only: true,
        };
        let bill = booking(Kind::Bill(Bill {
            biller: "Lume".into(),
            amount: None,
            due: Some(due),
            paid: false,
        }));
        assert_eq!(remind_at(&bill, 1_796_040_000_000), None);
        assert!(time::parse("-262143-01-01").is_none());
    }
}
