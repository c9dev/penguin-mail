//! Text for the UI: dates, sizes, initials, and colours.
//!
//! A date pattern is translated whole, so a language that puts the time
//! before the day can. The weekday and month names that `%A`, `%a`, `%B`
//! and `%b` stand for come in the language of the catalogue the interface
//! reads its words from, so one date never mixes two languages.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};
use mailrs_domain::invitation::When;
use mailrs_domain::translate::{date_locale, fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};

/// Accent colours from the libadwaita palette.
pub const PALETTE: [&str; 9] = [
    "#3584e4", "#2190a4", "#3a944a", "#c88800", "#ed5b00", "#e62d42", "#d56199", "#9141ac",
    "#6f8396",
];

/// `None` for 0, which a message with no Date header carries: it is no
/// date at all, not the start of 1970.
pub fn local(ts: EpochMillis) -> Option<DateTime<Local>> {
    if ts == 0 {
        return None;
    }
    Local.timestamp_millis_opt(ts).single()
}

/// A short date for list rows: the time today, then "Yesterday", then the
/// weekday for the past week, then day and month, then the full date for
/// earlier years. A date still to come goes the same way forwards, from
/// "Tomorrow" to the weekday for the coming week.
pub fn relative_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    let Some(when) = local(ts) else {
        return String::new();
    };
    let days = (now.date_naive() - when.date_naive()).num_days();
    // A Send Later row carries a date still to come, which reads forwards
    // the way the past reads backwards.
    let pattern = match days {
        0 => gettext("%H:%M"),
        1 => return gettext("Yesterday"),
        -1 => return gettext("Tomorrow"),
        2..=6 | -6..=-2 => gettext("%A"),
        _ if when.year() == now.year() => gettext("%-d %b"),
        _ => gettext("%Y-%m-%d"),
    };
    when.format_localized(&pattern, date_locale()).to_string()
}

/// A date for message headers: "Today at 10:12", "Yesterday at 14:50",
/// "Fri 18 Sep at 08:50", or "3 Sep 2024" for earlier years. A queued
/// message carries a date still to come: "Tomorrow at 08:00", "Tue 22 Sep
/// at 08:00", or "4 Jan 2027 at 08:00", which keeps its hour because the
/// hour is when the message goes.
pub fn header_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    let Some(when) = local(ts) else {
        return String::new();
    };
    let pattern = match (now.date_naive() - when.date_naive()).num_days() {
        0 => gettext("Today at %H:%M"),
        1 => gettext("Yesterday at %H:%M"),
        -1 => gettext("Tomorrow at %H:%M"),
        _ if when.year() == now.year() => gettext("%a %-d %b at %H:%M"),
        ..0 => gettext("%-d %b %Y at %H:%M"),
        _ => gettext("%-d %b %Y"),
    };
    when.format_localized(&pattern, date_locale()).to_string()
}

/// A day in few letters, for a field or a list: "Mon, 5 Oct", with the
/// year only when it is not `today`'s, "Sun, 5 Oct 2025". The one short
/// date beside [`long_date`], so a date reads the same on every page.
pub fn short_date(day: NaiveDate, today: NaiveDate) -> String {
    let pattern = match day.year() == today.year() {
        true => gettext("%a, %-d %b"),
        false => gettext("%a, %-d %b %Y"),
    };
    day.format_localized(&pattern, date_locale()).to_string()
}

/// A day as its date and month, "3 Oct", with the year only when it is
/// not `today`'s, "21 Sep 2025". For a row that only says when something
/// was made, where the weekday adds nothing.
pub fn day_month(day: NaiveDate, today: NaiveDate) -> String {
    let pattern = match day.year() == today.year() {
        true => gettext("%-d %b"),
        false => gettext("%-d %b %Y"),
    };
    day.format_localized(&pattern, date_locale()).to_string()
}

/// A day spelled out: "Monday, 5 October 2026". The year is always
/// there, since a long date is the one a person reads to be sure.
pub fn long_date(day: NaiveDate) -> String {
    day.format_localized(&gettext("%A, %-d %B %Y"), date_locale())
        .to_string()
}

/// [`long_date`] with the time of day in the clock the desktop uses:
/// "Monday, 5 October 2026 at 13:36".
pub fn long_date_time(when: DateTime<Local>) -> String {
    fill(
        &gettext("{date} at {time}"),
        &[
            ("date", &long_date(when.date_naive())),
            ("time", &crate::clock_format::time_text(when.time())),
        ],
    )
}

/// A long date for reply attributions, forwarded headers and a message's
/// details.
pub fn full_date(ts: EpochMillis) -> String {
    local(ts).map(long_date_time).unwrap_or_default()
}

/// When a scheduled message goes out: "today at 21:00", "tomorrow at
/// 08:00", "Monday at 08:00" within the week, then "Tue 3 Nov at 08:00".
pub fn future_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    let Some(when) = local(ts) else {
        return String::new();
    };
    let pattern = match (when.date_naive() - now.date_naive()).num_days() {
        ..=0 => gettext("today at %H:%M"),
        1 => gettext("tomorrow at %H:%M"),
        2..=6 => gettext("%A at %H:%M"),
        _ if when.year() == now.year() => gettext("%a %-d %b at %H:%M"),
        _ => gettext("%-d %b %Y at %H:%M"),
    };
    when.format_localized(&pattern, date_locale()).to_string()
}

/// Apple Mail's Send Later presets: tonight at 21:00 while there is time,
/// tomorrow at 08:00, and next Monday at 08:00 when that is not tomorrow.
/// The menu is built when the window opens, which may be a day before it
/// is used, so each item carries the preset's key and the time is worked
/// out by [`send_later_at`] when the person chooses it.
pub fn send_later_presets(now: DateTime<Local>) -> Vec<(&'static str, String)> {
    later_presets(now)
        .into_iter()
        .map(|(key, label, _)| (key, fill(&gettext("Send {when}"), &[("when", &label)])))
        .collect()
}

/// The time of the Send Later preset `key`, worked out from `now`. `None`
/// when the preset no longer applies, as "Tonight" after 20:00.
pub fn send_later_at(key: &str, now: DateTime<Local>) -> Option<EpochMillis> {
    later_presets(now)
        .into_iter()
        .find(|(one, _, _)| *one == key)
        .map(|(_, _, at)| at)
}

/// Remind Me's presets: an hour from now, then the Send Later times.
pub fn remind_presets(now: DateTime<Local>) -> Vec<(String, EpochMillis)> {
    let mut presets = vec![(
        gettext("In 1 Hour"),
        now.timestamp_millis() + 60 * 60 * 1000,
    )];
    presets.extend(
        later_presets(now)
            .into_iter()
            .map(|(_, label, at)| (label, at)),
    );
    presets
}

/// Tonight at 21:00 while there is time, tomorrow at 08:00, and next
/// Monday at 08:00 when that is not tomorrow.
fn later_presets(now: DateTime<Local>) -> Vec<(&'static str, String, EpochMillis)> {
    let at = |date: chrono::NaiveDate, hour: u32| {
        date.and_hms_opt(hour, 0, 0)
            .and_then(|t| Local.from_local_datetime(&t).earliest())
            .map(|t| t.timestamp_millis())
    };
    let today = now.date_naive();
    let mut presets = Vec::new();
    if now.hour() < 20
        && let Some(ts) = at(today, 21)
    {
        presets.push(("tonight", gettext("Tonight at 21:00"), ts));
    }
    let tomorrow = today + chrono::Days::new(1);
    if let Some(ts) = at(tomorrow, 8) {
        presets.push(("tomorrow", gettext("Tomorrow at 08:00"), ts));
    }
    let to_monday = (7 - today.weekday().num_days_from_monday()) % 7;
    let monday = today + chrono::Days::new(if to_monday == 0 { 7 } else { to_monday as u64 });
    if monday != tomorrow
        && let Some(ts) = at(monday, 8)
    {
        presets.push(("monday", gettext("Monday at 08:00"), ts));
    }
    presets
}

/// When an event runs, in the reader's own time zone, in the words the
/// calendar's event popover uses ([`crate::calendar_words::span_words`])
/// so an invitation card and the event agree: "Tuesday, 9 June 2026 ·
/// 15:00–16:00", "Tuesday, 14 July 2026 · All day", or "Tuesday 14 –
/// Thursday 16 July". The day is a [`long_date`], which names the year.
pub fn event_when(when: &When, now: DateTime<Local>) -> String {
    use crate::calendar_words as words;
    match when {
        When::Days { first, last } if first == last => fill(
            &gettext("{date} · All day"),
            &[("date", &long_date(*first))],
        ),
        When::Days { first, last } => words::all_day_range_words(*first, *last),
        When::At { starts_at, ends_at } => {
            let Some(start) = local(*starts_at) else {
                return String::new();
            };
            let date = long_date(start.date_naive());
            let from = crate::clock_format::time_text(start.time());
            let Some(end) = ends_at.and_then(local) else {
                return fill(
                    &gettext("{date} · {start}"),
                    &[("date", &date), ("start", &from)],
                );
            };
            // A meeting that runs past midnight names the day it ends on.
            let until = if end.date_naive() == start.date_naive() {
                crate::clock_format::time_text(end.time())
            } else {
                fill(
                    &gettext("{date} {time}"),
                    &[
                        ("date", &short_date(end.date_naive(), now.date_naive())),
                        ("time", &crate::clock_format::time_text(end.time())),
                    ],
                )
            };
            fill(
                &gettext("{date} · {start}–{end}"),
                &[("date", &date), ("start", &from), ("end", &until)],
            )
        }
    }
}

/// The day an event falls on: "Today", "Tomorrow", a weekday within the
/// week, then the date.
fn event_day(day: NaiveDate, now: DateTime<Local>) -> String {
    let pattern = match (day - now.date_naive()).num_days() {
        0 => return gettext("Today"),
        1 => return gettext("Tomorrow"),
        -1 => return gettext("Yesterday"),
        2..=6 => gettext("%A"),
        _ if day.year() == now.year() => gettext("%A, %-d %B"),
        _ => gettext("%A, %-d %B %Y"),
    };
    day.format_localized(&pattern, date_locale()).to_string()
}

/// The start an event had before it moved, for the line that says so:
/// "Tuesday 10:00", or "Tuesday, 14 July" for an all-day one.
pub fn event_moved_from(was: EpochMillis, all_day: bool, now: DateTime<Local>) -> String {
    let Some(start) = local(was) else {
        return String::new();
    };
    let day = event_day(start.date_naive(), now);
    if all_day {
        day
    } else {
        fill(
            &gettext("{day} {time}"),
            &[
                ("day", &day),
                ("time", &crate::clock_format::time_text(start.time())),
            ],
        )
    }
}

pub fn human_size(bytes: i64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// One or two letters for an avatar: first and last word of a name, or the
/// parts of an address's local part.
pub fn initials(display: &str) -> String {
    let base = display.split('@').next().unwrap_or(display);
    let words: Vec<&str> = base
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-' | '"' | '\''))
        .filter(|w| w.chars().next().is_some_and(char::is_alphanumeric))
        .collect();
    let first_letter = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => "?".into(),
        [only] => first_letter(only),
        [first, .., last] => first_letter(first) + &first_letter(last),
    }
}

/// A stable place in [`PALETTE`] for a string, such as a sender address,
/// the same whatever its case.
pub fn hue_index(seed: &str) -> usize {
    let hash = seed
        .to_lowercase()
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    (hash % PALETTE.len() as u64) as usize
}

/// The [`PALETTE`] index of a person's avatar, keyed on their address so
/// the list, the conversation and the contact card draw one person in one
/// colour whatever name each message gives. A sender with no address
/// falls back to the name.
pub fn avatar_hue(name: &str, address: &str) -> usize {
    hue_index(if address.is_empty() { name } else { address })
}

/// What the account colour menu calls the [`PALETTE`] colour at `index`.
pub fn palette_name(index: usize) -> String {
    match index {
        0 => gettext("Blue"),
        1 => gettext("Teal"),
        2 => gettext("Green"),
        3 => gettext("Yellow"),
        4 => gettext("Orange"),
        5 => gettext("Red"),
        6 => gettext("Pink"),
        7 => gettext("Purple"),
        _ => gettext("Slate"),
    }
}

thread_local! {
    /// Colours chosen in the account menu, by account.
    static ACCOUNT_COLORS: std::cell::RefCell<std::collections::HashMap<AccountId, usize>> =
        Default::default();
}

/// Replaces the chosen account colours.
pub fn set_account_colors(colors: std::collections::HashMap<AccountId, usize>) {
    ACCOUNT_COLORS.with(|c| *c.borrow_mut() = colors);
}

/// What an account is called beside a contact or in a toast.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountName {
    /// For a line with little room: the name given in the account menu,
    /// or else its mail domain, such as "Fernwood".
    pub short: String,
    /// For a tooltip or a screen reader: the given name, or the address.
    pub full: String,
}

/// Second-level labels that stand for a kind of organization rather than
/// for the organization, as in `example.co.uk`.
const GENERIC_LABELS: [&str; 9] = ["co", "com", "org", "net", "ac", "gov", "edu", "ne", "or"];

/// The organization part of the domain of `email`, capitalized:
/// "Fernwood" for `dana@mail.fernwood.example`.
fn domain_name(email: &str) -> Option<String> {
    let domain = email.rsplit_once('@')?.1;
    let labels: Vec<&str> = domain.split('.').filter(|l| !l.is_empty()).collect();
    let mut at = labels.len().checked_sub(2)?;
    if at > 0 && GENERIC_LABELS.contains(&labels[at]) {
        at -= 1;
    }
    let mut chars = labels[at].chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// What to call each of `accounts`, given as id, address and the name the
/// person gave it. Two accounts whose domains would read the same are
/// called by their addresses instead.
pub fn account_labels(
    accounts: &[(AccountId, &str, Option<&str>)],
) -> std::collections::HashMap<AccountId, AccountName> {
    let given = |name: Option<&str>| {
        name.map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
    };
    let short: Vec<String> = accounts
        .iter()
        .map(|(_, email, name)| {
            given(*name)
                .or_else(|| domain_name(email))
                .unwrap_or_else(|| email.to_string())
        })
        .collect();
    accounts
        .iter()
        .zip(&short)
        .map(|((id, email, name), mine)| {
            let named = given(*name);
            let shared = named.is_none() && short.iter().filter(|s| *s == mine).count() > 1;
            let full = named.clone().unwrap_or_else(|| email.to_string());
            let short = match shared {
                true => email.to_string(),
                false => mine.clone(),
            };
            (*id, AccountName { short, full })
        })
        .collect()
}

thread_local! {
    /// What each account is called, as [`account_labels`] decided.
    static ACCOUNT_LABELS: std::cell::RefCell<std::collections::HashMap<AccountId, AccountName>> =
        Default::default();
}

/// Replaces the account names that [`account_label`] reads.
pub fn set_account_labels(labels: std::collections::HashMap<AccountId, AccountName>) {
    ACCOUNT_LABELS.with(|l| *l.borrow_mut() = labels);
}

/// What `account_id` is called, or empty names for an account the window
/// has not listed.
pub fn account_label(account_id: AccountId) -> AccountName {
    ACCOUNT_LABELS.with(|l| l.borrow().get(&account_id).cloned().unwrap_or_default())
}

/// Each account's colour, as an index into [`PALETTE`]: the one chosen, or
/// one assigned in the order accounts were added. The stylesheet defines
/// `account-0` to `account-8`.
pub fn account_color_index(account_id: AccountId) -> usize {
    color_index(
        account_id,
        ACCOUNT_COLORS.with(|c| c.borrow().get(&account_id).copied()),
    )
}

/// The colour of `account_id` as an index into [`PALETTE`], given the
/// one `chosen` for it, if any.
pub fn color_index(account_id: AccountId, chosen: Option<usize>) -> usize {
    chosen
        .filter(|i| *i < PALETTE.len())
        .unwrap_or((account_id.max(1) - 1) as usize % PALETTE.len())
}

/// Label colours from Gmail's palette: background and text.
/// [`label_color_name`] names them in the reader's language.
pub const LABEL_COLORS: [(&str, &str); 9] = [
    ("#fb4c2f", "#ffffff"),
    ("#ffad47", "#ffffff"),
    ("#fad165", "#000000"),
    ("#16a766", "#ffffff"),
    ("#2da2bb", "#ffffff"),
    ("#4a86e8", "#ffffff"),
    ("#a479e2", "#ffffff"),
    ("#f691b3", "#ffffff"),
    ("#999999", "#ffffff"),
];

/// What the label colour menu calls the colour at `index`.
pub fn label_color_name(index: usize) -> String {
    match index {
        0 => gettext("Red"),
        1 => gettext("Orange"),
        2 => gettext("Yellow"),
        3 => gettext("Green"),
        4 => gettext("Teal"),
        5 => gettext("Blue"),
        6 => gettext("Purple"),
        7 => gettext("Pink"),
        _ => gettext("Gray"),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};

    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> EpochMillis {
        Local
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .timestamp_millis()
    }

    /// The same as `at`, under a name the event tests read better with.
    fn at_local(y: i32, m: u32, d: u32, h: u32, min: u32) -> EpochMillis {
        at(y, m, d, h, min)
    }

    #[test]
    fn a_send_later_preset_means_the_day_it_is_chosen_not_the_day_it_was_listed() {
        let monday_night = Local.with_ymd_and_hms(2026, 9, 14, 23, 0, 0).unwrap();
        let keys: Vec<&str> = send_later_presets(monday_night)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert!(keys.contains(&"tomorrow"), "{keys:?}");
        let tuesday_early = Local.with_ymd_and_hms(2026, 9, 15, 7, 30, 0).unwrap();
        assert_eq!(
            send_later_at("tomorrow", tuesday_early),
            Some(at(2026, 9, 16, 8, 0))
        );
        assert_eq!(
            send_later_at(
                "tonight",
                Local.with_ymd_and_hms(2026, 9, 15, 21, 0, 0).unwrap()
            ),
            None
        );
    }

    #[test]
    fn dates_get_shorter_the_closer_they_are() {
        let now = Local.with_ymd_and_hms(2026, 9, 17, 15, 0, 0).unwrap();
        assert_eq!(relative_date(at(2026, 9, 17, 9, 5), now), "09:05");
        assert_eq!(relative_date(at(2026, 9, 16, 23, 0), now), "Yesterday");
        assert_eq!(relative_date(at(2026, 9, 14, 12, 0), now), "Monday");
        assert_eq!(relative_date(at(2026, 3, 3, 12, 0), now), "3 Mar");
        assert_eq!(relative_date(at(2024, 9, 3, 12, 0), now), "2024-09-03");
        assert_eq!(relative_date(at(2026, 9, 17, 21, 0), now), "21:00");
        assert_eq!(relative_date(at(2026, 9, 18, 8, 0), now), "Tomorrow");
        assert_eq!(relative_date(at(2026, 9, 21, 8, 0), now), "Monday");
        assert_eq!(relative_date(at(2026, 11, 3, 8, 0), now), "3 Nov");
    }

    /// A message with no Date header carries 0, which is no date at all,
    /// not the start of 1970.
    #[test]
    fn a_missing_date_shows_as_nothing() {
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        assert_eq!(header_date(0, now), "");
        assert_eq!(full_date(0), "");
    }

    #[test]
    fn header_dates_stay_short() {
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        assert_eq!(header_date(at(2026, 9, 19, 10, 12), now), "Today at 10:12");
        assert_eq!(
            header_date(at(2026, 9, 18, 14, 50), now),
            "Yesterday at 14:50"
        );
        assert_eq!(
            header_date(at(2026, 9, 11, 8, 50), now),
            "Fri 11 Sep at 08:50"
        );
        assert_eq!(header_date(at(2024, 9, 3, 8, 50), now), "3 Sep 2024");
    }

    #[test]
    fn a_header_date_still_to_come_says_when() {
        // A queued message carries the hour it goes out.
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        assert_eq!(header_date(at(2026, 9, 19, 21, 0), now), "Today at 21:00");
        assert_eq!(header_date(at(2026, 9, 20, 8, 0), now), "Tomorrow at 08:00");
        assert_eq!(
            header_date(at(2026, 9, 22, 8, 0), now),
            "Tue 22 Sep at 08:00"
        );
        assert_eq!(
            header_date(at(2027, 1, 4, 8, 0), now),
            "4 Jan 2027 at 08:00"
        );
    }

    #[test]
    fn a_day_and_month_leave_out_the_weekday() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 10, 3).unwrap();
        assert_eq!(day_month(day, today), "3 Oct");
    }

    #[test]
    fn a_day_and_month_in_another_year_name_the_year() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let day = NaiveDate::from_ymd_opt(2025, 9, 21).unwrap();
        assert_eq!(day_month(day, today), "21 Sep 2025");
    }

    #[test]
    fn a_short_date_leaves_out_this_year() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        assert_eq!(short_date(day, today), "Mon, 5 Oct");
    }

    #[test]
    fn a_short_date_in_another_year_names_the_year() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        let day = NaiveDate::from_ymd_opt(2025, 10, 5).unwrap();
        assert_eq!(short_date(day, today), "Sun, 5 Oct 2025");
    }

    #[test]
    fn a_long_date_spells_out_the_day_and_month_and_names_the_year() {
        let day = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        assert_eq!(long_date(day), "Monday, 5 October 2026");
    }

    #[test]
    fn a_long_date_with_a_time_adds_it_after_at() {
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let when = Local.with_ymd_and_hms(2026, 10, 5, 13, 36, 0).unwrap();
        assert_eq!(long_date_time(when), "Monday, 5 October 2026 at 13:36");
    }

    #[test]
    fn full_dates_spell_everything_out() {
        crate::locale_time::set_prefers_12_hour_for_test(false);
        assert_eq!(
            full_date(at(2026, 9, 3, 14, 32)),
            "Thursday, 3 September 2026 at 14:32"
        );
    }

    #[test]
    fn portuguese_names_its_weekdays_and_months() {
        // Each test runs on its own thread, which keeps the locale here.
        mailrs_domain::translate::set_date_locale("pt_PT");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        assert_eq!(relative_date(at(2026, 9, 14, 12, 0), now), "segunda");
        assert_eq!(relative_date(at(2026, 3, 3, 12, 0), now), "3 mar");
        assert_eq!(
            header_date(at(2026, 9, 11, 8, 50), now),
            "sex 11 set at 08:50"
        );
        assert_eq!(
            full_date(at(2026, 9, 3, 14, 32)),
            "quinta, 3 setembro 2026 at 14:32"
        );
    }

    #[test]
    fn an_event_reads_as_the_event_popover_words_it() {
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        let at = |start: EpochMillis, end: Option<EpochMillis>| {
            event_when(
                &When::At {
                    starts_at: start,
                    ends_at: end,
                },
                now,
            )
        };
        assert_eq!(
            at(
                at_local(2026, 9, 19, 16, 0),
                Some(at_local(2026, 9, 19, 17, 0))
            ),
            "Saturday, 19 September 2026 · 16:00–17:00"
        );
        assert_eq!(
            at(
                at_local(2026, 9, 20, 9, 30),
                Some(at_local(2026, 9, 20, 10, 15))
            ),
            "Sunday, 20 September 2026 · 09:30–10:15"
        );
        assert_eq!(
            at(
                at_local(2026, 9, 22, 14, 0),
                Some(at_local(2026, 9, 22, 14, 45))
            ),
            "Tuesday, 22 September 2026 · 14:00–14:45"
        );
        assert_eq!(
            at(at_local(2026, 11, 3, 14, 0), None),
            "Tuesday, 3 November 2026 · 14:00"
        );
        assert_eq!(
            at(
                at_local(2027, 1, 4, 9, 0),
                Some(at_local(2027, 1, 4, 10, 0))
            ),
            "Monday, 4 January 2027 · 09:00–10:00"
        );
        // A meeting that runs past midnight names the day it ends on.
        assert_eq!(
            at(
                at_local(2026, 11, 3, 23, 0),
                Some(at_local(2026, 11, 4, 1, 0))
            ),
            "Tuesday, 3 November 2026 · 23:00–Wed, 4 Nov 01:00"
        );
    }

    #[test]
    fn an_all_day_event_says_so() {
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(
            event_when(
                &When::Days {
                    first: day(2026, 7, 14),
                    last: day(2026, 7, 14)
                },
                now
            ),
            "Tuesday, 14 July 2026 · All day"
        );
        assert_eq!(
            event_when(
                &When::Days {
                    first: day(2026, 7, 14),
                    last: day(2026, 7, 16)
                },
                now
            ),
            "Tuesday 14 – Thursday 16 July"
        );
        assert_eq!(
            event_when(
                &When::Days {
                    first: day(2026, 6, 30),
                    last: day(2026, 7, 2)
                },
                now
            ),
            "Tuesday 30 June – Thursday 2 July"
        );
    }

    #[test]
    fn a_moved_meeting_names_where_it_was() {
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let now = Local.with_ymd_and_hms(2026, 9, 19, 15, 0, 0).unwrap();
        assert_eq!(
            event_moved_from(at_local(2026, 9, 22, 10, 0), false, now),
            "Tuesday 10:00"
        );
        assert_eq!(
            event_moved_from(at_local(2026, 9, 22, 0, 0), true, now),
            "Tuesday"
        );
    }

    #[test]
    fn sizes_use_readable_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(250 * 1024), "250 KB");
        assert_eq!(human_size(3 * 1024 * 1024 + 400 * 1024), "3.4 MB");
    }

    #[test]
    fn initials_come_from_names_or_addresses() {
        assert_eq!(initials("Ann Lee"), "AL");
        assert_eq!(initials("Mary Jane Watson"), "MW");
        assert_eq!(initials("bob@example.com"), "B");
        assert_eq!(initials("dana.reyes@example.com"), "DR");
        assert_eq!(initials("élodie"), "É");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn an_account_is_called_by_its_name_or_its_mail_domain() {
        let labels = account_labels(&[
            (1, "dana.reyes@example.com", Some("Work")),
            (2, "dana@fernwood.example", None),
            (3, "d.reyes@outlook.com", Some(" ")),
        ]);
        assert_eq!(
            labels[&1],
            AccountName {
                short: "Work".into(),
                full: "Work".into()
            }
        );
        assert_eq!(
            labels[&2],
            AccountName {
                short: "Fernwood".into(),
                full: "dana@fernwood.example".into()
            }
        );
        assert_eq!(labels[&3].short, "Outlook");
    }

    #[test]
    fn two_accounts_at_one_domain_are_called_by_their_addresses() {
        let labels = account_labels(&[
            (1, "dana@gmail.com", None),
            (2, "reyes@gmail.com", None),
            (3, "dana@mail.fernwood.example", None),
        ]);
        assert_eq!(labels[&1].short, "dana@gmail.com");
        assert_eq!(labels[&2].short, "reyes@gmail.com");
        assert_eq!(labels[&3].short, "Fernwood");
        assert_eq!(
            account_labels(&[(4, "ana@example.co.uk", None)])[&4].short,
            "Example"
        );
    }

    #[test]
    fn an_avatar_takes_its_hue_from_the_address() {
        assert_eq!(
            avatar_hue("Priya Raman", "priya@fernwood.example"),
            avatar_hue("P. Raman", "priya@fernwood.example")
        );
    }

    #[test]
    fn an_avatar_with_no_address_takes_its_hue_from_the_name() {
        assert_eq!(avatar_hue("Priya Raman", ""), hue_index("Priya Raman"));
    }

    #[test]
    fn colours_are_stable() {
        assert_eq!(hue_index("ann@example.com"), hue_index("ANN@example.com"));
        assert_eq!(account_color_index(1), 0);
        assert_eq!(account_color_index(10), 0);
    }
}
