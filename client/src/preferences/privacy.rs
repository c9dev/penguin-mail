//! The Privacy page's counts, in words.

use chrono::{DateTime, Datelike, Local, TimeZone};
use mailrs_domain::translate::{date_locale, fill, gettext};
use mailrs_store::privacy::Counts;

/// One count's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub line: String,
    pub count: String,
}

pub fn rows(counts: &Counts) -> [Row; 3] {
    let row = |title: String, line: String, count: u64| Row {
        title,
        line,
        count: count.to_string(),
    };
    [
        row(
            gettext("Messages with web pictures held back"),
            gettext("Loading them can tell a sender that you opened the message"),
            counts.pictures,
        ),
        row(
            gettext("Links cleaned of tracking codes"),
            gettext("When you opened or copied them"),
            counts.links,
        ),
        row(
            gettext("Read receipts you declined"),
            gettext("The sender was not told"),
            counts.receipts,
        ),
    ]
}

/// The heading over the counts: "Since 3 December", or "Since today".
pub fn since(counts: &Counts, now: DateTime<Local>) -> String {
    let Some(at) = Local.timestamp_millis_opt(counts.since).single() else {
        return gettext("Since today");
    };
    if at.date_naive() == now.date_naive() {
        return gettext("Since today");
    }
    let pattern = match at.year() == now.year() {
        true => gettext("%-d %B"),
        false => gettext("%-d %B %Y"),
    };
    let date = at.format_localized(&pattern, date_locale()).to_string();
    fill(&gettext("Since {date}"), &[("date", &date)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(month: u32, day: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, month, day, 12, 0, 0).unwrap()
    }

    fn counts(since: DateTime<Local>) -> Counts {
        Counts {
            since: since.timestamp_millis(),
            pictures: 214,
            links: 57,
            receipts: 9,
        }
    }

    #[test]
    fn the_heading_names_the_day_the_counts_began() {
        assert_eq!(since(&counts(at(12, 3)), at(12, 27)), "Since 3 December");
        assert_eq!(since(&counts(at(12, 27)), at(12, 27)), "Since today");
    }

    #[test]
    fn each_row_carries_its_count() {
        let shown: Vec<String> = rows(&counts(at(12, 3)))
            .into_iter()
            .map(|r| r.count)
            .collect();
        assert_eq!(shown, ["214", "57", "9"]);
    }
}
