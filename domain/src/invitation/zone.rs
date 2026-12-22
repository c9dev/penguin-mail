//! Turning a `TZID` into a real time zone.
//!
//! Google writes IANA names, which `chrono-tz` knows. Outlook writes
//! Windows names such as `W. Europe Standard Time`, which it does not, so
//! those go through a table first. Anything left over falls back to the
//! offset the invitation's own `VTIMEZONE` block carries, and then to this
//! computer's zone, which at least puts the event on the right day.

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Weekday};
use icalendar::{CalendarComponent, CalendarDateTime, Component};

use crate::EpochMillis;

use super::{at_offset, plain_instant};

/// The `VTIMEZONE` blocks of one invitation: a `TZID` to the offsets its
/// standard and summer time keep, in seconds east of UTC, and when each
/// begins.
pub(crate) struct Zones {
    blocks: HashMap<String, Block>,
}

struct Block {
    standard: i32,
    summer: Option<Summer>,
}

/// A zone's summer time: its offset, and the yearly switches into and out
/// of it.
struct Summer {
    offset: i32,
    begins: Switch,
    ends: Switch,
}

/// The day of the year and the clock time a `STANDARD` or `DAYLIGHT` rule
/// switches at, such as the last Sunday of March at 01:00.
struct Switch {
    month: u32,
    /// 1 to 5 counts from the first such weekday of the month, -1 from
    /// the last.
    ordinal: i32,
    weekday: Weekday,
    time: NaiveTime,
}

impl Switch {
    /// Reads a block's `DTSTART` and its yearly `RRULE`, or `None` for a
    /// rule that is none of that shape.
    fn read<C: Component>(block: &C, kind: &str) -> Option<Switch> {
        let rule = block
            .components()
            .iter()
            .find(|c| c.component_kind().eq_ignore_ascii_case(kind))?;
        let start =
            NaiveDateTime::parse_from_str(rule.property_value("DTSTART")?.trim(), "%Y%m%dT%H%M%S")
                .ok()?;
        let text = rule.property_value("RRULE")?.to_ascii_uppercase();
        let part = |key: &str| {
            text.split(';')
                .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
        };
        let month = part("BYMONTH")?.parse().ok()?;
        let day = part("BYDAY")?;
        let (ordinal, code) = day.split_at_checked(day.len().checked_sub(2)?)?;
        let weekday = match code {
            "MO" => Weekday::Mon,
            "TU" => Weekday::Tue,
            "WE" => Weekday::Wed,
            "TH" => Weekday::Thu,
            "FR" => Weekday::Fri,
            "SA" => Weekday::Sat,
            "SU" => Weekday::Sun,
            _ => return None,
        };
        Some(Switch {
            month,
            ordinal: ordinal.parse().ok()?,
            weekday,
            time: start.time(),
        })
    }

    /// When the switch happens in `year`, on the clock it is read on.
    fn on(&self, year: i32) -> Option<NaiveDateTime> {
        let day = match self.ordinal {
            n @ 1..=5 => {
                NaiveDate::from_weekday_of_month_opt(year, self.month, self.weekday, n as u8)?
            }
            -1 => {
                let first = NaiveDate::from_ymd_opt(year, self.month, 1)?;
                let next = first.checked_add_months(chrono::Months::new(1))?;
                let last = next.pred_opt()?;
                let back = (7 + last.weekday().num_days_from_monday()
                    - self.weekday.num_days_from_monday())
                    % 7;
                last.checked_sub_days(chrono::Days::new(u64::from(back)))?
            }
            _ => return None,
        };
        Some(day.and_time(self.time))
    }
}

impl Block {
    /// The offset in force at the clock time `local`.
    fn offset_at(&self, local: NaiveDateTime) -> i32 {
        let Some(summer) = &self.summer else {
            return self.standard;
        };
        let year = local.year();
        let (Some(begins), Some(ends)) = (summer.begins.on(year), summer.ends.on(year)) else {
            return self.standard;
        };
        let in_summer = if begins < ends {
            local >= begins && local < ends
        } else {
            // The southern hemisphere's summer runs over the new year.
            local >= begins || local < ends
        };
        if in_summer {
            summer.offset
        } else {
            self.standard
        }
    }
}

impl Zones {
    pub(crate) fn read(calendar: &icalendar::Calendar) -> Zones {
        let mut blocks = HashMap::new();
        for component in &calendar.components {
            let CalendarComponent::Other(block) = component else {
                continue;
            };
            if !block.component_kind().eq_ignore_ascii_case("VTIMEZONE") {
                continue;
            }
            let Some(tzid) = block.property_value("TZID") else {
                continue;
            };
            // STANDARD comes first when a zone has both, because reading a
            // summer time as winter time is an hour out and reading it the
            // other way puts an autumn meeting an hour early.
            let (standard, summer) = (
                rule_offset(block, "STANDARD"),
                rule_offset(block, "DAYLIGHT"),
            );
            let summer_time = match (standard, summer) {
                (Some(_), Some(offset)) => Switch::read(block, "DAYLIGHT")
                    .zip(Switch::read(block, "STANDARD"))
                    .map(|(begins, ends)| Summer {
                        offset,
                        begins,
                        ends,
                    }),
                _ => None,
            };
            if let Some(standard) = standard.or(summer) {
                blocks.insert(
                    tzid.trim().to_string(),
                    Block {
                        standard,
                        summer: summer_time,
                    },
                );
            }
        }
        Zones { blocks }
    }

    /// The IANA name of the zone a `TZID` stands for, when this app knows
    /// it. A zone known only by its `VTIMEZONE` offset has no name.
    pub(crate) fn iana(&self, tzid: &str) -> Option<String> {
        named(tzid).map(|zone| zone.name().to_string())
    }

    /// The instant a start or end names.
    pub(crate) fn instant(&self, when: &CalendarDateTime) -> Option<EpochMillis> {
        let CalendarDateTime::WithTimezone { date_time, tzid } = when else {
            return plain_instant(when);
        };
        if let Some(zone) = named(tzid) {
            // A time the clocks skip moves forward by the gap, as the
            // calendar's own readers do.
            return crate::calendar::local::instant(&zone, *date_time);
        }
        match self.blocks.get(tzid.trim()) {
            Some(block) => at_offset(*date_time, block.offset_at(*date_time)),
            None => chrono::Local
                .from_local_datetime(date_time)
                .earliest()
                .map(|at| at.timestamp_millis()),
        }
    }
}

/// The offset a `VTIMEZONE`'s `STANDARD` or `DAYLIGHT` rule switches to.
fn rule_offset<C: Component>(block: &C, kind: &str) -> Option<i32> {
    let rule = block
        .components()
        .iter()
        .find(|c| c.component_kind().eq_ignore_ascii_case(kind))?;
    utc_offset(rule.property_value("TZOFFSETTO")?)
}

/// Seconds east of UTC for an iCalendar offset such as `+0100` or `-053000`.
fn utc_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (1, text),
    };
    if digits.len() < 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..4].parse().ok()?;
    let seconds: i32 = if digits.len() >= 6 {
        digits[4..6].parse().ok()?
    } else {
        0
    };
    Some(sign * (hours * 3600 + minutes * 60 + seconds))
}

/// The zone a `TZID` names, by its IANA name or its Windows one.
pub(crate) fn named(tzid: &str) -> Option<chrono_tz::Tz> {
    let tzid = tzid.trim();
    if let Ok(zone) = tzid.parse::<chrono_tz::Tz>() {
        return Some(zone);
    }
    // Outlook prefixes a Windows name with the country it picked, as in
    // "(UTC+01:00) Amsterdam, Berlin". The name after the offset is the
    // one the table knows.
    let bare = tzid.rsplit(')').next().unwrap_or(tzid).trim();
    WINDOWS_ZONES
        .iter()
        .find(|(windows, _)| windows.eq_ignore_ascii_case(bare))
        .and_then(|(_, iana)| iana.parse().ok())
}

/// Local midnight at the start of `date`, for an all-day event.
pub(crate) fn local_midnight(date: NaiveDate) -> Option<EpochMillis> {
    chrono::Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|at| at.timestamp_millis())
}

/// Windows time zone names to IANA ones, from the CLDR mapping. Only the
/// zones Outlook sends most are here; an unlisted one falls back to the
/// `VTIMEZONE` offset, which is right outside the daylight-saving weeks.
const WINDOWS_ZONES: &[(&str, &str)] = &[
    ("Azores Standard Time", "Atlantic/Azores"),
    ("Cape Verde Standard Time", "Atlantic/Cape_Verde"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("Namibia Standard Time", "Africa/Windhoek"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Belarus Standard Time", "Europe/Minsk"),
    ("Middle East Standard Time", "Asia/Beirut"),
    ("Jordan Standard Time", "Asia/Amman"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Arabic Standard Time", "Asia/Baghdad"),
    ("Iran Standard Time", "Asia/Tehran"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("Central Asia Standard Time", "Asia/Almaty"),
    ("Nepal Standard Time", "Asia/Katmandu"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("AUS Central Standard Time", "Australia/Darwin"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("Tasmania Standard Time", "Australia/Hobart"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("Central America Standard Time", "America/Guatemala"),
    ("Venezuela Standard Time", "America/Caracas"),
    ("Paraguay Standard Time", "America/Asuncion"),
    ("Pacific SA Standard Time", "America/Santiago"),
    ("Greenland Standard Time", "America/Godthab"),
    ("Mountain Standard Time (Mexico)", "America/Chihuahua"),
    ("Dateline Standard Time", "Etc/GMT+12"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Pacific Standard Time (Mexico)", "America/Tijuana"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Mountain Standard Time", "America/Denver"),
    ("Central Standard Time", "America/Chicago"),
    ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Eastern Standard Time", "America/New_York"),
    ("US Eastern Standard Time", "America/Indianapolis"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("SA Eastern Standard Time", "America/Cayenne"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("UTC", "Etc/UTC"),
    ("GMT Standard Time", "Europe/London"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("India Standard Time", "Asia/Calcutta"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
];
