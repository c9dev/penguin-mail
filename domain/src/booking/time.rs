//! A time on a booking: the clock reading the sender wrote, the instant
//! it stands for when that can be known, and the zone it is shown in.

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone,
    Timelike,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::EpochMillis;

/// A local calendar date, as days since 1970-01-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Day(pub i32);

impl Day {
    pub fn of(date: NaiveDate) -> Self {
        Day(date.num_days_from_ce() - EPOCH_DAYS_FROM_CE)
    }

    pub fn date(self) -> Option<NaiveDate> {
        NaiveDate::from_num_days_from_ce_opt(self.0 + EPOCH_DAYS_FROM_CE)
    }
}

/// Days from 0001-01-01 (day 1 of the common era) to 1970-01-01.
const EPOCH_DAYS_FROM_CE: i32 = 719_163;

/// Minutes since midnight on a local clock.
pub type Clock = u16;

/// How the zone of a time is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zone {
    /// An IANA zone, from the airport table or the sender's own place.
    Named(String),
    /// A fixed offset in seconds east of UTC, as the sender wrote it.
    Offset(i32),
    /// Nothing says: the clock reading is all there is.
    Unknown,
}

/// One time on a booking. `local` is the clock reading in the zone the
/// card shows, in seconds as if that clock were UTC, so a reader never
/// converts to draw it. `at` is the instant, when there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zoned {
    pub local: i64,
    pub at: Option<EpochMillis>,
    pub zone: Zone,
    /// The sender gave a date and no hour.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub date_only: bool,
}

/// A time as written: a clock reading and, when the sender gave one, its
/// offset in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub naive: NaiveDateTime,
    pub offset: Option<i32>,
    pub date_only: bool,
}

/// Reads ISO 8601: `2026-10-15T07:05:00+01:00`, `...Z`, `2026-10-15T07:05`,
/// `2026-10-15`. Anything else is not a time.
pub fn parse(text: &str) -> Option<Written> {
    // chrono reads a signed year of any length; no booking is that old or far off.
    read(text).filter(|w| (1900..=9999).contains(&w.naive.year()))
}

fn read(text: &str) -> Option<Written> {
    let text = text.trim();
    // PassKit writes `2026-10-15T07:05+01:00`, with no seconds.
    let text = &match text.strip_suffix('Z') {
        Some(utc) => format!("{utc}+00:00"),
        None => text.to_string(),
    };
    let found = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M%:z"));
    if let Ok(at) = found {
        return Some(Written {
            naive: at.naive_local(),
            offset: Some(at.offset().local_minus_utc()),
            date_only: false,
        });
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
            return Some(Written {
                naive,
                offset: None,
                date_only: false,
            });
        }
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    Some(Written {
        naive: date.and_time(NaiveTime::MIN),
        offset: None,
        date_only: true,
    })
}

impl Zoned {
    /// The time `written` says, shown in `zone` when the zone is known.
    ///
    /// With an offset, the instant is exact and `zone` decides how it
    /// shows. With none, `written` is that zone's own clock: an ambiguous
    /// reading during a clock change takes the earlier instant, and one
    /// the change skips moves forward an hour. With no zone and no
    /// offset, the clock reading stands alone, with no instant.
    pub fn new(written: Written, zone: Option<Tz>) -> Self {
        let clock = |naive: NaiveDateTime| naive.and_utc().timestamp();
        let date_only = written.date_only;
        match (written.offset, zone) {
            (Some(offset), Some(tz)) => {
                let at = written.naive.and_utc().timestamp() - i64::from(offset);
                let shown = DateTime::from_timestamp(at, 0)
                    .map(|utc| tz.from_utc_datetime(&utc.naive_utc()).naive_local())
                    .unwrap_or(written.naive);
                Zoned {
                    local: clock(shown),
                    at: Some(at * 1000),
                    zone: Zone::Named(tz.name().to_string()),
                    date_only,
                }
            }
            (Some(offset), None) => Zoned {
                local: clock(written.naive),
                at: Some((written.naive.and_utc().timestamp() - i64::from(offset)) * 1000),
                zone: Zone::Offset(offset),
                date_only,
            },
            (None, Some(tz)) => {
                let (naive, resolved) = match tz.from_local_datetime(&written.naive) {
                    LocalResult::Single(at) => (written.naive, at),
                    LocalResult::Ambiguous(earlier, _) => (written.naive, earlier),
                    LocalResult::None => {
                        let later = written.naive + Duration::hours(1);
                        match tz.from_local_datetime(&later).earliest() {
                            Some(at) => (later, at),
                            None => {
                                return Zoned {
                                    local: clock(written.naive),
                                    at: None,
                                    zone: Zone::Unknown,
                                    date_only,
                                };
                            }
                        }
                    }
                };
                Zoned {
                    local: clock(naive),
                    at: Some(resolved.timestamp() * 1000),
                    zone: Zone::Named(tz.name().to_string()),
                    date_only,
                }
            }
            (None, None) => Zoned {
                local: clock(written.naive),
                at: None,
                zone: Zone::Unknown,
                date_only,
            },
        }
    }

    /// The clock reading as a date and time.
    pub fn naive(&self) -> Option<NaiveDateTime> {
        DateTime::from_timestamp(self.local, 0).map(|at| at.naive_utc())
    }

    pub fn day(&self) -> Option<Day> {
        self.naive().map(|n| Day::of(n.date()))
    }

    /// The hour and minute, or `None` for a date with no hour.
    pub fn clock(&self) -> Option<Clock> {
        let naive = self.naive()?;
        (!self.date_only).then(|| (naive.hour() * 60 + naive.minute()) as Clock)
    }

    /// `2026-10-15 07:05`, for comparing and storing what a change replaced.
    pub fn text(&self) -> String {
        match self.naive() {
            Some(n) if self.date_only => n.format("%Y-%m-%d").to_string(),
            Some(n) => n.format("%Y-%m-%d %H:%M").to_string(),
            None => String::new(),
        }
    }

    pub fn year(&self) -> Option<i32> {
        self.naive().map(|n| n.year())
    }
}

/// The minutes from `from` to `to`, when both instants are known and the
/// gap falls between 10 minutes and 24 hours. A clock reading minus a
/// clock reading is never a duration.
pub fn duration_minutes(from: &Zoned, to: &Zoned) -> Option<i64> {
    let minutes = (to.at? - from.at?) / 60_000;
    (10..=24 * 60).contains(&minutes).then_some(minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoned(text: &str, tz: Option<Tz>) -> Zoned {
        Zoned::new(parse(text).expect("a time"), tz)
    }

    #[test]
    fn an_offset_gives_the_exact_instant_and_the_airport_zone_decides_the_clock() {
        // 07:05 in Lisbon on 15 October is 06:05 UTC (WEST, +01:00).
        let dep = zoned("2026-10-15T07:05:00+01:00", Some(Tz::Europe__Lisbon));
        assert_eq!(dep.at, Some(1_792_044_300_000));
        assert_eq!(dep.text(), "2026-10-15 07:05");
        // The same instant written in London's offset shows on Lisbon's clock.
        let shown = zoned("2026-10-15T08:05:00+02:00", Some(Tz::Europe__Lisbon));
        assert_eq!((shown.at, shown.text()), (dep.at, dep.text()));
    }

    #[test]
    fn a_time_with_no_offset_is_the_airports_own_clock() {
        // London goes back from BST to GMT at 02:00 on 25 October 2026, so
        // 01:30 happens twice. The earlier reading is the BST one.
        let twice = zoned("2026-10-25T01:30:00", Some(Tz::Europe__London));
        assert_eq!(twice.at, Some(1_792_888_200_000));
        assert_eq!(twice.text(), "2026-10-25 01:30");
        // Lisbon skips 01:00 to 02:00 on 29 March 2026: 01:30 does not
        // exist and moves forward an hour.
        let skipped = zoned("2026-03-29T01:30:00", Some(Tz::Europe__Lisbon));
        assert_eq!(skipped.text(), "2026-03-29 02:30");
    }

    #[test]
    fn with_no_zone_and_no_offset_there_is_no_instant() {
        let alone = zoned("2026-10-15T07:05:00", None);
        assert_eq!((alone.at, alone.zone.clone()), (None, Zone::Unknown));
        assert_eq!(alone.clock(), Some(7 * 60 + 5));
    }

    #[test]
    fn a_duration_is_the_gap_between_instants_inside_its_bounds() {
        let out = zoned("2026-10-25T00:30:00+01:00", Some(Tz::Europe__Lisbon));
        let back = zoned("2026-10-25T02:50:00+00:00", Some(Tz::Europe__London));
        // 00:30 WEST is 23:30 UTC the evening before: 3 h 20 min to 02:50 GMT.
        assert_eq!(duration_minutes(&out, &back), Some(200));
        let far = zoned("2026-10-27T00:30:00+00:00", Some(Tz::Europe__London));
        assert_eq!(duration_minutes(&out, &far), None);
        assert_eq!(duration_minutes(&out, &out), None);
        let clock_only = zoned("2026-10-25T09:00:00", None);
        assert_eq!(duration_minutes(&out, &clock_only), None);
    }

    #[test]
    fn a_leg_over_the_date_line_keeps_each_airports_date() {
        // Auckland is a day ahead of Los Angeles.
        let out = zoned("2026-10-15T22:00:00-07:00", Some(Tz::America__Los_Angeles));
        let back = zoned("2026-10-18T06:00:00+13:00", Some(Tz::Pacific__Auckland));
        assert_eq!(
            out.day().and_then(Day::date),
            NaiveDate::from_ymd_opt(2026, 10, 15)
        );
        assert_eq!(
            back.day().and_then(Day::date),
            NaiveDate::from_ymd_opt(2026, 10, 18)
        );
        assert_eq!(duration_minutes(&out, &back), None, "over 24 hours");
        // 22:00 in Los Angeles to 06:00 on the 17th in Auckland is 12 hours.
        let short = zoned("2026-10-17T06:00:00+13:00", Some(Tz::Pacific__Auckland));
        assert_eq!(duration_minutes(&out, &short), Some(720));
    }

    #[test]
    fn only_iso_times_parse() {
        assert!(parse("2026-10-15").is_some_and(|w| w.date_only));
        assert!(parse("2026-10-15T07:05+01:00").is_some_and(|w| w.offset == Some(3600)));
        assert!(parse("2026-10-15T07:05Z").is_some_and(|w| w.offset == Some(0)));
        assert!(parse("15/10/2026").is_none());
        assert!(parse("tomorrow").is_none());
        assert!(parse("").is_none());
    }
}
