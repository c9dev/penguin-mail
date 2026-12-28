//! One week as a page to print: a box for each day, two across, with the
//! last two days sharing one, and room left to write by hand. The page is
//! plain HTML that the app's web view prints, black on white whatever the
//! app's own colours are.

use chrono::{Datelike, Days, Months, NaiveDate, TimeZone};
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::translate::{date_locale, fill, gettext};

use super::block::{AnswerState, answer_state};
use super::editor::{first_letter, weekday_name};
use super::grid::in_strip;
use super::month::grid_days;
use super::range::{Range, ViewKind};
use crate::calendar_words as words;
use crate::richtext::escape;

/// The longest title and notes the page takes. The style sheet cuts the
/// notes to two lines, which hold about 80 characters.
const MOST_LETTERS: usize = 200;

const DAY: i64 = 24 * 60 * 60 * 1000;

/// The points of height the rows of boxes share on Letter, the shorter of
/// the two common papers.
const SHEET: f64 = 606.0;

/// WebKit ignores `@page` margins and uses the print dialog's, and other
/// engines honour them, so `body` adds the rest of the wide margin itself.
/// Percentages reach the sheet's height, on any paper; `vh` does not.
///
/// Each row is a block with a least height ([`shares`]). A table or a flex
/// column would share the sheet by itself, but WebKit then cuts days and
/// lines of text in two where a full week runs to a second sheet. Only the
/// events of a `long` row, one that no sheet holds, are kept whole one by
/// one: elsewhere WebKit leaves gaps between them.
const STYLE: &str = "@page{margin:.25in}\
*{box-sizing:border-box}\
html{height:100%}\
body{height:100%;margin:0;padding:.4in .45in;background:#fff;color:#111;\
font:10pt/14pt \"Adwaita Sans\",Inter,\"Segoe UI\",system-ui,sans-serif}\
header{height:92pt;display:flex;justify-content:space-between;align-items:flex-start;gap:.2in}\
h1{margin:0;font-size:20pt;line-height:1.2;letter-spacing:-.01em;text-wrap:balance}\
.months{display:flex;align-items:flex-start;gap:.2in}\
.month{border-collapse:collapse;font-size:7pt;line-height:9.5pt;\
font-variant-numeric:tabular-nums;text-align:center}\
.month caption{font-weight:700;margin-bottom:1pt;white-space:nowrap}\
.month th,.month td{width:13pt;padding:0;font-weight:400}\
.month th{color:#555}\
.month .in{font-weight:700;background:#e4e4e4;-webkit-print-color-adjust:exact;print-color-adjust:exact}\
.row{min-height:calc((100% - 92pt)*var(--share));display:grid;grid-template-columns:1fr 1fr;\
border:.75pt solid #111;break-inside:avoid}\
.row+.row{margin-top:-.75pt}\
.row>*{min-width:0}\
.row>*+*{border-left:.75pt solid #111}\
.day{padding:7pt 9pt}\
.two{display:grid;grid-template-rows:1fr 1fr}\
.two .day+.day{border-top:.75pt solid #111}\
h2{margin:0 0 5pt;font-size:10.5pt;line-height:14pt}\
ul{list-style:none;margin:0;padding:0}\
li{display:grid;grid-template-columns:66pt minmax(0,1fr);column-gap:7pt;padding-bottom:4pt}\
.long li{break-inside:avoid}\
time{font-variant-numeric:tabular-nums}\
.title{font-weight:600;overflow-wrap:anywhere}\
.off time,.off .title{text-decoration:line-through}\
.more{display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;overflow:hidden;\
font-weight:400;font-size:8.5pt;line-height:11.5pt;color:#444}";

/// A piece of the page, and about how many points high it prints.
struct Piece {
    html: String,
    height: f64,
}

/// The week that holds `day` as a page, from the `occurrences` that touch
/// it. Titles, places and notes come from whoever sent the invitation, so
/// each is escaped, and the page loads nothing.
pub fn week_page<Z: TimeZone>(occurrences: &[Occurrence], day: NaiveDate, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let first = Range::around(ViewKind::Week, day).first;
    let last = first + Days::new(6);
    let title = escape(&fill(
        &gettext("{first} – {last}"),
        &[("first", &month_day(first)), ("last", &month_day(last))],
    ));
    let months = month(first, first) + &month(first + Months::new(1), first);
    let days = days(occurrences, first, zone);
    let high = |day: usize| days[day].height;
    let heights = [
        high(0).max(high(1)),
        high(2).max(high(3)),
        high(4).max(2.0 * high(5).max(high(6))),
    ];
    let shares = shares(heights);
    let [top, middle, foot] = std::array::from_fn(|row| {
        let long = if heights[row] > SHEET { " long" } else { "" };
        format!(
            "<div class=\"row{long}\" style=\"--share:{:.3}\">",
            shares[row]
        )
    });
    let [d1, d2, d3, d4, d5, d6, d7] = days.map(|day| day.html);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>{title}</title><style>{STYLE}</style></head><body>\
         <header><h1>{title}</h1><div class=\"months\">{months}</div></header>\
         {top}{d1}{d2}</div>\
         {middle}{d3}{d4}</div>\
         {foot}{d5}<div class=\"two\">{d6}{d7}</div></div>\
         </body></html>"
    )
}

/// How much of the sheet each row of boxes gets: a third, unless a row
/// needs more and the others can spare it. A week that needs more than one
/// sheet keeps the thirds, and its last rows go on the next.
fn shares(heights: [f64; 3]) -> [f64; 3] {
    let needs = heights.map(|height| height / SHEET);
    let mut even = 1.0 / 3.0;
    if needs.iter().sum::<f64>() <= 1.0 {
        // Two rows at most need more than an even share, and the second
        // may only do so once the first has taken its own.
        for _ in 0..2 {
            let over = needs.iter().filter(|need| **need > even);
            let left = 3 - over.clone().count();
            even = (1.0 - over.sum::<f64>()) / left as f64;
        }
    }
    needs.map(|need| if need <= 1.0 { need.max(even) } else { even })
}

/// What each of the seven days from `first` holds: its date, then its
/// events, all-day ones first. An event of a day or longer is on every day
/// it covers. A shorter one is only on the day it starts, past midnight or
/// not, or on the first day when it began before the week.
fn days<Z: TimeZone>(occurrences: &[Occurrence], first: NaiveDate, zone: &Z) -> [Piece; 7]
where
    Z::Offset: std::fmt::Display,
{
    let mut sorted: Vec<&Occurrence> = occurrences.iter().collect();
    sorted.sort_by_key(|o| (!in_strip(o, zone), o.start));
    std::array::from_fn(|day| {
        let day = day as i64;
        let mut events = String::new();
        // The box's own space and its date.
        let mut height = 34.0;
        for o in &sorted {
            let (start, end) = grid_days(o, first, zone);
            let long = in_strip(o, zone) || o.end - o.start >= DAY;
            let here = match long {
                true => (start..end).contains(&day),
                false => start.max(0) == day && end > 0,
            };
            if here {
                let date = first + Days::new(day as u64);
                let piece = event(o, date, start < day, zone);
                events.push_str(&piece.html);
                height += piece.height;
            }
        }
        Piece {
            html: format!(
                "<div class=\"day\"><h2>{}</h2><ul>{events}</ul></div>",
                escape(&words::full_date_words(first + Days::new(day as u64)))
            ),
            height,
        }
    })
}

/// When an event is on `date`: "All day", its start and end, or, on a day
/// after the one it `began`, only the end. The date of an end past midnight
/// is left out unless the event lasts a day or longer.
fn time_words<Z: TimeZone>(o: &Occurrence, date: NaiveDate, began: bool, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let clock = |at| words::clock_words(at, zone);
    if began && !in_strip(o, zone) {
        let last = date + Days::new(1);
        return match words::local_date(o.end, zone) >= last {
            true => gettext("All day"),
            false => fill(&gettext("until {time}"), &[("time", &clock(o.end))]),
        };
    }
    if in_strip(o, zone) || o.end - o.start >= DAY {
        return words::agenda_span_words(o, zone);
    }
    fill(
        &gettext("{start}–{end}"),
        &[("start", &clock(o.start)), ("end", &clock(o.end))],
    )
}

/// How many lines `text` takes at about `letters` a line. A Chinese,
/// Japanese or Korean letter is as wide as two others.
fn lines(text: &str, letters: usize) -> usize {
    let wide = |letter| if letter >= '\u{2e80}' { 2 } else { 1 };
    text.chars().map(wide).sum::<usize>().div_ceil(letters)
}

/// One event on `date`: when, its title, its place, and the start of its
/// notes. One declined or cancelled is struck through, as on screen.
fn event<Z: TimeZone>(o: &Occurrence, date: NaiveDate, began: bool, zone: &Z) -> Piece
where
    Z::Offset: std::fmt::Display,
{
    let off = match answer_state(&o.event) {
        AnswerState::Declined | AnswerState::Cancelled => " class=\"off\"",
        _ => "",
    };
    let time = time_words(o, date, began, zone);
    let title: String = words::title_words(&o.event)
        .chars()
        .take(MOST_LETTERS)
        .collect();
    let mut beside = 14.0 * lines(&title, 26) as f64;
    let notes = mailrs_mime::notes::text(&o.event.description);
    let notes = notes.split_whitespace().collect::<Vec<_>>().join(" ");
    let notes: String = notes.chars().take(MOST_LETTERS).collect();
    let mut more = String::new();
    for text in [o.event.place.trim(), &notes] {
        if !text.is_empty() {
            more.push_str(&format!("<span class=\"more\">{}</span>", escape(text)));
            beside += 11.5 * lines(text, 34).min(2) as f64;
        }
    }
    Piece {
        html: format!(
            "<li{off}><time>{}</time><span class=\"title\">{}{more}</span></li>",
            escape(&time),
            escape(&title),
        ),
        height: 4.0 + beside.max(14.0 * lines(&time, 11) as f64),
    }
}

/// The month that holds `of`, small, with the seven days from `week` marked.
fn month(of: NaiveDate, week: NaiveDate) -> String {
    let of = of.with_day(1).unwrap_or(of);
    let start = Range::around(ViewKind::Month, of).first;
    let names: String = (0..7)
        .map(|day| {
            let name = weekday_name((start + Days::new(day)).weekday());
            format!("<th>{}</th>", escape(&first_letter(&name)))
        })
        .collect();
    let weeks: String = (0..6)
        .map(|row| {
            let cells: String = (0..7)
                .map(|column| {
                    let day = start + Days::new(row * 7 + column);
                    if day.month() != of.month() {
                        return "<td></td>".to_string();
                    }
                    let marked = (0..7).contains(&(day - week).num_days());
                    let class = if marked { " class=\"in\"" } else { "" };
                    format!("<td{class}>{}</td>", day.day())
                })
                .collect();
            format!("<tr>{cells}</tr>")
        })
        .collect();
    let name = of
        .format_localized(&gettext("%B %Y"), date_locale())
        .to_string();
    format!(
        "<table class=\"month\"><caption>{}</caption><tr>{names}</tr>{weeks}</table>",
        escape(&name)
    )
}

/// "28 December".
fn month_day(day: NaiveDate) -> String {
    day.format_localized(&gettext("%-d %B"), date_locale())
        .to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{Utc, Weekday};
    use mailrs_domain::calendar::Event;

    use super::*;
    use crate::locale_time::set_first_weekday_for_test;
    use mailrs_domain::calendar::clock::ClockFormat;

    /// Monday 28 December 2026, the first day of the week printed here.
    fn monday() -> NaiveDate {
        set_first_weekday_for_test(Weekday::Mon);
        NaiveDate::from_ymd_opt(2026, 12, 28).unwrap()
    }

    fn at(day: u64, hour: u32) -> i64 {
        (monday() + Days::new(day))
            .and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn occurrence(title: &str, all_day: bool, start: i64, end: i64) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: Arc::new(Event {
                title: title.into(),
                all_day,
                start,
                end,
                ..Event::default()
            }),
            start,
            end,
        }
    }

    /// The days, counted from Monday, whose box names `title`.
    fn on(title: &str, occurrences: &[Occurrence]) -> Vec<usize> {
        days(occurrences, monday(), &Utc)
            .iter()
            .enumerate()
            .filter(|(_, day)| day.html.contains(title))
            .map(|(day, _)| day)
            .collect()
    }

    #[test]
    fn an_all_day_event_is_on_every_day_it_covers() {
        let trip = occurrence("Trip", true, at(1, 0), at(4, 0));
        assert_eq!(on("Trip", &[trip]), [1, 2, 3]);
    }

    #[test]
    fn an_all_day_event_running_past_the_week_stays_inside_it() {
        let before = monday() - Days::new(3);
        let start = before.and_hms_opt(0, 0, 0).unwrap().and_utc();
        let trip = occurrence("Trip", true, start.timestamp_millis(), at(9, 0));
        assert_eq!(on("Trip", &[trip]), [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn an_evening_past_midnight_is_on_the_day_it_starts() {
        let party = occurrence("Party", false, at(3, 20), at(4, 1));
        assert_eq!(on("Party", &[party]), [3]);
    }

    #[test]
    fn an_event_still_running_from_before_the_week_is_on_its_first_day() {
        let night = occurrence("Night shift", false, at(0, 0) - 7_200_000, at(0, 6));
        assert_eq!(on("Night shift", &[night]), [0]);
    }

    /// The time beside `title` on each day that has it.
    fn times(title: &str, o: Occurrence) -> Vec<String> {
        crate::clock_format::set_preference(Some(ClockFormat::Hour24));
        days(&[o], monday(), &Utc)
            .iter()
            .filter(|day| day.html.contains(title))
            .filter_map(|day| {
                let (_, rest) = day.html.split_once("<time>")?;
                Some(rest.split_once("</time>")?.0.to_string())
            })
            .collect()
    }

    #[test]
    fn a_timed_event_of_several_days_is_on_each_and_says_when_it_ends() {
        let fair = occurrence("Fair", false, at(1, 9), at(3, 17));
        assert_eq!(on("Fair", std::slice::from_ref(&fair)), [1, 2, 3]);
        assert_eq!(times("Fair", fair)[1..], ["All day", "until 17:00"]);
        // It ends as Thursday does, so Friday has none of it.
        let fair = occurrence("Fair", false, at(1, 9), at(4, 0));
        assert_eq!(times("Fair", fair)[1..], ["All day", "All day"]);
    }

    #[test]
    fn a_short_event_past_midnight_says_its_times_and_no_date() {
        let party = occurrence("Party", false, at(3, 20), at(4, 1));
        assert_eq!(times("Party", party), ["20:00–01:00"]);
        let night = occurrence("Shift", false, at(0, 0) - 7_200_000, at(0, 6));
        assert_eq!(times("Shift", night), ["until 06:00"]);
    }

    #[test]
    fn a_declined_or_cancelled_event_is_struck_through() {
        use mailrs_domain::calendar::Status;
        use mailrs_domain::invitation::Answer;
        let mut o = occurrence("Lesson", false, at(0, 18), at(0, 19));
        let off = |o: &Occurrence| {
            event(o, monday(), false, &Utc)
                .html
                .contains("class=\"off\"")
        };
        assert!(!off(&o));
        Arc::make_mut(&mut o.event).status = Status::Cancelled;
        assert!(off(&o));
        let event = Arc::make_mut(&mut o.event);
        event.status = Status::default();
        event.my_answer = Some(Answer::No);
        assert!(off(&o));
    }

    #[test]
    fn a_very_long_title_is_cut() {
        let o = occurrence(&"é".repeat(20_000), false, at(0, 9), at(0, 10));
        let piece = event(&o, monday(), false, &Utc);
        assert_eq!(piece.html.matches('é').count(), MOST_LETTERS);
    }

    #[test]
    fn an_event_outside_the_week_is_on_no_day() {
        let ended = occurrence("Ended", false, at(0, 0) - 7_200_000, at(0, 0));
        let later = occurrence("Later", true, at(7, 0), at(8, 0));
        assert!(on("Ended", &[ended]).is_empty());
        assert!(on("Later", &[later]).is_empty());
    }

    #[test]
    fn all_day_events_come_before_timed_ones() {
        let early = occurrence("Early", false, at(0, 1), at(0, 2));
        let bins = occurrence("Bins", true, at(0, 0), at(1, 0));
        let text = &days(&[early, bins], monday(), &Utc)[0].html;
        assert!(text.find("Bins") < text.find("Early"));
    }

    #[test]
    fn what_a_sender_wrote_never_becomes_markup() {
        let mut o = occurrence("<img src=x>", false, at(0, 9), at(0, 10));
        let event = Arc::make_mut(&mut o.event);
        event.place = "</table><style>".into();
        event.description = "<script>steal()</script>1 &lt; 2<br>next".into();
        let page = week_page(&[o], monday(), &Utc);
        assert!(page.contains("&lt;img src=x&gt;"));
        assert!(page.contains("&lt;/table&gt;&lt;style&gt;"));
        assert!(!page.contains("<script>"));
        assert!(page.contains("1 &lt; 2 next"));
        assert_eq!(page.matches("<style>").count(), 1);
    }

    #[test]
    fn long_notes_are_cut_and_empty_ones_take_no_line() {
        let mut o = occurrence("Call", false, at(0, 9), at(0, 10));
        assert!(
            !event(&o, monday(), false, &Utc)
                .html
                .contains("class=\"more\"")
        );
        Arc::make_mut(&mut o.event).description = "é".repeat(5000);
        assert_eq!(
            event(&o, monday(), false, &Utc).html.matches('é').count(),
            MOST_LETTERS
        );
    }

    #[test]
    fn the_page_marks_the_week_across_both_months() {
        let day = monday() + Days::new(2);
        let page = week_page(&[], day, &Utc);
        assert!(page.contains("<h1>28 December – 3 January</h1>"));
        assert!(page.contains("December 2026") && page.contains("January 2027"));
        assert_eq!(page.matches("class=\"in\"").count(), 7);
        assert_eq!(page.matches("<h2>").count(), 7);
    }

    fn percent(heights: [f64; 3]) -> [i64; 3] {
        shares(heights).map(|share| (share * 100.0).round() as i64)
    }

    #[test]
    fn a_full_row_takes_its_height_from_the_others() {
        assert_eq!(percent([34.0, 90.0, 180.0]), [33, 33, 33]);
        assert_eq!(percent([34.0, SHEET / 2.0, 90.0]), [25, 50, 25]);
        assert_eq!(percent([SHEET * 0.45, 60.0, SHEET * 0.32]), [45, 23, 32]);
    }

    #[test]
    fn a_week_too_full_for_one_sheet_keeps_even_rows() {
        assert_eq!(percent([34.0, SHEET * 2.0, 34.0]), [33, 33, 33]);
        assert_eq!(
            percent([SHEET * 0.3, SHEET * 0.3, SHEET * 0.45]),
            [33, 33, 45]
        );
    }

    #[test]
    fn a_week_from_sunday_starts_on_sunday() {
        let day = monday();
        set_first_weekday_for_test(Weekday::Sun);
        let page = week_page(&[], day, &Utc);
        assert!(page.contains("<h1>27 December – 2 January</h1>"));
        assert!(page.find("Sunday 27") < page.find("Monday 28"));
    }
}
