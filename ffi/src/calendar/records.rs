//! What the calendar page says to Swift. Rust builds every record: the
//! words, the lanes, the hours; Swift draws and hands back an
//! [`EventSpotData`] unchanged.

use chrono::{Datelike, NaiveDate};
use mailrs_client::calendar::bar::{Bar, NewEvent, OlderNote};
use mailrs_client::calendar::block::{self, AnswerState};
use mailrs_client::calendar::draft::TypeChoice;
use mailrs_client::calendar::kinds::{self, Look};
use mailrs_client::calendar::range::ViewKind;
use mailrs_client::tasks::calendar::{Item, LaneDay};
use mailrs_domain::calendar::Occurrence;

/// The view on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarViewKind {
    Day,
    Week,
    Month,
    Agenda,
}

impl From<ViewKind> for CalendarViewKind {
    fn from(kind: ViewKind) -> Self {
        match kind {
            ViewKind::Day => CalendarViewKind::Day,
            // The Mac app has no view of days and shows the week.
            ViewKind::Week | ViewKind::Days(_) => CalendarViewKind::Week,
            ViewKind::Month => CalendarViewKind::Month,
            ViewKind::Agenda => CalendarViewKind::Agenda,
        }
    }
}

impl From<CalendarViewKind> for ViewKind {
    fn from(kind: CalendarViewKind) -> Self {
        match kind {
            CalendarViewKind::Day => ViewKind::Day,
            CalendarViewKind::Week => ViewKind::Week,
            CalendarViewKind::Month => ViewKind::Month,
            CalendarViewKind::Agenda => ViewKind::Agenda,
        }
    }
}

/// A kind of new entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventTypeKind {
    Event,
    FocusTime,
    OutOfOffice,
}

impl From<TypeChoice> for EventTypeKind {
    fn from(choice: TypeChoice) -> Self {
        match choice {
            TypeChoice::Event => EventTypeKind::Event,
            TypeChoice::Focus => EventTypeKind::FocusTime,
            TypeChoice::OutOfOffice => EventTypeKind::OutOfOffice,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventTypeData {
    pub kind: EventTypeKind,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ViewChoiceData {
    pub view: CalendarViewKind,
    pub title: String,
}

/// The New Event button.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewEventData {
    pub enabled: bool,
    /// The button's accessible name.
    pub name: String,
    /// The types its menu lists; a menu only when there are several.
    pub types: Vec<EventTypeData>,
}

impl From<&NewEvent> for NewEventData {
    fn from(new: &NewEvent) -> Self {
        NewEventData {
            enabled: new.enabled,
            name: new.name.clone(),
            types: new
                .types
                .iter()
                .map(|choice| EventTypeData {
                    kind: (*choice).into(),
                    title: mailrs_client::calendar::draft::type_name(*choice),
                })
                .collect(),
        }
    }
}

/// The calendar's header.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarBarData {
    pub view: CalendarViewKind,
    /// The title's bold part, "September" or "Monday 21".
    pub title: String,
    /// The year, or the month and year, beside it.
    pub title_rest: String,
    /// The week tag, "W39"; empty for a month.
    pub week: String,
    pub views: Vec<ViewChoiceData>,
    pub previous: String,
    pub next: String,
    pub new_event: NewEventData,
    /// Whether declined events show.
    pub show_declined: bool,
    /// "Offline, last updated 14:32" while the computer has no network or
    /// the last pass failed; none otherwise.
    pub offline: Option<String>,
    /// The note over the list while older events load, or cannot.
    pub older: Option<String>,
    /// Something is loading, so a spinner turns beside the note.
    pub older_busy: bool,
    /// The page that stands in for the grid while no account reaches a
    /// calendar; none otherwise.
    pub empty: Option<CalendarEmptyData>,
}

/// One Connect button on the empty calendar page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarConnectData {
    pub account: i64,
    pub title: String,
}

/// The page that stands in for the grid while no account reaches a
/// calendar: Connect for each Gmail account that waits, then Subscribe to
/// Calendar Link and Add Calendar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarEmptyData {
    pub title: String,
    pub body: String,
    pub connect: Vec<CalendarConnectData>,
    pub link: String,
    /// With nothing to connect, the link is the button to press.
    pub link_suggested: bool,
    /// Adds a calendar account.
    pub add: String,
}

impl CalendarEmptyData {
    pub(crate) fn of(page: mailrs_client::calendar::list::EmptyCalendar) -> Self {
        Self {
            title: page.title,
            body: page.body,
            connect: page
                .connect
                .into_iter()
                .map(|offer| CalendarConnectData {
                    account: offer.account,
                    title: offer.title,
                })
                .collect(),
            link: page.link,
            link_suggested: page.link_suggested,
            add: page.add,
        }
    }
}

impl CalendarBarData {
    pub(crate) fn of(
        bar: &Bar,
        new_event: &NewEvent,
        show_declined: bool,
        offline: Option<String>,
        older: Option<&OlderNote>,
    ) -> CalendarBarData {
        CalendarBarData {
            view: bar.view.into(),
            title: bar.title.clone(),
            title_rest: bar.title_rest.clone(),
            week: bar.week.clone(),
            views: bar
                .views
                .iter()
                .map(|choice| ViewChoiceData {
                    view: choice.view.into(),
                    title: choice.title.clone(),
                })
                .collect(),
            previous: bar.previous.clone(),
            next: bar.next.clone(),
            new_event: new_event.into(),
            show_declined,
            offline,
            older: older.map(|note| note.line.clone()),
            older_busy: older.is_some_and(|note| note.busy),
            empty: None,
        }
    }
}

/// Which occurrence of which event a block draws. Swift hands it back to
/// open the event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct EventSpotData {
    pub account: i64,
    pub calendar: String,
    pub id: String,
    /// The occurrence's own start, in milliseconds.
    pub start: i64,
}

impl EventSpotData {
    pub(crate) fn of(o: &Occurrence) -> EventSpotData {
        EventSpotData {
            account: o.account_id,
            calendar: o.event.calendar.clone(),
            id: o.event.id.clone(),
            start: o.start,
        }
    }
}

/// How the event stands with the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventStateKind {
    Answered,
    Unanswered,
    Tentative,
    Declined,
    Canceled,
}

impl From<AnswerState> for EventStateKind {
    fn from(state: AnswerState) -> Self {
        match state {
            AnswerState::Answered => EventStateKind::Answered,
            AnswerState::Unanswered => EventStateKind::Unanswered,
            AnswerState::Tentative => EventStateKind::Tentative,
            AnswerState::Declined => EventStateKind::Declined,
            AnswerState::Cancelled => EventStateKind::Canceled,
        }
    }
}

/// How the block is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventLookKind {
    Plain,
    OutOfOffice,
    FocusTime,
    Birthday,
}

impl From<Look> for EventLookKind {
    fn from(look: Look) -> Self {
        match look {
            Look::Plain => EventLookKind::Plain,
            Look::Away => EventLookKind::OutOfOffice,
            Look::Focus => EventLookKind::FocusTime,
            Look::Birthday => EventLookKind::Birthday,
        }
    }
}

/// One event's block, the words and marks it carries.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct EventBlockData {
    pub spot: EventSpotData,
    pub title: String,
    /// The time line, "10:00 to 11:30"; empty for an all-day event.
    pub time: String,
    /// The start alone, for a compact block or a lane too narrow for both.
    pub start_time: String,
    /// The block's own color, or its calendar's, as `#rrggbb`; empty when
    /// neither names one and the accent shows.
    pub color: String,
    pub state: EventStateKind,
    pub look: EventLookKind,
    /// A change waits to be sent.
    pub pending: bool,
    /// The time sits beside the title.
    pub compact: bool,
    /// The person may drag it.
    pub movable: bool,
    /// The occurrence's end, in milliseconds, which a drag keeps the
    /// length of.
    pub end: i64,
    /// It covers whole days, as its dates are UTC dates.
    pub all_day: bool,
    /// The zone it is written in, which a move by days keeps the clock in.
    pub zone: String,
    /// What a screen reader says.
    pub spoken: String,
    /// What a screen reader adds: the state, and how to move a movable
    /// block with the keyboard.
    pub hint: String,
    pub tooltip: String,
    /// The task it stands for, in Month and in the agenda: a ring that ticks
    /// it, and a press on the name opens it.
    #[uniffi(default = None)]
    pub task: Option<TaskRingData>,
}

/// A task in the calendar: its ring in its list's color, and its name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskRingData {
    pub id: i64,
    pub title: String,
    pub color: String,
    pub tick_help: String,
    pub tick_name: String,
}

impl From<Item> for TaskRingData {
    fn from(item: Item) -> Self {
        use mailrs_domain::translate::{fill, gettext};
        TaskRingData {
            id: item.id,
            color: mailrs_client::tasks::page::hue_color(item.hue).to_string(),
            tick_help: gettext("Mark done"),
            tick_name: fill(&gettext("Mark done: {title}"), &[("title", &item.title)]),
            title: item.title,
        }
    }
}

/// One day of the Tasks row over the all-day events.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskLaneDayData {
    pub shown: Vec<TaskRingData>,
    /// What "N more" lists, with the words of its button.
    pub rest: Vec<TaskRingData>,
    pub more: Option<String>,
}

impl From<LaneDay> for TaskLaneDayData {
    fn from(day: LaneDay) -> Self {
        let more = (!day.rest.is_empty())
            .then(|| mailrs_client::tasks::calendar::more_words(day.rest.len()));
        TaskLaneDayData {
            shown: day.shown.into_iter().map(Into::into).collect(),
            rest: day.rest.into_iter().map(Into::into).collect(),
            more,
        }
    }
}

impl EventBlockData {
    /// The block for `o`, drawn on `day` when the view shows several, in
    /// the calendar named `calendar_name` and colored `calendar_color`.
    pub(crate) fn of(
        o: &Occurrence,
        calendar_color: &str,
        calendar_name: &str,
        compact: bool,
        movable: bool,
        day: Option<NaiveDate>,
    ) -> EventBlockData {
        let zone = chrono::Local;
        let (full, start) = block::time_words(o, &zone);
        let whole_days = block::is_whole_days(o, &zone);
        let spoken = block::accessible_name(o, calendar_name, day, &zone);
        let hint = block::drag_hint(&o.event, movable);
        EventBlockData {
            spot: EventSpotData::of(o),
            title: o.event.title.clone(),
            time: if whole_days { String::new() } else { full },
            start_time: if whole_days { String::new() } else { start },
            color: o
                .event
                .color
                .clone()
                .unwrap_or_else(|| calendar_color.to_string()),
            state: block::answer_state(&o.event).into(),
            look: kinds::look(&o.event.kind).into(),
            pending: o.event.pending,
            compact,
            movable,
            end: o.end,
            all_day: o.event.all_day,
            zone: o.event.zone.clone(),
            tooltip: spoken.clone(),
            spoken,
            hint,
            task: mailrs_client::tasks::calendar::item_of(o).map(Into::into),
        }
    }
}

/// One day's heading over a grid.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DayHeadingData {
    /// The day as `2026-09-24`.
    pub day: String,
    /// "Thu".
    pub weekday: String,
    pub number: u32,
    pub today: bool,
    /// Where the person works that day, "Home" or "Office".
    pub place: Option<String>,
    pub spoken: String,
}

/// A timed block in a day's column. Hours count from the column's midnight.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TimedBlockData {
    pub block: EventBlockData,
    pub column: u32,
    pub lane: u32,
    pub lanes: u32,
    pub top: f64,
    pub bottom: f64,
    /// How far down it may run on for a second line of title.
    pub reach: f64,
    pub lines: i32,
}

/// An all-day card in the strip over the grid.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StripCardData {
    pub block: EventBlockData,
    pub first: u32,
    pub end: u32,
    pub lane: u32,
}

/// The "N more" card of a crowded column or strip.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MoreCardData {
    pub column: u32,
    pub lane: u32,
    pub top: f64,
    pub bottom: f64,
    /// Sits in the strip, spanning `column` to `end_column`.
    pub all_day: bool,
    pub end_column: u32,
    pub label: String,
    /// What a screen reader names it.
    pub spoken: String,
    pub spots: Vec<EventSpotData>,
}

/// The now line, in today's column.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct NowLineData {
    pub column: u32,
    pub hour: f64,
}

/// The hours of a day outside the working stretch, shaded.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WorkingBandData {
    pub column: u32,
    pub from: f64,
    pub to: f64,
}

/// One bar or chip of a month week row.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MonthBarData {
    pub block: EventBlockData,
    pub first: u32,
    pub span: u32,
    pub line: u32,
    /// It runs over more than one day, so it draws as a bar and not a chip.
    pub multi_day: bool,
    pub starts_before: bool,
    pub ends_after: bool,
}

/// One day cell of a month.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MonthDayData {
    pub day: String,
    pub number: u32,
    pub today: bool,
    pub in_month: bool,
    pub shaded: bool,
    pub place: Option<String>,
    pub spoken: String,
    pub more: Option<MoreCardData>,
}

/// One week row of a month.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MonthWeekData {
    pub height: f64,
    pub days: Vec<MonthDayData>,
    pub bars: Vec<MonthBarData>,
}

/// One row of the agenda or of a search's results.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AgendaRowData {
    pub block: EventBlockData,
    /// "All day", or "10:00-11:30".
    pub when: String,
    /// The place and the calendar, or whichever is known.
    pub subtitle: String,
}

/// One day of the agenda, all-day entries first.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AgendaDayData {
    pub day: String,
    pub heading: String,
    pub rows: Vec<AgendaRowData>,
}

/// What happened to the agenda's days.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum AgendaChange {
    /// A new list: scroll to its top.
    Replace { days: Vec<AgendaDayData> },
    /// The same days read again: keep the scroll.
    Redraw { days: Vec<AgendaDayData> },
    /// Earlier days, to go above the first and keep it where it is. The
    /// last of them may be the day the list already starts with, when an
    /// event that began before the list runs into it: its rows go before
    /// that day's own, under the one heading.
    Prepend { days: Vec<AgendaDayData> },
    /// Later days, to go below the last.
    Append { days: Vec<AgendaDayData> },
    /// The copy holds nothing earlier: say so above the first day.
    NoEarlier,
}

/// The page on screen: a day, a week or a month.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarPageData {
    pub view: CalendarViewKind,
    /// What a screen reader names the grid.
    pub spoken: String,
    pub days: Vec<DayHeadingData>,
    pub timed: Vec<TimedBlockData>,
    pub strip: Vec<StripCardData>,
    pub strip_rows: u32,
    pub more: Vec<MoreCardData>,
    pub now: Option<NowLineData>,
    pub working: Vec<WorkingBandData>,
    /// The month's week rows; empty for a day or a week.
    pub weeks: Vec<MonthWeekData>,
    /// The Tasks row of a day or a week, one entry to a day; empty while no
    /// day on screen has a task.
    #[uniffi(default = [])]
    pub tasks: Vec<TaskLaneDayData>,
}

/// The sizes the page's drawing shares with Rust's placement.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CalendarMetricsData {
    /// One hour's height on the time grid.
    pub hour: f64,
    /// How many minutes a card needs before it clears the minimum height.
    pub short_card_minutes: f64,
    pub most_lanes: u32,
    /// The date heading's height in a month cell.
    pub month_heading: f64,
    /// One line of events in a month week.
    pub month_line: f64,
}

pub(crate) fn weekday_of(day: NaiveDate) -> String {
    use mailrs_domain::translate::{date_locale, gettext};
    day.format_localized(&gettext("%a"), date_locale())
        .to_string()
}

/// The weekday's whole name, which a screen reader says over a column.
pub(crate) fn weekday_name_of(day: NaiveDate) -> String {
    use mailrs_domain::translate::{date_locale, gettext};
    day.format_localized(&gettext("%A"), date_locale())
        .to_string()
}

pub(crate) fn number_of(day: NaiveDate) -> u32 {
    day.day()
}

// ---- The calendar list and the mini month --------------------------------

/// One day of the mini month.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MiniDayData {
    /// `2026-09-24`, which goes back through `go_to`.
    pub day: String,
    pub number: u32,
    pub in_month: bool,
    pub today: bool,
    /// The day the page is on.
    pub picked: bool,
    /// Under the week the grid shows.
    pub in_view: bool,
    pub busy: bool,
    pub spoken: String,
}

/// The mini month: the weeks that hold the month's days.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MiniMonthData {
    pub title: String,
    /// What the arrows are named, which step the mini month only.
    pub previous: String,
    pub next: String,
    pub weekdays: Vec<String>,
    pub days: Vec<MiniDayData>,
}

/// What an account's calendars need before they show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarFixKind {
    Connect,
    GrantAccess,
    SignInAgain,
    ReviewCertificate,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarFixData {
    pub kind: CalendarFixKind,
    pub title: String,
    pub spoken: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarRowItemKind {
    Hide,
    MuteReminders,
    Color,
    Rename,
    Delete,
    Unsubscribe,
    /// Read a subscription by link again now.
    Refresh,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarRowItemData {
    pub kind: CalendarRowItemKind,
    pub title: String,
    pub checked: bool,
}

/// One calendar in the list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarListRowData {
    pub account: i64,
    pub calendar: String,
    pub name: String,
    /// What a screen reader says after the name.
    pub detail: String,
    pub color: String,
    pub shown: bool,
    pub muted: bool,
    /// Why a subscription's last read failed: a quiet mark on the row.
    pub problem: Option<String>,
    pub menu: Vec<CalendarRowItemData>,
}

/// One account's part of the list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarAccountData {
    pub account: i64,
    pub address: String,
    /// What the heading says: the address, or "Subscriptions".
    pub title: String,
    pub heading: bool,
    pub folded: bool,
    pub line: Option<String>,
    pub fix: Option<CalendarFixData>,
    /// It holds calendars and no mail, so its heading carries its menu.
    pub calendar_only: bool,
    pub rows: Vec<CalendarListRowData>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HiddenCalendarData {
    pub account: i64,
    pub calendar: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AddCalendarKind {
    New,
    Subscribe,
    Holidays,
}

/// What Add Calendar offers one account.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AddCalendarData {
    pub account: i64,
    pub address: String,
    pub kinds: Vec<AddCalendarKind>,
}

/// One color a calendar can take.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarColorData {
    pub hex: String,
    pub name: String,
}

/// The calendar sidebar: the mini month and the calendar list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarSidebarData {
    pub mini: MiniMonthData,
    pub accounts: Vec<CalendarAccountData>,
    /// The Birthdays toggle, on or off.
    pub birthdays: bool,
    /// Whether there is a Tasks toggle: Tasks can be turned off.
    #[uniffi(default = true)]
    pub tasks_enabled: bool,
    /// The Tasks toggle, on or off.
    #[uniffi(default = true)]
    pub tasks: bool,
    pub hidden_title: Option<String>,
    pub hidden: Vec<HiddenCalendarData>,
    pub add: Vec<AddCalendarData>,
    /// Add Calendar's item for a calendar link, which needs no account.
    pub link_title: String,
    /// The heading over it, when accounts' own items stand above it.
    pub link_heading: Option<String>,
    pub colors: Vec<CalendarColorData>,
    pub original_color: String,
}

/// One "Waiting for your answer" card.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WaitingCardData {
    pub spot: EventSpotData,
    pub title: String,
    /// "Wed 15:00".
    pub when: String,
    /// What a screen reader adds to the title.
    pub detail: String,
    /// The thread the invitation arrived in, when the store still holds it.
    pub mail: Option<crate::ThreadKey>,
    pub mail_name: String,
}

/// How an edit to the calendar list went.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum CalendarEditOutcome {
    /// The copy took it; `line` says so when there is something to say.
    Done {
        line: Option<String>,
    },
    /// The account has not granted the permission yet.
    NeedsPermission,
    Failed {
        line: String,
    },
    /// The calendar closed first, and nothing was done.
    Closed,
}

impl MiniMonthData {
    pub(crate) fn of(mini: &mailrs_client::calendar::list::Mini) -> Self {
        use mailrs_domain::translate::gettext;
        Self {
            title: mini.title.clone(),
            previous: gettext("Previous Month"),
            next: gettext("Next Month"),
            weekdays: mini.weekdays.clone(),
            days: mini
                .days
                .iter()
                .map(|d| MiniDayData {
                    day: d.day.to_string(),
                    number: d.number,
                    in_month: d.in_month,
                    today: d.today,
                    picked: d.picked,
                    in_view: d.in_view,
                    busy: d.busy,
                    spoken: d.spoken.clone(),
                })
                .collect(),
        }
    }
}

impl CalendarSidebarData {
    pub(crate) fn of(side: &mailrs_client::calendar::list::Sidebar) -> Self {
        use mailrs_client::calendar::list::{AddKind, FixKind, ItemKind};
        Self {
            mini: MiniMonthData::of(&side.mini),
            accounts: side
                .accounts
                .iter()
                .map(|a| CalendarAccountData {
                    account: a.account,
                    address: a.address.clone(),
                    title: a.title.clone(),
                    heading: a.heading,
                    folded: a.folded,
                    line: a.line.clone(),
                    fix: a.fix.as_ref().map(|f| CalendarFixData {
                        kind: match f.kind {
                            FixKind::Connect => CalendarFixKind::Connect,
                            FixKind::GrantAccess => CalendarFixKind::GrantAccess,
                            FixKind::SignInAgain => CalendarFixKind::SignInAgain,
                            FixKind::ReviewCertificate => CalendarFixKind::ReviewCertificate,
                        },
                        title: f.title.clone(),
                        spoken: f.spoken.clone(),
                    }),
                    calendar_only: a.calendar_only,
                    rows: a
                        .rows
                        .iter()
                        .map(|r| CalendarListRowData {
                            account: r.account,
                            calendar: r.calendar.clone(),
                            name: r.name.clone(),
                            detail: r.detail.clone(),
                            color: r.color.clone(),
                            shown: r.shown,
                            muted: r.muted,
                            problem: r.problem.clone(),
                            menu: r
                                .menu
                                .iter()
                                .map(|i| CalendarRowItemData {
                                    kind: match i.kind {
                                        ItemKind::Hide => CalendarRowItemKind::Hide,
                                        ItemKind::MuteReminders => {
                                            CalendarRowItemKind::MuteReminders
                                        }
                                        ItemKind::Color => CalendarRowItemKind::Color,
                                        ItemKind::Rename => CalendarRowItemKind::Rename,
                                        ItemKind::Delete => CalendarRowItemKind::Delete,
                                        ItemKind::Unsubscribe => CalendarRowItemKind::Unsubscribe,
                                        ItemKind::Refresh => CalendarRowItemKind::Refresh,
                                    },
                                    title: i.title.clone(),
                                    checked: i.checked,
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
            birthdays: side.birthdays,
            tasks_enabled: true,
            tasks: true,
            hidden_title: side.hidden_title.clone(),
            hidden: side
                .hidden
                .iter()
                .map(|h| HiddenCalendarData {
                    account: h.account,
                    calendar: h.calendar.clone(),
                    title: h.title.clone(),
                })
                .collect(),
            add: side
                .add
                .iter()
                .map(|a| AddCalendarData {
                    account: a.account,
                    address: a.address.clone(),
                    kinds: a
                        .kinds
                        .iter()
                        .map(|k| match k {
                            AddKind::New => AddCalendarKind::New,
                            AddKind::Subscribe => AddCalendarKind::Subscribe,
                            AddKind::Holidays => AddCalendarKind::Holidays,
                        })
                        .collect(),
                })
                .collect(),
            link_title: side.link_title.clone(),
            link_heading: side.link_heading.clone(),
            colors: side
                .colors
                .iter()
                .map(|c| CalendarColorData {
                    hex: c.hex.clone(),
                    name: c.name.clone(),
                })
                .collect(),
            original_color: side.original_color.clone(),
        }
    }
}

/// A sheet that asks for a name, a color or an address.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarSheetData {
    pub heading: String,
    pub body: Option<String>,
    /// What the field starts with.
    pub text: String,
    /// The index of the color the swatches start on, into the sidebar's colors.
    pub color: u32,
}

/// A question before something goes, with its verb.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CalendarAskData {
    pub heading: String,
    pub body: String,
    pub verb: String,
    pub destructive: bool,
}

/// One region's holiday calendar, and whether the account has it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HolidayRegionData {
    pub id: String,
    pub title: String,
    pub added: bool,
    /// What a screen reader says of the switch.
    pub spoken: String,
}
