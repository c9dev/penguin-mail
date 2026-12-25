//! What a season says and which colors it wears: the words over an empty
//! pane, the greeting, the accent, and the Seasonal Touches rows of
//! Settings.

use std::sync::Mutex;

use chrono::{Datelike, Local, NaiveDate};
use mailrs_domain::translate::{date_locale, fill, gettext};

use super::{Holiday, Seasonal, SeasonalChange};
use crate::preferences::pane::{Group, Row};

/// A date to treat as today, for checking the art out of season. Read
/// only by debug builds and by the demo.
static FORCED: Mutex<Option<NaiveDate>> = Mutex::new(None);

fn forced(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

/// Reads `PENGUIN_MAIL_TODAY` (`YYYY-MM-DD`) as the app starts, in a debug
/// build or the demo.
pub fn init(demo: bool) {
    let named = (demo || cfg!(debug_assertions))
        .then(|| std::env::var("PENGUIN_MAIL_TODAY").ok())
        .flatten()
        .and_then(|text| forced(&text));
    *FORCED.lock().expect("nothing panics while it holds this") = named;
}

/// Today's local date.
pub fn today() -> NaiveDate {
    let named = *FORCED.lock().expect("nothing panics while it holds this");
    named.unwrap_or_else(|| Local::now().date_naive())
}

/// A season's accent, as `#rrggbb`. The accents are libadwaita's own red,
/// blue, pink, green and purple. `fill` holds white text; `text` is the
/// accent as a text color, on a light window and on a dark one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    pub accent: &'static str,
    pub fill: &'static str,
    pub text: &'static str,
    pub dark_text: &'static str,
}

impl Holiday {
    pub fn accent(self) -> Accent {
        let (accent, fill, text, dark_text) = match self {
            Holiday::Christmas | Holiday::LunarNewYear => {
                ("#e62d42", "#c01c28", "#a91527", "#ff8492")
            }
            Holiday::NewYear => ("#3584e4", "#1c71d8", "#1859a9", "#87b7ef"),
            Holiday::Valentines => ("#d56199", "#b3417a", "#9a336a", "#f29ac4"),
            Holiday::Easter => ("#3a944a", "#2b7a39", "#236735", "#6fcf7f"),
            Holiday::Halloween => ("#9141ac", "#813d9c", "#7a3592", "#ca91e1"),
        };
        Accent {
            accent,
            fill,
            text,
            dark_text,
        }
    }
}

/// The two empty pages a season replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The reading pane with nothing open.
    Reading,
    /// An inbox with nothing in it.
    Zero,
}

/// The words under a scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageWords {
    pub heading: String,
    pub line: String,
}

impl Page {
    pub fn words(self, holiday: Holiday) -> PageWords {
        match self {
            Page::Reading => PageWords {
                heading: holiday.greeting(),
                line: gettext("Pick a conversation to read it."),
            },
            Page::Zero => PageWords {
                heading: holiday.all_caught_up(),
                line: gettext("Nothing new in your inboxes."),
            },
        }
    }
}

/// Whether an empty list with this title is an inbox with nothing in it,
/// the only empty list a season dresses.
pub fn is_inbox_zero(title: &str) -> bool {
    title == gettext("Inbox Zero")
}

/// The word on the greeting's button, which switches Seasonal Touches off.
pub fn turn_off() -> String {
    gettext("Turn Off")
}

/// The keys of the three switches, and what a holiday's own begins with.
const TOUCHES: &str = "seasonal-touches";
const COLOR: &str = "seasonal-color";
const MOTION: &str = "seasonal-motion";
const HOLIDAY: &str = "seasonal-holiday.";

/// The Seasonal Touches switches. Nothing below the first one matters
/// while it is off.
pub fn switches(seasonal: &Seasonal) -> Group {
    let row = |key: &str, title: String, line: String, on: bool, enabled: bool| Row::Switch {
        key: key.into(),
        title,
        line: Some(line),
        on,
        enabled,
    };
    Group {
        title: Some(gettext("Seasonal Touches")),
        description: Some(gettext(
            "The penguin dresses up for a few days around each holiday. Your mail and what you send never change.",
        )),
        rows: vec![
            row(
                TOUCHES,
                gettext("Seasonal Touches"),
                gettext("The dressed-up penguin, the season's color and a greeting"),
                seasonal.touches,
                true,
            ),
            row(
                COLOR,
                gettext("Use the Season's Color"),
                gettext("Off keeps your own accent color all year"),
                seasonal.colour,
                seasonal.touches,
            ),
            row(
                MOTION,
                gettext("Moving Decorations"),
                gettext(
                    "Snow, confetti and lanterns. Always still when the system asks for less motion",
                ),
                seasonal.motion,
                seasonal.touches,
            ),
        ],
    }
}

/// One holiday's tile in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub holiday: Holiday,
    /// The key of its switch, for `pane::switch_change`.
    pub key: String,
    pub name: String,
    pub dates: String,
    pub on: bool,
}

/// The holidays under the switches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tiles {
    pub title: String,
    pub description: String,
    pub tiles: Vec<Tile>,
    pub enabled: bool,
}

pub fn holidays(seasonal: &Seasonal, today: NaiveDate) -> Tiles {
    Tiles {
        title: gettext("Holidays"),
        description: gettext(
            "Dates follow each year's calendar. Turn off the ones you don't celebrate.",
        ),
        tiles: Holiday::ALL
            .into_iter()
            .map(|holiday| Tile {
                holiday,
                key: format!("{HOLIDAY}{}", holiday.key()),
                name: holiday.name(),
                dates: dates(holiday, today),
                on: !seasonal.off.contains(&holiday),
            })
            .collect(),
        enabled: seasonal.touches,
    }
}

/// The change a Seasonal Touches switch makes, or none for another key.
pub fn switched(key: &str, on: bool) -> Option<SeasonalChange> {
    if let Some(name) = key.strip_prefix(HOLIDAY) {
        return Some(SeasonalChange::Holiday(Holiday::from_key(name)?, on));
    }
    match key {
        TOUCHES => Some(SeasonalChange::Touches(on)),
        COLOR => Some(SeasonalChange::Colour(on)),
        MOTION => Some(SeasonalChange::Motion(on)),
        _ => None,
    }
}

/// "1 to 26 Dec", or with the year for a holiday whose dates move.
pub fn dates(holiday: Holiday, today: NaiveDate) -> String {
    let Some((from, to)) = holiday.next_window(today) else {
        return String::new();
    };
    let shown = |date: NaiveDate, pattern: &str| {
        date.format_localized(pattern, date_locale()).to_string()
    };
    let first = if from.month() == to.month() {
        shown(from, "%-d")
    } else {
        shown(from, "%-d %b")
    };
    let last = shown(to, "%-d %b");
    let range = fill(
        &gettext("{from} to {to}"),
        &[("from", first.as_str()), ("to", last.as_str())],
    );
    if holiday.moves() {
        let year = to.year().to_string();
        fill(
            &gettext("{dates} {year}"),
            &[("dates", range.as_str()), ("year", year.as_str())],
        )
    } else {
        range
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn december() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()
    }

    #[test]
    fn a_forced_date_must_read_as_a_calendar_day() {
        assert_eq!(forced("2026-12-25"), NaiveDate::from_ymd_opt(2026, 12, 25));
        assert_eq!(forced("tomorrow"), None);
    }

    #[test]
    fn dates_read_as_a_range_with_the_year_only_for_moving_holidays() {
        mailrs_domain::translate::set_date_locale("en_US");
        let dates = |holiday| dates(holiday, december());
        assert_eq!(dates(Holiday::Christmas), "1 to 26 Dec");
        assert_eq!(dates(Holiday::NewYear), "27 Dec to 2 Jan");
        assert_eq!(dates(Holiday::Easter), "21 to 29 Mar 2027");
        assert_eq!(dates(Holiday::LunarNewYear), "3 to 13 Feb 2027");
    }

    #[test]
    fn the_first_switch_turns_everything_below_it_off() {
        let on = Seasonal::default();
        let off = Seasonal {
            touches: false,
            ..Seasonal::default()
        };
        let enabled = |seasonal: &Seasonal| -> Vec<bool> {
            switches(seasonal)
                .rows
                .iter()
                .map(|row| matches!(row, Row::Switch { enabled: true, .. }))
                .collect()
        };
        assert_eq!(enabled(&on), [true, true, true]);
        assert_eq!(enabled(&off), [true, false, false]);
        assert!(holidays(&on, december()).enabled);
        assert!(!holidays(&off, december()).enabled);
    }

    #[test]
    fn every_switch_changes_what_its_row_shows() {
        let mut seasonal = Seasonal::default();
        for row in switches(&seasonal).rows {
            switched(row.key(), false).unwrap().apply_to(&mut seasonal);
        }
        for tile in holidays(&seasonal, december()).tiles {
            assert!(tile.on);
            switched(&tile.key, false).unwrap().apply_to(&mut seasonal);
        }
        assert!(!seasonal.touches && !seasonal.colour && !seasonal.motion);
        assert!(holidays(&seasonal, december()).tiles.iter().all(|t| !t.on));
        assert_eq!(switched("seasonal-holiday.diwali", true), None);
        assert_eq!(switched("threading", true), None);
    }

    #[test]
    fn an_empty_pane_greets_and_an_empty_inbox_says_so() {
        let reading = Page::Reading.words(Holiday::Christmas);
        assert_eq!(reading.heading, "Merry Christmas");
        assert_eq!(reading.line, "Pick a conversation to read it.");
        let zero = Page::Zero.words(Holiday::Halloween);
        assert_eq!(zero.heading, "All caught up. Nothing scary in here");
        assert_eq!(zero.line, "Nothing new in your inboxes.");
    }
}
