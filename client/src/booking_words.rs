//! The words of a list row's booking mark: the kind, the fact line that
//! heads the preview, and what a screen reader says first. A `Brief` is
//! data; this turns it into the reader's language.

use chrono::{Datelike, NaiveDate, NaiveTime};
use mailrs_domain::booking::{Brief, Clock, Day, Gist, Money, Step, Tag};
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext, pgettext};

use crate::clock_format::time_text;

/// The icon the row's mark draws.
pub fn icon(tag: Tag) -> &'static str {
    match tag {
        Tag::Stay => "penguin-mail-bed-symbolic",
        Tag::Flight => "penguin-mail-plane-symbolic",
        Tag::Order => "penguin-mail-parcel-symbolic",
        Tag::Journey => "penguin-mail-train-symbolic",
        Tag::RentalCar | Tag::Ride => "penguin-mail-car-symbolic",
        Tag::Table | Tag::Ticket | Tag::Appointment => "penguin-mail-ticket-symbolic",
        Tag::Bill | Tag::Subscription => "penguin-mail-receipt-symbolic",
        Tag::Code | Tag::SignIn | Tag::Link | Tag::Deadline => "penguin-mail-shield-symbolic",
    }
}

/// What the mark is called, as its tooltip and a screen reader say it.
pub fn kind_name(tag: Tag) -> String {
    match tag {
        Tag::Stay => gettext("Stay"),
        Tag::Flight => gettext("Flight"),
        Tag::Order => pgettext("a purchase", "Order"),
        Tag::Journey => gettext("Journey"),
        Tag::RentalCar => gettext("Rental car"),
        Tag::Ride => gettext("Ride"),
        Tag::Table => gettext("Table"),
        Tag::Ticket => gettext("Ticket"),
        Tag::Appointment => gettext("Appointment"),
        Tag::Bill => gettext("Bill"),
        Tag::Subscription => gettext("Subscription"),
        Tag::Code => gettext("One-time code"),
        Tag::SignIn => gettext("Sign-in alert"),
        Tag::Link => gettext("Account link"),
        Tag::Deadline => gettext("Deadline"),
    }
}

fn date(day: Day) -> Option<NaiveDate> {
    day.date()
}

/// "Thu 15 Oct", with the year when it is not `today`'s.
fn day_text(day: NaiveDate, today: NaiveDate) -> String {
    let pattern = match day.year() == today.year() {
        true => gettext("%a %-d %b"),
        false => gettext("%a %-d %b %Y"),
    };
    day.format_localized(&pattern, date_locale()).to_string()
}

fn clock_text(clock: Clock) -> Option<String> {
    NaiveTime::from_hms_opt(u32::from(clock / 60), u32::from(clock % 60), 0).map(time_text)
}

/// "€86.40", "$12.00", or "86.40 CAD" for a currency without a symbol here.
pub fn money_text(money: &Money) -> String {
    let amount = money.amount();
    match money.currency.as_str() {
        "EUR" => format!("€{amount}"),
        "USD" => format!("${amount}"),
        "GBP" => format!("£{amount}"),
        code => format!("{amount} {code}"),
    }
}

fn join(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// A stay's two days: "Fri 16 to Mon 19 Oct" when both fall in one month,
/// and each day whole otherwise.
fn stay_days(from: NaiveDate, to: NaiveDate, today: NaiveDate) -> String {
    let same_month = from.year() == to.year() && from.month() == to.month();
    let first = match same_month {
        true => from
            .format_localized(&gettext("%a %-d"), date_locale())
            .to_string(),
        false => day_text(from, today),
    };
    fill(
        &gettext("{from} to {to}"),
        &[("from", &first), ("to", &day_text(to, today))],
    )
}

/// The first line of a row's preview: the facts of the booking, with
/// "Cancelled" ahead of them when it is.
pub fn fact_line(brief: &Brief, today: NaiveDate) -> String {
    let facts = match &brief.gist {
        Gist::Stay { from, to } => {
            let (Some(first), last) = (date(*from), to.and_then(date)) else {
                return String::new();
            };
            match last {
                Some(last) => {
                    let nights = (last - first).num_days().max(0) as usize;
                    join([
                        Some(stay_days(first, last, today)),
                        (nights > 0).then(|| {
                            fill_plural(
                                "{count} night",
                                "{count} nights",
                                nights,
                                &[("count", &nights.to_string())],
                            )
                        }),
                    ])
                }
                None => day_text(first, today),
            }
        }
        Gist::Trip {
            day,
            from,
            dep,
            to,
            arr,
            back,
        } => {
            let Some(first) = date(*day) else {
                return String::new();
            };
            let end = |code: &str, clock: &Option<Clock>| {
                [Some(code.to_string()), clock.and_then(clock_text)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            join([
                Some(day_text(first, today)),
                Some(format!("{} → {}", end(from, dep), end(to, arr))),
                back.and_then(date)
                    .map(|back| fill(&gettext("back {day}"), &[("day", &day_text(back, today))])),
            ])
        }
        Gist::Parcel {
            number,
            total,
            arrives,
            carrier,
            step,
        } => {
            let on_the_way = matches!(
                step,
                Some(Step::Shipped | Step::OutForDelivery | Step::ReadyForPickup)
            );
            let lead = match (step, arrives) {
                (Some(Step::Delivered), _) => Some(gettext("Delivered")),
                (_, Some((day, clock))) if on_the_way => date(*day).map(|d| {
                    let when = match (d - today).num_days() {
                        0 => gettext("today"),
                        1 => gettext("tomorrow"),
                        _ => day_text(d, today),
                    };
                    let by = clock
                        .and_then(clock_text)
                        .map(|time| fill(&gettext("by {time}"), &[("time", &time)]));
                    let arrives = fill(&gettext("Arrives {when}"), &[("when", &when)]);
                    [Some(arrives), by]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ")
                }),
                _ => None,
            };
            match lead {
                Some(lead) => join([Some(lead), carrier.clone()]),
                None => join([
                    number
                        .as_ref()
                        .map(|n| fill(&gettext("Order #{number}"), &[("number", n)])),
                    total.as_ref().map(money_text),
                ]),
            }
        }
        Gist::When { day, clock, what } => {
            let Some(first) = date(*day) else {
                return String::new();
            };
            let when = [Some(day_text(first, today)), clock.and_then(clock_text)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            let when = match brief.tag {
                Tag::Deadline => fill(&gettext("Due {date}"), &[("date", &when)]),
                _ => when,
            };
            join([Some(when), Some(what.clone())])
        }
        Gist::Due {
            day,
            amount,
            what,
            paid,
        } => {
            let due = day.and_then(date).map(|d| day_text(d, today));
            match (brief.tag, paid) {
                (Tag::Bill, true) => join([Some(gettext("Paid")), Some(what.clone())]),
                (Tag::Bill, false) => join([
                    match (amount.as_ref().map(money_text), due) {
                        (Some(amount), Some(due)) => Some(fill(
                            &gettext("{amount} due {date}"),
                            &[("amount", &amount), ("date", &due)],
                        )),
                        (Some(amount), None) => Some(amount),
                        (None, due) => {
                            due.map(|due| fill(&gettext("Due {date}"), &[("date", &due)]))
                        }
                    },
                    Some(what.clone()),
                ]),
                _ => join([Some(what.clone()), amount.as_ref().map(money_text), due]),
            }
        }
        Gist::Code { code, service } => join([
            Some(fill(&gettext("Code {code}"), &[("code", code)])),
            Some(service.clone()).filter(|s| !s.is_empty()),
        ]),
        Gist::Notice { service } => {
            let lead = match brief.tag {
                Tag::SignIn => gettext("New sign-in"),
                _ => kind_name(brief.tag),
            };
            join([Some(lead), Some(service.clone()).filter(|s| !s.is_empty())])
        }
    };
    match brief.cancelled {
        true => join([Some(gettext("Cancelled")), Some(facts)]),
        false => facts,
    }
}

/// What a screen reader says ahead of the sender and subject: the kind and
/// the facts, "Flight, Thu 15 Oct · LIS 07:05 → LHR 09:45".
pub fn spoken_lead(brief: &Brief, today: NaiveDate) -> String {
    fill(
        &gettext("{kind}, {facts}"),
        &[
            ("kind", &kind_name(brief.tag)),
            ("facts", &fact_line(brief, today)),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> Day {
        Day::of(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 12).unwrap()
    }

    #[test]
    fn a_stay_says_its_days_and_nights() {
        let brief = Brief {
            tag: Tag::Stay,
            cancelled: false,
            gist: Gist::Stay {
                from: day(2026, 10, 16),
                to: Some(day(2026, 10, 19)),
            },
        };
        assert_eq!(
            fact_line(&brief, today()),
            "Fri 16 to Mon 19 Oct · 3 nights"
        );
        let one = Brief {
            gist: Gist::Stay {
                from: day(2026, 10, 16),
                to: Some(day(2026, 10, 17)),
            },
            ..brief.clone()
        };
        assert!(fact_line(&one, today()).ends_with("1 night"));
        let across = Brief {
            gist: Gist::Stay {
                from: day(2026, 10, 30),
                to: Some(day(2026, 11, 2)),
            },
            ..brief
        };
        assert_eq!(
            fact_line(&across, today()),
            "Fri 30 Oct to Mon 2 Nov · 3 nights"
        );
    }

    #[test]
    fn a_return_flight_gives_the_first_leg_and_the_day_back() {
        // Pin the clock: a 12-hour desktop (the Windows runner) prints 7:05 AM.
        crate::clock_format::set_preference(Some(
            mailrs_domain::calendar::clock::ClockFormat::Hour24,
        ));
        let brief = Brief {
            tag: Tag::Flight,
            cancelled: false,
            gist: Gist::Trip {
                day: day(2026, 10, 15),
                from: "LIS".into(),
                dep: Some(425),
                to: "LHR".into(),
                arr: Some(585),
                back: Some(day(2026, 10, 18)),
            },
        };
        assert_eq!(
            fact_line(&brief, today()),
            "Thu 15 Oct · LIS 07:05 → LHR 09:45 · back Sun 18 Oct"
        );
        let cancelled = Brief {
            cancelled: true,
            ..brief
        };
        assert!(fact_line(&cancelled, today()).starts_with("Cancelled · Thu 15 Oct"));
    }

    #[test]
    fn a_parcel_on_its_way_says_when_and_by_whom_and_an_order_its_number() {
        // Pin the clock: a 12-hour desktop (the Windows runner) prints 7:05 AM.
        crate::clock_format::set_preference(Some(
            mailrs_domain::calendar::clock::ClockFormat::Hour24,
        ));
        let shipped = Brief {
            tag: Tag::Order,
            cancelled: false,
            gist: Gist::Parcel {
                number: Some("4821".into()),
                total: Some(Money {
                    minor: 8640,
                    currency: "EUR".into(),
                }),
                arrives: Some((day(2026, 10, 12), Some(18 * 60))),
                carrier: Some("CTT Expresso".into()),
                step: Some(Step::OutForDelivery),
            },
        };
        assert_eq!(
            fact_line(&shipped, today()),
            "Arrives today by 18:00 · CTT Expresso"
        );
        let placed = Brief {
            gist: Gist::Parcel {
                number: Some("4821".into()),
                total: Some(Money {
                    minor: 8640,
                    currency: "EUR".into(),
                }),
                arrives: None,
                carrier: None,
                step: None,
            },
            ..shipped
        };
        assert_eq!(fact_line(&placed, today()), "Order #4821 · €86.40");
    }

    #[test]
    fn account_mail_and_bills_have_their_own_lines() {
        let code = Brief {
            tag: Tag::Code,
            cancelled: false,
            gist: Gist::Code {
                code: "482913".into(),
                service: "Example".into(),
            },
        };
        assert_eq!(fact_line(&code, today()), "Code 482913 · Example");
        let bill = Brief {
            tag: Tag::Bill,
            cancelled: false,
            gist: Gist::Due {
                day: Some(day(2026, 11, 1)),
                amount: Some(Money {
                    minor: 999,
                    currency: "USD".into(),
                }),
                what: "Cloudbox".into(),
                paid: false,
            },
        };
        assert_eq!(fact_line(&bill, today()), "$9.99 due Sun 1 Nov · Cloudbox");
    }

    #[test]
    fn the_spoken_lead_names_the_kind_first() {
        let brief = Brief {
            tag: Tag::Flight,
            cancelled: false,
            gist: Gist::Trip {
                day: day(2026, 10, 15),
                from: "LIS".into(),
                dep: None,
                to: "LHR".into(),
                arr: None,
                back: None,
            },
        };
        assert_eq!(
            spoken_lead(&brief, today()),
            "Flight, Thu 15 Oct · LIS → LHR"
        );
    }
}
