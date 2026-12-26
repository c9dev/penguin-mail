//! Seasonal touches: which holiday dresses the window today, and the
//! words each one uses. This file is the calendar and the preferences;
//! [`look`] has the words, the accents and the Settings rows, [`art`] the
//! pictures and [`anim`] and [`play`] the motion. The front ends draw.
//!
//! Dates are local calendar dates. Easter is Western Easter, worked out
//! with the Meeus/Jones/Butcher computus. Lunar New Year comes from a
//! table, since its date follows the moon.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration, NaiveDate};
use mailrs_domain::translate::{fill, gettext};
use serde::{Deserialize, Serialize};

pub mod anim;
pub mod art;
pub mod look;
pub mod play;

/// The six holidays, in the order Preferences lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Holiday {
    Christmas,
    NewYear,
    LunarNewYear,
    Valentines,
    Easter,
    Halloween,
}

/// The first day of Lunar New Year, 2020 to 2045.
// shortcut: a table, not the astronomy; add rows before 2046.
const LUNAR_NEW_YEAR: [(i32, u32, u32); 26] = [
    (2020, 1, 25),
    (2021, 2, 12),
    (2022, 2, 1),
    (2023, 1, 22),
    (2024, 2, 10),
    (2025, 1, 29),
    (2026, 2, 17),
    (2027, 2, 6),
    (2028, 1, 26),
    (2029, 2, 13),
    (2030, 2, 3),
    (2031, 1, 23),
    (2032, 2, 11),
    (2033, 1, 31),
    (2034, 2, 19),
    (2035, 2, 8),
    (2036, 1, 28),
    (2037, 2, 15),
    (2038, 2, 4),
    (2039, 1, 24),
    (2040, 2, 12),
    (2041, 2, 1),
    (2042, 1, 22),
    (2043, 2, 10),
    (2044, 1, 30),
    (2045, 2, 17),
];

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("a real calendar day")
}

/// Western Easter Sunday, by the Meeus/Jones/Butcher computus.
pub fn easter_sunday(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let date = (h + l - 7 * m + 114) % 31 + 1;
    day(year, month as u32, date as u32)
}

/// The first day of Lunar New Year in `year`, or none past the table.
pub fn lunar_new_year(year: i32) -> Option<NaiveDate> {
    LUNAR_NEW_YEAR
        .iter()
        .find(|(y, ..)| *y == year)
        .map(|&(y, m, d)| day(y, m, d))
}

impl Holiday {
    pub const ALL: [Holiday; 6] = [
        Holiday::Christmas,
        Holiday::NewYear,
        Holiday::LunarNewYear,
        Holiday::Valentines,
        Holiday::Easter,
        Holiday::Halloween,
    ];

    /// Which holiday wins when two windows overlap: Valentine's Day is
    /// three days inside some Lunar New Year windows and takes them.
    const PRIORITY: [Holiday; 6] = [
        Holiday::Christmas,
        Holiday::NewYear,
        Holiday::Valentines,
        Holiday::Easter,
        Holiday::Halloween,
        Holiday::LunarNewYear,
    ];

    /// The name the art and the stylesheet use.
    pub fn key(self) -> &'static str {
        match self {
            Holiday::Christmas => "christmas",
            Holiday::NewYear => "newyear",
            Holiday::LunarNewYear => "lunar",
            Holiday::Valentines => "valentine",
            Holiday::Easter => "easter",
            Holiday::Halloween => "halloween",
        }
    }

    pub fn from_key(key: &str) -> Option<Holiday> {
        Holiday::ALL.into_iter().find(|h| h.key() == key)
    }

    /// The first and last day of the window that starts in `year`. New
    /// Year's window ends in the next year.
    pub fn window(self, year: i32) -> Option<(NaiveDate, NaiveDate)> {
        Some(match self {
            Holiday::Christmas => (day(year, 12, 1), day(year, 12, 26)),
            Holiday::NewYear => (day(year, 12, 27), day(year + 1, 1, 2)),
            Holiday::LunarNewYear => {
                let first = lunar_new_year(year)?;
                (first - Duration::days(3), first + Duration::days(7))
            }
            Holiday::Valentines => (day(year, 2, 12), day(year, 2, 14)),
            // Palm Sunday to Easter Monday.
            Holiday::Easter => {
                let easter = easter_sunday(year);
                (easter - Duration::days(7), easter + Duration::days(1))
            }
            Holiday::Halloween => (day(year, 10, 25), day(year, 10, 31)),
        })
    }

    /// The year whose window holds `date`, when one does. January days
    /// of New Year belong to the year before.
    pub fn year_of(self, date: NaiveDate) -> Option<i32> {
        let years = [date.year() - 1, date.year()];
        years.into_iter().find(|&year| {
            self.window(year)
                .is_some_and(|(from, to)| (from..=to).contains(&date))
        })
    }

    /// The window of the next occurrence that has not ended by `today`.
    pub fn next_window(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        (today.year() - 1..=today.year() + 1)
            .filter_map(|year| self.window(year))
            .find(|&(_, to)| to >= today)
    }

    /// Whether the window's dates move from year to year.
    pub fn moves(self) -> bool {
        matches!(self, Holiday::LunarNewYear | Holiday::Easter)
    }

    pub fn name(self) -> String {
        match self {
            Holiday::Christmas => gettext("Christmas"),
            Holiday::NewYear => gettext("New Year"),
            Holiday::LunarNewYear => gettext("Lunar New Year"),
            Holiday::Valentines => gettext("Valentine's Day"),
            Holiday::Easter => gettext("Easter"),
            Holiday::Halloween => gettext("Halloween"),
        }
    }

    /// The greeting over the empty reading pane.
    pub fn greeting(self) -> String {
        match self {
            Holiday::Christmas => gettext("Merry Christmas"),
            Holiday::NewYear => gettext("Happy New Year"),
            Holiday::LunarNewYear => gettext("Happy Lunar New Year"),
            Holiday::Valentines => gettext("Happy Valentine's Day"),
            Holiday::Easter => gettext("Happy Easter"),
            Holiday::Halloween => gettext("Happy Halloween"),
        }
    }

    /// The line over an empty inbox.
    pub fn all_caught_up(self) -> String {
        match self {
            Holiday::Christmas => gettext("All caught up for Christmas"),
            Holiday::NewYear => gettext("A clean start for the new year"),
            Holiday::LunarNewYear => gettext("All caught up. Good fortune!"),
            Holiday::Valentines => gettext("All caught up. Go see someone you love"),
            Holiday::Easter => gettext("All caught up. Go find some eggs"),
            Holiday::Halloween => gettext("All caught up. Nothing scary in here"),
        }
    }

    /// The toast on a holiday's first day.
    pub fn toast(self) -> String {
        let greeting = self.greeting();
        fill(
            &gettext("{greeting} from Penguin Mail"),
            &[("greeting", greeting.as_str())],
        )
    }
}

/// The holiday that dresses the window on `today`, among those `wanted`
/// accepts.
pub fn active(today: NaiveDate, wanted: impl Fn(Holiday) -> bool) -> Option<Holiday> {
    Holiday::PRIORITY
        .into_iter()
        .find(|&holiday| wanted(holiday) && holiday.year_of(today).is_some())
}

/// The preferences under Seasonal Touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seasonal {
    /// The dressed-up penguin in the sidebar's corner and the greeting.
    pub touches: bool,
    /// The season's accent in place of the desktop's.
    pub colour: bool,
    /// Snow, confetti, lanterns and the rest moving.
    pub motion: bool,
    /// Holidays the person switched off.
    pub off: BTreeSet<Holiday>,
    /// The year of each holiday's window that the greeting last showed.
    pub greeted: BTreeMap<Holiday, i32>,
}

impl Default for Seasonal {
    fn default() -> Self {
        Seasonal {
            touches: true,
            colour: true,
            motion: true,
            off: BTreeSet::new(),
            greeted: BTreeMap::new(),
        }
    }
}

/// One change to [`Seasonal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeasonalChange {
    Touches(bool),
    Colour(bool),
    Motion(bool),
    Holiday(Holiday, bool),
    Greeted(Holiday, i32),
}

impl SeasonalChange {
    pub fn apply_to(self, seasonal: &mut Seasonal) {
        match self {
            SeasonalChange::Touches(on) => seasonal.touches = on,
            SeasonalChange::Colour(on) => seasonal.colour = on,
            SeasonalChange::Motion(on) => seasonal.motion = on,
            SeasonalChange::Holiday(holiday, on) => {
                if on {
                    seasonal.off.remove(&holiday);
                } else {
                    seasonal.off.insert(holiday);
                }
            }
            SeasonalChange::Greeted(holiday, year) => {
                seasonal.greeted.insert(holiday, year);
            }
        }
    }
}

impl Seasonal {
    /// The holiday dressing the window on `today`, if any.
    pub fn today(&self, today: NaiveDate) -> Option<Holiday> {
        if !self.touches {
            return None;
        }
        active(today, |holiday| !self.off.contains(&holiday))
    }

    /// Whether the greeting is still owed for `holiday` on `today`: once
    /// per holiday per year of its window.
    pub fn greeting_due(&self, holiday: Holiday, today: NaiveDate) -> bool {
        match holiday.year_of(today) {
            Some(year) => self.touches && self.greeted.get(&holiday) != Some(&year),
            None => false,
        }
    }

    /// The change that records the greeting as shown on `today`.
    pub fn greeted(holiday: Holiday, today: NaiveDate) -> Option<SeasonalChange> {
        holiday
            .year_of(today)
            .map(|year| SeasonalChange::Greeted(holiday, year))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u32, date: u32) -> NaiveDate {
        day(year, month, date)
    }

    fn today(date: NaiveDate) -> Option<Holiday> {
        active(date, |_| true)
    }

    #[test]
    fn easter_follows_the_computus() {
        for (year, month, date) in [
            (2000, 4, 23),
            (2019, 4, 21),
            (2024, 3, 31),
            (2025, 4, 20),
            (2026, 4, 5),
            (2027, 3, 28),
            (2038, 4, 25),
            (2045, 4, 9),
        ] {
            assert_eq!(easter_sunday(year), d(year, month, date), "{year}");
        }
    }

    #[test]
    fn easter_runs_from_palm_sunday_to_easter_monday() {
        assert_eq!(today(d(2027, 3, 20)), None);
        assert_eq!(today(d(2027, 3, 21)), Some(Holiday::Easter));
        assert_eq!(today(d(2027, 3, 29)), Some(Holiday::Easter));
        assert_eq!(today(d(2027, 3, 30)), None);
        // A late Easter crosses into April, an early one stays in March.
        assert_eq!(today(d(2038, 4, 26)), Some(Holiday::Easter));
        assert_eq!(today(d(2024, 3, 24)), Some(Holiday::Easter));
    }

    #[test]
    fn fixed_windows_include_their_first_and_last_day() {
        for (date, holiday) in [
            (d(2026, 11, 30), None),
            (d(2026, 12, 1), Some(Holiday::Christmas)),
            (d(2026, 12, 26), Some(Holiday::Christmas)),
            (d(2026, 12, 27), Some(Holiday::NewYear)),
            (d(2027, 1, 1), Some(Holiday::NewYear)),
            (d(2027, 1, 2), Some(Holiday::NewYear)),
            (d(2027, 1, 3), None),
            (d(2026, 2, 11), None),
            (d(2026, 2, 12), Some(Holiday::Valentines)),
            (d(2026, 2, 14), Some(Holiday::Valentines)),
            (d(2026, 10, 24), None),
            (d(2026, 10, 25), Some(Holiday::Halloween)),
            (d(2026, 10, 31), Some(Holiday::Halloween)),
            (d(2026, 11, 1), None),
        ] {
            assert_eq!(today(date), holiday, "{date}");
        }
    }

    #[test]
    fn lunar_new_year_runs_three_days_before_to_seven_after() {
        // First day 6 Feb 2027.
        assert_eq!(today(d(2027, 2, 2)), None);
        assert_eq!(today(d(2027, 2, 3)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2027, 2, 11)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2027, 2, 13)), Some(Holiday::Valentines));
        assert_eq!(today(d(2027, 2, 14)), Some(Holiday::Valentines));
        assert_eq!(today(d(2027, 2, 15)), None);
        // First day 22 Jan 2042 and 19 Feb 2034, the table's extremes.
        assert_eq!(today(d(2042, 1, 19)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2034, 2, 26)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2034, 2, 27)), None);
    }

    #[test]
    fn valentines_takes_the_overlap_with_lunar_new_year() {
        // 10 Feb 2024 was the first day: 12 to 14 Feb are Valentine's.
        assert_eq!(today(d(2024, 2, 11)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2024, 2, 12)), Some(Holiday::Valentines));
        assert_eq!(today(d(2024, 2, 15)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2024, 2, 17)), Some(Holiday::LunarNewYear));
        assert_eq!(today(d(2024, 2, 18)), None);
    }

    #[test]
    fn a_switched_off_holiday_never_shows_and_lets_the_next_one_through() {
        assert_eq!(
            active(d(2024, 2, 13), |h| h != Holiday::Valentines),
            Some(Holiday::LunarNewYear)
        );
        assert_eq!(active(d(2026, 12, 25), |h| h != Holiday::Christmas), None);
    }

    #[test]
    fn past_the_lunar_table_nothing_shows() {
        assert_eq!(lunar_new_year(2046), None);
        assert_eq!(today(d(2046, 1, 30)), None);
    }

    #[test]
    fn the_table_matches_the_moon_to_within_the_spring_range() {
        for (year, month, date) in LUNAR_NEW_YEAR {
            let first = d(year, month, date);
            assert!((d(year, 1, 21)..=d(year, 2, 20)).contains(&first), "{year}");
        }
    }

    #[test]
    fn the_greeting_is_due_once_per_holiday_per_year() {
        let mut seasonal = Seasonal::default();
        let first_day = d(2026, 12, 1);
        assert!(seasonal.greeting_due(Holiday::Christmas, first_day));
        SeasonalChange::Greeted(Holiday::Christmas, 2026).apply_to(&mut seasonal);
        assert!(!seasonal.greeting_due(Holiday::Christmas, d(2026, 12, 2)));
        assert!(seasonal.greeting_due(Holiday::Christmas, d(2027, 12, 3)));
        // An outside day owes nothing.
        assert!(!seasonal.greeting_due(Holiday::Christmas, d(2026, 7, 1)));
    }

    #[test]
    fn new_years_january_days_belong_to_the_year_before() {
        let mut seasonal = Seasonal::default();
        assert_eq!(Holiday::NewYear.year_of(d(2027, 1, 1)), Some(2026));
        SeasonalChange::Greeted(Holiday::NewYear, 2026).apply_to(&mut seasonal);
        assert!(!seasonal.greeting_due(Holiday::NewYear, d(2027, 1, 1)));
        assert!(seasonal.greeting_due(Holiday::NewYear, d(2027, 12, 27)));
    }

    #[test]
    fn the_greeting_marker_records_the_windows_year() {
        let change = Seasonal::greeted(Holiday::NewYear, d(2027, 1, 2));
        assert_eq!(
            change,
            Some(SeasonalChange::Greeted(Holiday::NewYear, 2026))
        );
        assert_eq!(Seasonal::greeted(Holiday::Easter, d(2027, 7, 1)), None);
    }

    #[test]
    fn touches_off_shows_no_season_and_owes_no_greeting() {
        let mut seasonal = Seasonal::default();
        SeasonalChange::Touches(false).apply_to(&mut seasonal);
        assert_eq!(seasonal.today(d(2026, 12, 25)), None);
        assert!(!seasonal.greeting_due(Holiday::Christmas, d(2026, 12, 25)));
    }

    #[test]
    fn holiday_switches_hide_their_season() {
        let mut seasonal = Seasonal::default();
        assert_eq!(seasonal.today(d(2026, 10, 28)), Some(Holiday::Halloween));
        SeasonalChange::Holiday(Holiday::Halloween, false).apply_to(&mut seasonal);
        assert_eq!(seasonal.today(d(2026, 10, 28)), None);
        assert_eq!(seasonal.today(d(2026, 12, 25)), Some(Holiday::Christmas));
        SeasonalChange::Holiday(Holiday::Halloween, true).apply_to(&mut seasonal);
        assert_eq!(seasonal.today(d(2026, 10, 28)), Some(Holiday::Halloween));
    }

    #[test]
    fn the_next_window_is_this_years_until_it_ends() {
        let (from, to) = Holiday::Easter.next_window(d(2027, 3, 29)).unwrap();
        assert_eq!((from, to), (d(2027, 3, 21), d(2027, 3, 29)));
        let (from, _) = Holiday::Easter.next_window(d(2027, 3, 30)).unwrap();
        assert_eq!(from, d(2028, 4, 9));
        let (from, to) = Holiday::NewYear.next_window(d(2027, 1, 1)).unwrap();
        assert_eq!((from, to), (d(2026, 12, 27), d(2027, 1, 2)));
    }

    #[test]
    fn the_preferences_survive_the_settings_file() {
        use crate::settings::{Change, Effect, Effects, Settings};
        let before: Settings = toml::from_str("").unwrap();
        assert!(before.seasonal.touches && before.seasonal.colour && before.seasonal.motion);
        let mut after = before.clone();
        for change in [
            SeasonalChange::Colour(false),
            SeasonalChange::Motion(false),
            SeasonalChange::Holiday(Holiday::Easter, false),
            SeasonalChange::Greeted(Holiday::NewYear, 2026),
        ] {
            Change::Seasonal(change).apply_to(&mut after);
        }
        let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
        assert_eq!(saved, after);
        assert!(saved.seasonal.off.contains(&Holiday::Easter));
        assert_eq!(saved.seasonal.greeted.get(&Holiday::NewYear), Some(&2026));
        assert_eq!(
            Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
            vec![Effect::Seasonal]
        );
    }

    #[test]
    fn keys_round_trip() {
        for holiday in Holiday::ALL {
            assert_eq!(Holiday::from_key(holiday.key()), Some(holiday));
        }
        assert_eq!(Holiday::from_key("diwali"), None);
    }
}
