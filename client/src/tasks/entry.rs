//! Reading what the person typed in the entry: a day, a time and a
//! `#list`. What was read shows as chips under the entry.
//!
//! A word counts only as a whole word, and only the last day, the last time
//! and the last `#list` in the text count. "Read Friday Night Lights
//! tomorrow" is due tomorrow and keeps its title.

use chrono::{Datelike, Days, NaiveDate, NaiveTime, Weekday};
use mailrs_domain::translate::{date_locale, gettext};
use mailrs_store::tasks::List;

/// What the entry held.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    /// The text left once what was read is taken out.
    pub title: String,
    pub due: Option<NaiveDate>,
    pub remind: Option<NaiveTime>,
    /// The id of the list `#name` picked.
    pub list: Option<i64>,
}

/// Which way round a numeric date is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    DayMonthYear,
    MonthDayYear,
    YearMonthDay,
}

/// The words the entry understands in one language.
pub struct Words {
    weekdays: Vec<(String, Weekday)>,
    today: Vec<String>,
    tomorrow: Vec<String>,
    /// What stands before and after the number of "in 3 days".
    in_days: Vec<(Vec<String>, Vec<String>)>,
    order: Order,
}

const ALL_DAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

impl Words {
    /// The person's language, then English.
    pub fn current() -> Words {
        let locale = date_locale();
        let sample = NaiveDate::from_ymd_opt(2001, 2, 3).expect("a real date");
        let numeric = sample.format_localized("%x", locale).to_string();
        Words::new(
            |day| {
                // 2026-12-07 is a Monday.
                let date = NaiveDate::from_ymd_opt(2026, 12, 7).expect("a real date")
                    + Days::new(u64::from(day.num_days_from_monday()));
                date.format_localized("%A", locale).to_string()
            },
            [gettext("today"), "today".into()],
            [gettext("tomorrow"), "tomorrow".into()],
            [
                gettext("in {count} days"),
                "in {count} days".into(),
                "in {count} day".into(),
            ],
            order_of(&numeric),
        )
    }

    /// English only, in the day-month-year order.
    pub fn english() -> Words {
        Words::new(
            |day| day.to_string(),
            ["today".into(), "today".into()],
            ["tomorrow".into(), "tomorrow".into()],
            [
                "in {count} days".into(),
                "in {count} days".into(),
                "in {count} day".into(),
            ],
            Order::DayMonthYear,
        )
    }

    fn new(
        weekday: impl Fn(Weekday) -> String,
        today: [String; 2],
        tomorrow: [String; 2],
        in_days: [String; 3],
        order: Order,
    ) -> Words {
        let english = |d: Weekday| match d {
            Weekday::Mon => "monday",
            Weekday::Tue => "tuesday",
            Weekday::Wed => "wednesday",
            Weekday::Thu => "thursday",
            Weekday::Fri => "friday",
            Weekday::Sat => "saturday",
            Weekday::Sun => "sunday",
        };
        let mut weekdays = Vec::new();
        for day in ALL_DAYS {
            weekdays.push((weekday(day).to_lowercase(), day));
            weekdays.push((english(day).to_string(), day));
        }
        let split = |template: &String| {
            let (before, after) = template.to_lowercase().split_once("{count}").map_or_else(
                || (String::new(), String::new()),
                |(b, a)| (b.to_string(), a.to_string()),
            );
            let words = |s: String| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
            (words(before), words(after))
        };
        Words {
            weekdays,
            today: today.map(|w| w.to_lowercase()).to_vec(),
            tomorrow: tomorrow.map(|w| w.to_lowercase()).to_vec(),
            in_days: in_days.iter().map(split).collect(),
            order,
        }
    }
}

/// The order of the three numbers in the locale's short date of 2001-02-03.
fn order_of(text: &str) -> Order {
    let numbers: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .collect();
    let kind = |n: &&str| match *n {
        "2001" | "01" => 'y',
        "02" | "2" => 'm',
        _ => 'd',
    };
    match numbers.iter().map(kind).collect::<String>().as_str() {
        "mdy" => Order::MonthDayYear,
        "ymd" => Order::YearMonthDay,
        _ => Order::DayMonthYear,
    }
}

/// Lowercase with the accents of Latin letters taken off, so "Café" and
/// "cafe" match.
// shortcut: Latin letters only, add a table row when a list name in another script needs it.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(|c| c.to_lowercase())
        .flat_map(|c| {
            let plain = match c {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => "a",
                'ç' | 'ć' | 'č' => "c",
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' => "e",
                'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
                'ñ' | 'ń' => "n",
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => "o",
                'ù' | 'ú' | 'û' | 'ü' | 'ū' => "u",
                'ý' | 'ÿ' => "y",
                'š' | 'ś' => "s",
                'ž' | 'ź' | 'ż' => "z",
                'ß' => "ss",
                other => return other.to_string().chars().collect::<Vec<_>>(),
            };
            plain.chars().collect()
        })
        .collect()
}

/// What `text` held, in the person's language and English.
pub fn read(text: &str, today: NaiveDate, lists: &[List]) -> Entry {
    read_with(text, today, lists, &Words::current())
}

/// A word with the marks that end a sentence taken off its end.
fn bare(token: &str) -> String {
    token
        .trim_end_matches([',', '.', ';', '!', '?'])
        .to_lowercase()
}

/// A day or a time found in the tokens: where it starts, how many tokens
/// it takes, and what it says.
struct Found<T> {
    at: usize,
    len: usize,
    value: T,
}

fn day_at(words: &Words, tokens: &[&str], at: usize, today: NaiveDate) -> Option<Found<NaiveDate>> {
    let word = bare(tokens[at]);
    let one = |value| Some(Found { at, len: 1, value });
    if words.today.contains(&word) {
        return one(today);
    }
    if words.tomorrow.contains(&word) {
        return one(today.checked_add_days(Days::new(1))?);
    }
    if let Some((_, weekday)) = words.weekdays.iter().find(|(name, _)| *name == word) {
        let ahead =
            (weekday.num_days_from_monday() + 7 - today.weekday().num_days_from_monday()) % 7;
        let ahead = if ahead == 0 { 7 } else { ahead };
        return one(today.checked_add_days(Days::new(u64::from(ahead)))?);
    }
    if let Some(date) = numeric_day(tokens[at], words.order, today) {
        return one(date);
    }
    for (before, after) in &words.in_days {
        let len = before.len() + 1 + after.len();
        let Some(span) = tokens.get(at..at + len) else {
            continue;
        };
        let fits = span[..before.len()]
            .iter()
            .zip(before)
            .all(|(t, w)| bare(t) == *w)
            && span[before.len() + 1..]
                .iter()
                .zip(after)
                .all(|(t, w)| bare(t) == *w);
        let count = span[before.len()].parse::<u64>().ok().filter(|n| *n <= 999);
        if let (true, Some(count)) = (fits, count) {
            return Some(Found {
                at,
                len,
                value: today.checked_add_days(Days::new(count))?,
            });
        }
    }
    None
}

/// "3/12", "3.12.", "3.12.2026" or "2026-12-03", in the locale's order. Two
/// numbers alone are a date only with a slash or a closing dot, so "3.5 kg"
/// and "pages 10-12" stay words.
fn numeric_day(token: &str, order: Order, today: NaiveDate) -> Option<NaiveDate> {
    let word = token.trim_end_matches([',', ';', '!', '?']);
    let closed = word.ends_with('.');
    let parts: Vec<&str> = word
        .trim_end_matches(['/', '.', '-'])
        .split(['/', '.', '-'])
        .collect();
    if !(2..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if parts.len() == 2 && !word.contains('/') && !(closed && word.matches('.').count() == 2) {
        return None;
    }
    let n = |i: usize| parts.get(i).and_then(|p| p.parse::<i32>().ok());
    let iso = parts.len() == 3 && parts[0].len() == 4;
    let (year, month, day) = match (iso, order) {
        (true, _) | (_, Order::YearMonthDay) if parts.len() == 3 => (n(0), n(1)?, n(2)?),
        (_, Order::MonthDayYear | Order::YearMonthDay) => (n(2), n(0)?, n(1)?),
        _ => (n(2), n(1)?, n(0)?),
    };
    let (month, day) = (u32::try_from(month).ok()?, u32::try_from(day).ok()?);
    if let Some(year) = year {
        return NaiveDate::from_ymd_opt(year, month, day).filter(|_| (1000..=9999).contains(&year));
    }
    // With no year, the next such day from today on.
    NaiveDate::from_ymd_opt(today.year(), month, day)
        .filter(|d| *d >= today)
        .or_else(|| NaiveDate::from_ymd_opt(today.year() + 1, month, day))
}

fn time_at(token: &str) -> Option<NaiveTime> {
    let (hour, minute) = bare(token)
        .split_once(':')
        .map(|(h, m)| (h.to_string(), m.to_string()))?;
    if hour.is_empty() || hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(hour.parse().ok()?, minute.parse().ok()?, 0)
}

fn list_at(token: &str, lists: &[List]) -> Option<i64> {
    let name = fold(bare(token).strip_prefix('#')?);
    if name.is_empty() {
        return None;
    }
    lists
        .iter()
        .find(|l| fold(&l.name).starts_with(&name))
        .map(|l| l.id)
}

/// [`read`] with the words of one language.
pub fn read_with(text: &str, today: NaiveDate, lists: &[List], words: &Words) -> Entry {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut taken = vec![false; tokens.len()];
    let mut entry = Entry::default();
    let mut day = None;
    let mut time = None;
    let mut list = None;
    for at in 0..tokens.len() {
        if let Some(found) = day_at(words, &tokens, at, today) {
            day = Some(found);
        }
        if let Some(value) = time_at(tokens[at]) {
            time = Some(Found { at, len: 1, value });
        }
        if let Some(value) = list_at(tokens[at], lists) {
            list = Some(Found { at, len: 1, value });
        }
    }
    for (at, len) in [
        day.as_ref().map(|f| (f.at, f.len)),
        time.as_ref().map(|f| (f.at, f.len)),
        list.as_ref().map(|f| (f.at, f.len)),
    ]
    .into_iter()
    .flatten()
    {
        taken[at..at + len].fill(true);
    }
    entry.due = day.map(|f| f.value);
    entry.remind = time.map(|f| f.value);
    entry.list = list.map(|f| f.value);
    let title = tokens
        .iter()
        .zip(&taken)
        .filter(|(_, taken)| !**taken)
        .map(|(t, _)| *t)
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        // Only a day or a list was typed: that is the task's name.
        entry = Entry {
            title: tokens.join(" "),
            ..Entry::default()
        };
    } else {
        entry.title = title;
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        // Wednesday 2 December 2026.
        NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
    }

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn lists() -> Vec<List> {
        ["Personal", "Work", "Café"]
            .iter()
            .enumerate()
            .map(|(i, name)| List {
                id: i as i64 + 1,
                name: (*name).into(),
                color: "#3584e4".into(),
                position: i as i64,
            })
            .collect()
    }

    fn read(text: &str) -> Entry {
        read_with(text, today(), &lists(), &Words::english())
    }

    #[test]
    fn today_and_tomorrow_are_read() {
        assert_eq!(read("Call the bank today").due, Some(day(12, 2)));
        assert_eq!(read("Call the bank tomorrow").due, Some(day(12, 3)));
        assert_eq!(read("Call the bank tomorrow").title, "Call the bank");
    }

    #[test]
    fn a_weekday_is_the_next_one_and_today_s_name_means_next_week() {
        assert_eq!(read("Call Friday").due, Some(day(12, 4)));
        assert_eq!(read("Call Monday").due, Some(day(12, 7)));
        assert_eq!(read("Call Wednesday").due, Some(day(12, 9)));
    }

    #[test]
    fn in_some_days_is_counted_from_today() {
        let found = read("Renew the permit in 10 days");
        assert_eq!(found.due, Some(day(12, 12)));
        assert_eq!(found.title, "Renew the permit");
        assert_eq!(read("Pick up in 1 day").due, Some(day(12, 3)));
    }

    #[test]
    fn a_date_is_read_in_the_locale_s_order() {
        assert_eq!(read("Pay rent 3/12").due, Some(day(12, 3)));
        let american = Words {
            order: Order::MonthDayYear,
            ..Words::english()
        };
        assert_eq!(
            read_with("Pay rent 12/3", today(), &[], &american).due,
            Some(day(12, 3))
        );
        assert_eq!(
            read("Pay rent 3.12.2027").due,
            NaiveDate::from_ymd_opt(2027, 12, 3)
        );
        assert_eq!(
            read("Pay rent 2027-01-05").due,
            NaiveDate::from_ymd_opt(2027, 1, 5)
        );
    }

    #[test]
    fn amounts_and_ranges_are_not_dates() {
        for text in ["Buy 3.5 kg of flour", "Read pages 10-12", "Install 1.1.2"] {
            let found = read(text);
            assert_eq!((found.title.as_str(), found.due), (text, None));
        }
        assert_eq!(read("Pay rent 3.12.").due, Some(day(12, 3)));
    }

    #[test]
    fn a_short_date_is_month_first_where_the_year_comes_first() {
        let japanese = Words {
            order: Order::YearMonthDay,
            ..Words::english()
        };
        assert_eq!(
            read_with("Pay rent 12/3", today(), &[], &japanese).due,
            Some(day(12, 3))
        );
    }

    #[test]
    fn a_date_with_no_year_that_has_passed_means_next_year() {
        assert_eq!(read("Renew 1/3").due, NaiveDate::from_ymd_opt(2027, 3, 1));
    }

    #[test]
    fn a_time_makes_a_reminder() {
        let found = read("Call the bank 10:00");
        assert_eq!(found.remind, NaiveTime::from_hms_opt(10, 0, 0));
        assert_eq!(found.title, "Call the bank");
        assert_eq!(read("Call 9:30").remind, NaiveTime::from_hms_opt(9, 30, 0));
        assert_eq!(read("Call 25:00").remind, None);
    }

    #[test]
    fn a_hash_name_matches_a_list_by_its_start_ignoring_case_and_accents() {
        assert_eq!(read("Call #wor").list, Some(2));
        assert_eq!(read("Call #CAFE").list, Some(3));
        let none = read("Call #nothing");
        assert_eq!(none.list, None);
        assert_eq!(none.title, "Call #nothing");
    }

    #[test]
    fn the_whole_entry_reads_together() {
        let found = read("Call the bank Friday 10:00 #work");
        assert_eq!(
            found,
            Entry {
                title: "Call the bank".into(),
                due: Some(day(12, 4)),
                remind: NaiveTime::from_hms_opt(10, 0, 0),
                list: Some(2),
            }
        );
    }

    #[test]
    fn a_word_inside_a_longer_word_is_not_a_day() {
        assert_eq!(read("Fix the todayish bug").due, None);
        assert_eq!(read("Plan Fridays").due, None);
    }

    #[test]
    fn only_the_last_day_counts() {
        let found = read("Read Friday Night Lights tomorrow");
        assert_eq!(found.due, Some(day(12, 3)));
        assert_eq!(found.title, "Read Friday Night Lights");
    }

    #[test]
    fn a_day_alone_stays_as_the_title() {
        let found = read("tomorrow");
        assert_eq!((found.title.as_str(), found.due), ("tomorrow", None));
    }

    #[test]
    fn the_accents_fold() {
        assert_eq!(fold("Água Çá"), "agua ca");
    }
}
