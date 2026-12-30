//! What the All Attachments page says and how it lays its files out: the
//! chips, the date headings, the words on a tile, and the rows a width
//! cuts them into. The window draws; nothing here knows GTK.

use std::ops::Range;

use chrono::{DateTime, Datelike, Days, Local, NaiveDate, Weekday};
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext};
pub use mailrs_domain::files::{Kind, extension};
pub use mailrs_store::files::{Cursor, File, Filter};

use crate::format::{human_size, local, relative_date};

/// Files read from the store at a time.
pub const PAGE: usize = 200;

/// Whether a window action runs while the page is up. The page hides the
/// list and the conversation, so nothing that acts on mail may run: only
/// what writes new mail, searches, moves elsewhere or concerns the app.
pub fn runs_on_page(action: &str) -> bool {
    matches!(
        action,
        "compose"
            | "search"
            | "find"
            | "show-mail"
            | "show-calendar"
            | "show-tasks"
            | "show-contacts"
            | "check"
            | "preferences"
            | "add-account"
            | "go-mailbox"
            | "go-to"
            | "shortcuts"
            | "about"
            | "donate"
            | "quit"
            | "contacts"
            | "hide-my-email"
            | "toggle-mailboxes"
            | "customize-mailboxes"
    )
}

/// A chip's words; `None` is All.
pub fn chip_words(kind: Option<Kind>) -> String {
    match kind {
        None => gettext("All"),
        Some(Kind::Pictures) => gettext("Pictures"),
        Some(Kind::Pdfs) => gettext("PDFs"),
        Some(Kind::Documents) => gettext("Documents"),
        Some(Kind::Other) => gettext("Other"),
    }
}

/// The heading a file sits under: this week, or its month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    ThisWeek,
    Month { year: i32, month: u32 },
}

/// The first day of `day`'s week.
fn week_of(day: NaiveDate, starts: Weekday) -> NaiveDate {
    let back = (7 + day.weekday().num_days_from_monday() - starts.num_days_from_monday()) % 7;
    day - Days::new(u64::from(back))
}

/// Where a file dated `date` sits, as seen at `now`. A date still to come
/// counts as this week.
pub fn section(date: EpochMillis, now: DateTime<Local>, week_starts: Weekday) -> Section {
    let day = local(date).map_or(NaiveDate::default(), |when| when.date_naive());
    if day >= week_of(now.date_naive(), week_starts) {
        return Section::ThisWeek;
    }
    Section::Month {
        year: day.year(),
        month: day.month(),
    }
}

/// "This week", "December", or "November 2025" for another year.
pub fn section_title(section: Section, now: DateTime<Local>) -> String {
    let Section::Month { year, month } = section else {
        return gettext("This week");
    };
    let pattern = match year == now.year() {
        true => gettext("%B"),
        false => gettext("%B %Y"),
    };
    NaiveDate::from_ymd_opt(year, month, 1)
        .map(|day| day.format_localized(&pattern, date_locale()).to_string())
        .unwrap_or_default()
}

/// The narrowest a tile gets, in the wide page and in the narrow one.
const TILE: i32 = 150;
const TILE_NARROW: i32 = 130;
/// The room between two tiles.
pub const TILE_GAP: i32 = 14;
/// The page's width at and under which it is the narrow one.
pub const NARROW: i32 = 620;

/// Tiles that fit across `width`, the room inside the page's padding.
pub fn columns(width: i32, narrow: bool) -> usize {
    let tile = if narrow { TILE_NARROW } else { TILE };
    usize::try_from((width + TILE_GAP) / (tile + TILE_GAP))
        .unwrap_or(0)
        .max(1)
}

/// One row of tiles: the files it holds, and the heading it opens when it
/// is the first row of its section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub heading: Option<Section>,
    pub files: Range<usize>,
}

/// Cuts files in these sections, in order, into rows of `columns`.
pub fn rows(sections: &[Section], columns: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let opens = index == 0 || sections[index - 1] != *section;
        match rows.last_mut() {
            Some(row) if !opens && row.files.len() < columns => row.files.end = index + 1,
            _ => rows.push(Row {
                heading: opens.then_some(*section),
                files: index..index + 1,
            }),
        }
    }
    rows
}

/// Who sent the file: their name, or their address.
pub fn sender(file: &File) -> String {
    file.from_name
        .iter()
        .chain(&file.from_addr)
        .find(|words| !words.is_empty())
        .cloned()
        .unwrap_or_else(|| gettext("Unknown sender"))
}

/// A tile's date: the time today, "Yesterday", the short weekday within a
/// week, then day and month, with the year for an earlier one.
pub fn tile_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    let Some(when) = local(ts) else {
        return String::new();
    };
    let pattern = match (now.date_naive() - when.date_naive()).num_days() {
        0 => gettext("%H:%M"),
        1 => return gettext("Yesterday"),
        2..=6 => gettext("%a"),
        _ if when.year() == now.year() => gettext("%-d %b"),
        _ => gettext("%-d %b %Y"),
    };
    when.format_localized(&pattern, date_locale()).to_string()
}

/// The last line of a tile: "3 Dec · 41 KB".
pub fn tile_details(file: &File, now: DateTime<Local>) -> String {
    format!("{} · {}", tile_date(file.date, now), human_size(file.size))
}

/// What a screen reader calls a tile.
pub fn tile_name(file: &File, now: DateTime<Local>) -> String {
    fill(
        &gettext("{file}, {sender}, {date}, {size}"),
        &[
            ("file", &file.filename),
            ("sender", &sender(file)),
            ("date", &tile_date(file.date, now)),
            ("size", &human_size(file.size)),
        ],
    )
}

/// The dialog's line under the sender: the subject and the date.
pub fn dialog_line(file: &File, now: DateTime<Local>) -> String {
    let date = relative_date(file.date, now);
    match file.subject.trim() {
        "" => date,
        subject => format!("{subject} · {date}"),
    }
}

/// "8 files", for what the filter shows.
pub fn count_words(count: i64) -> String {
    let count = usize::try_from(count).unwrap_or(0);
    fill_plural(
        "{count} file",
        "{count} files",
        count,
        &[("count", &count.to_string())],
    )
}

/// The line at the foot while older mail is looked through, gone once
/// nothing is left.
pub fn status_words((done, total): (i64, i64)) -> Option<String> {
    (done < total).then(|| {
        fill_plural(
            "Looking through older mail, {done} of {total} message",
            "Looking through older mail, {done} of {total} messages",
            usize::try_from(total).unwrap_or(0),
            &[("done", &done.to_string()), ("total", &total.to_string())],
        )
    })
}

/// What an empty page says.
pub fn empty_words(filter: &Filter) -> String {
    match filter.kind.is_none() && filter.words.trim().is_empty() {
        true => gettext("No files yet"),
        false => gettext("No files match."),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at(year: i32, month: u32, day: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(year, month, day, 12, 0, 0).unwrap()
    }

    #[test]
    fn sections_follow_the_week_start_and_cross_new_year() {
        // Saturday 2 January 2027, weeks from Monday: the week opened in 2026.
        let now = at(2027, 1, 2);
        let of = |y, m, d, starts| section(at(y, m, d).timestamp_millis(), now, starts);
        assert_eq!(of(2026, 12, 28, Weekday::Mon), Section::ThisWeek);
        let december = Section::Month { year: 2026, month: 12 };
        assert_eq!(of(2026, 12, 27, Weekday::Mon), december);
        assert_eq!(of(2026, 12, 27, Weekday::Sun), Section::ThisWeek);
        assert_eq!(of(2027, 1, 9, Weekday::Mon), Section::ThisWeek, "still to come");
        assert_eq!(section_title(december, now), "December 2026");
        assert_eq!(section_title(december, at(2026, 12, 31)), "December");
        assert_eq!(section_title(Section::ThisWeek, now), "This week");
    }

    #[test]
    fn rows_break_at_the_width_and_at_each_heading() {
        let dec = Section::Month { year: 2026, month: 12 };
        let sections = [Section::ThisWeek, Section::ThisWeek, Section::ThisWeek, dec];
        let cut = rows(&sections, 2);
        let got: Vec<_> = cut.iter().map(|r| (r.heading, r.files.clone())).collect();
        assert_eq!(
            got,
            [
                (Some(Section::ThisWeek), 0..2),
                (None, 2..3),
                (Some(dec), 3..4)
            ]
        );
        assert!(rows(&[], 3).is_empty());
    }

    #[test]
    fn a_phone_holds_two_tiles_and_a_wide_page_more() {
        assert_eq!(columns(360 - 24, true), 2);
        assert_eq!(columns(968 - 36, false), 5);
        assert_eq!(columns(0, false), 1);
    }

    fn file() -> File {
        File {
            account_id: 1,
            message_id: "m".into(),
            thread_id: "t".into(),
            part_id: "2".into(),
            filename: "Contract draft v3.pdf".into(),
            mime_type: "application/pdf".into(),
            size: 412 * 1024,
            attachment_id: "2".into(),
            date: at(2026, 12, 23).timestamp_millis(),
            from_name: Some("Ines Duarte".into()),
            from_addr: Some("ines@example.com".into()),
            subject: "Contract draft v3".into(),
            has_thumb: false,
        }
    }

    #[test]
    fn the_words_are_the_mockups() {
        let now = at(2026, 12, 26);
        assert_eq!(tile_details(&file(), now), "Wed · 412 KB");
        assert_eq!(
            tile_name(&file(), now),
            "Contract draft v3.pdf, Ines Duarte, Wed, 412 KB"
        );
        assert_eq!(dialog_line(&file(), now), "Contract draft v3 · Wednesday");
        assert_eq!(count_words(1), "1 file");
        assert_eq!(count_words(8), "8 files");
        assert_eq!(
            status_words((120, 340)).as_deref(),
            Some("Looking through older mail, 120 of 340 messages")
        );
        assert_eq!(status_words((340, 340)), None);
        assert_eq!(empty_words(&Filter::default()), "No files yet");
        let search = Filter {
            kind: None,
            words: "zzz".into(),
        };
        assert_eq!(empty_words(&search), "No files match.");
    }

    #[test]
    fn nothing_that_acts_on_mail_runs_over_the_page() {
        for name in [
            "archive", "trash", "reply", "junk", "toggle-star", "mute", "label", "move-to",
            "toggle-read", "next-conversation", "previous-conversation", "remind-custom",
            "undo", "select-all", "open-window", "unsubscribe", "assistant",
        ] {
            assert!(!runs_on_page(name), "{name}");
        }
        for name in ["compose", "search", "check", "preferences", "show-mail", "go-to"] {
            assert!(runs_on_page(name), "{name}");
        }
    }
}
