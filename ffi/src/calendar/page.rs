//! The calendar page the main window shows: a day, a week or a month, read
//! through the calendar run of `mailrs_client` and drawn as records. One
//! handle is one page; closing it drops every answer still on its way.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use chrono::{Datelike, Days, NaiveDate};
use futures::future::LocalBoxFuture;
use mailrs_client::calendar::bar::OlderNote;
use mailrs_client::calendar::bar::{self, CalendarAccount, Calendars};
use mailrs_client::calendar::core_calendar::{self, CoreCalendar};
use mailrs_client::calendar::list;
use mailrs_client::calendar::range::{Range, ViewKind};
use mailrs_client::calendar::run;
use mailrs_client::calendar::run::{
    Answer, CalendarRun, Changes, Desk, Effects, Older, PageId, Place, Shows, SidebarRead,
    Unreached, Work,
};
use mailrs_client::calendar::{agenda, drag, grid, kinds, month, range, shown};
use mailrs_client::calendar_layout as layout;
use mailrs_client::calendar_words as words;
use mailrs_client::settings::Change;
use mailrs_domain::calendar::{Calendar, Event, Occurrence};
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{Account, AccountId, EpochMillis};
use mailrs_sync::calendar_copy::Listed;
use mailrs_sync::calendar_copy::event_change::{EventChange, Undo};
use mailrs_sync::{Offers, Permitted, Waiting, Withheld};

use super::details::EventDetailsData;
use super::records::{
    AgendaChange, AgendaDayData, AgendaRowData, CalendarAskData, CalendarBarData,
    CalendarEditOutcome, CalendarEmptyData, CalendarMetricsData, CalendarPageData,
    CalendarSheetData, CalendarSidebarData, CalendarViewKind, DayHeadingData, EventBlockData,
    EventSpotData, HolidayRegionData, MonthBarData, MonthDayData, MonthWeekData, MoreCardData,
    NowLineData, StripCardData, TaskLaneDayData, TimedBlockData, WaitingCardData, WorkingBandData,
};
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// Where the page goes. Swift implements it; every call comes on the
/// owner's thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait CalendarSink: Send + Sync {
    /// The header: the title, the view switch, the arrows and New Event.
    fn bar(&self, bar: CalendarBarData);
    /// The page, in place of what was drawn.
    fn page(&self, page: CalendarPageData);
    /// Scrolls the time grid so `hour` is at its top.
    fn scroll(&self, hour: f64);
    /// What the agenda gained or lost.
    fn agenda(&self, change: AgendaChange);
    /// The mini month and the calendar list.
    fn sidebar(&self, sidebar: CalendarSidebarData);
    /// The invitations waiting for an answer, soonest first.
    fn waiting(&self, cards: Vec<WaitingCardData>);
    /// What a search found, a heading per day, soonest first, or why there
    /// is nothing to list.
    fn results(&self, days: Vec<AgendaDayData>, none: Option<String>);
    /// An event to show open: Show in Calendar, a waiting card, a reminder
    /// or a search result asked for it, and its day has drawn. Not named
    /// `open`, which a callback method cannot be in the C header.
    fn show_details(&self, details: EventDetailsData);
    /// A run of keyboard nudges on `spot` went out, and `done` says whether
    /// the move was written. The card the presses moved goes back to the
    /// copy's own place unless it was.
    fn nudge_over(&self, spot: EventSpotData, done: bool);
}

/// Lets this crate's tests hold an answer back until the calendar closed.
#[cfg(feature = "fake")]
pub trait CalendarHold: Send + Sync {
    /// Awaited once the work is done and before the answer is drawn.
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn CalendarHold>;

static NEXT_CALENDAR: AtomicU64 = AtomicU64::new(0);

/// A calendar Swift has open, on the owner.
pub(crate) struct OpenCalendar {
    pub(super) owned: RcWeak<Owned>,
    /// The key the owner files this calendar under.
    pub(super) key: u64,
    pub(super) sink: Arc<dyn CalendarSink>,
    run: RefCell<Option<Rc<CalendarRun>>>,
    page: Cell<PageId>,
    pub(super) closed: Cell<bool>,
    on_screen: Cell<bool>,
    kind: Cell<ViewKind>,
    pub(super) day: Cell<NaiveDate>,
    search: RefCell<String>,
    pub(super) accounts: RefCell<Vec<CalendarAccount>>,
    pub(super) calendars: RefCell<Calendars>,
    pub(super) hidden: RefCell<HashSet<(AccountId, String)>>,
    /// What the page last read, for a redraw that reads nothing.
    pub(super) found: RefCell<Vec<Occurrence>>,
    /// The page last sent, so a size that changes nothing sends nothing.
    sent: RefCell<Option<CalendarPageData>>,
    /// The size of the month Swift draws in.
    size: Cell<Option<(f64, f64)>>,
    /// What the list says about older events.
    older: RefCell<Option<OlderNote>>,
    /// What the copy listed and the mini month's busy days, for a redraw of
    /// the sidebar that reads nothing.
    listed: RefCell<Vec<Listed>>,
    busy_days: RefCell<HashSet<NaiveDate>>,
    /// The month a step of the mini month moved to, and the day the page was
    /// on then: the mini month follows the page again once it moves.
    mini_stepped: Cell<Option<(NaiveDate, NaiveDate)>>,
    /// The sidebar last sent.
    sidebar_sent: RefCell<Option<CalendarSidebarData>>,
    /// The first day the agenda lists, which earlier days go above.
    agenda_first: RefCell<Option<String>>,
    /// The run of keyboard nudges waiting for the keyboard to rest.
    pub(super) nudging: RefCell<Option<super::drag::Nudging>>,
    /// The quick create popovers Swift has open, by token.
    pub(super) quicks: RefCell<std::collections::HashMap<u64, super::quick::Open>>,
    pub(super) next_quick: Cell<u64>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// The date heading's height and a line's in a month cell, which Swift
/// draws with ([`CalendarMetricsData`]).
const MONTH_HEADING: i32 = 26;
const MONTH_LINE: i32 = 22;

/// The view, as the run sees it. The run owns the ports and the view owns
/// the run, so the ports hold the view weakly.
struct Ports(RcWeak<OpenCalendar>);

impl Ports {
    fn open(&self) -> Option<Rc<OpenCalendar>> {
        self.0.upgrade()
    }
}

fn closed<T>() -> Result<T, String> {
    Err("the calendar closed".to_string())
}

impl OpenCalendar {
    pub(super) fn run(&self) -> Option<Rc<CalendarRun>> {
        self.run.borrow().clone()
    }

    pub(super) fn live(&self) -> bool {
        !self.closed.get() && self.on_screen.get()
    }

    /// The grid actually on screen: the agenda reads the month's range.
    pub(super) fn effective_kind(&self) -> ViewKind {
        match self.kind.get() {
            ViewKind::Agenda => ViewKind::Month,
            other => other,
        }
    }

    fn range(&self) -> Range {
        Range::around(self.effective_kind(), self.day.get())
    }

    pub(super) fn birthday_accounts(&self) -> Vec<AccountId> {
        let Some(owned) = self.owned.upgrade() else {
            return Vec::new();
        };
        let settings = owned.settings.settings();
        let accounts = self.accounts.borrow();
        core_calendar::birthday_accounts(
            &settings,
            accounts.iter().map(|(account, _, _)| account),
            owned.core.demo,
        )
    }

    fn account_ids(&self) -> Vec<AccountId> {
        self.accounts
            .borrow()
            .iter()
            .map(|(account, _, _)| account.id)
            .collect()
    }

    pub(super) fn owned_now(&self) -> Option<Rc<Owned>> {
        self.owned.upgrade()
    }

    pub(super) fn core_calendar(&self) -> Option<CoreCalendar> {
        self.owned
            .upgrade()
            .map(|owned| CoreCalendar(Rc::clone(&owned.core)))
    }

    /// Holds `answer` back for a test until the calendar closed.
    pub(super) fn held<T: 'static>(
        &self,
        what: &'static str,
        answer: Answer<'static, T>,
    ) -> Answer<'static, T> {
        #[cfg(feature = "fake")]
        if let Some(hold) = self.hold.clone() {
            return Box::pin(async move {
                let value = answer.await;
                if let Some(wait) = hold.answering(what) {
                    wait.await;
                }
                value
            });
        }
        let _ = what;
        answer
    }

    /// Sends the header.
    /// The month the mini month shows: the page's, unless a step moved it
    /// since the page last moved.
    fn mini_month(&self) -> NaiveDate {
        match self.mini_stepped.get() {
            Some((day, month)) if day == self.day.get() => month,
            _ => self.day.get(),
        }
    }

    /// Moves the mini month by `by` months and reads its busy days; the page
    /// stays where it is.
    fn step_mini(&self, by: i32) {
        let month = list::adjacent_month(self.mini_month(), by);
        self.mini_stepped.set(Some((self.day.get(), month)));
        if let Some(run) = self.run() {
            run.read_sidebar(false);
        }
    }

    /// Sends the mini month and the calendar list as the copy and the
    /// settings say them now, when they differ from what was sent.
    pub(crate) fn show_sidebar(&self) {
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        if !self.live() {
            return;
        }
        let settings = owned.settings.settings();
        let listed = self.listed.borrow();
        let rows: Vec<(Account, Offers, Withheld, Vec<Calendar>)> = self
            .accounts
            .borrow()
            .iter()
            .map(|(account, offers, withheld)| {
                let calendars = listed
                    .iter()
                    .find(|one| one.account_id == account.id)
                    .map(|one| one.calendars.clone())
                    .unwrap_or_default();
                (account.clone(), *offers, *withheld, calendars)
            })
            .collect();
        let unlisted = listed
            .iter()
            .map(|one| (one.account_id, one.unlisted.iter().cloned().collect()))
            .collect();
        let problems = listed
            .iter()
            .map(|one| (one.account_id, one.problems.clone()))
            .collect();
        let accounts = list::take_off_the_list(
            list::with_problems(
                list::sidebar_accounts(&rows, |id| {
                    owned.core.missed(id, mailrs_sync::Missing::Calendar)
                }),
                &problems,
            ),
            &unlisted,
        );
        let day = self.day.get();
        let band = match self.kind.get() {
            ViewKind::Agenda => None,
            kind => list::in_view(kind, day),
        };
        let mini = list::mini_month(
            self.mini_month(),
            day,
            band,
            chrono::Local::now().date_naive(),
            &self.busy_days.borrow(),
        );
        let folded: HashSet<String> = settings
            .folded_calendar_accounts
            .iter()
            .map(|a| a.to_lowercase())
            .collect();
        let muted: HashSet<String> = settings.muted_calendars.iter().cloned().collect();
        let side = list::sidebar(
            &accounts,
            mini,
            &folded,
            &muted,
            settings.show_contact_birthdays,
        );
        let mut data = CalendarSidebarData::of(&side);
        data.tasks_enabled = settings.tasks_enabled;
        data.tasks = settings.show_tasks_in_calendar;
        if self.sidebar_sent.borrow().as_ref() != Some(&data) {
            self.sidebar_sent.replace(Some(data.clone()));
            self.sink.sidebar(data);
        }
    }

    pub(crate) fn show_bar(&self) {
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        let show_declined = owned.settings.settings().show_declined_events;
        let accounts = self.accounts.borrow();
        let offered = bar::offered(&accounts, &self.calendars.borrow(), &self.hidden.borrow());
        let new_event = bar::new_event(&offered, |id| bar::offers_of(&accounts, id));
        let header = bar::bar(self.kind.get(), self.day.get());
        let last = owned
            .calendar_last_synced
            .get()
            .map(mailrs_client::clock_format::time_text);
        let offline = words::offline_line(
            owned.core.network(),
            owned.calendar_sync_failed.get(),
            last.as_deref(),
        );
        let mut data = CalendarBarData::of(
            &header,
            &new_event,
            show_declined,
            offline,
            self.older.borrow().as_ref(),
        );
        data.empty = list::empty_page(&accounts).map(CalendarEmptyData::of);
        self.sink.bar(data);
    }

    /// The color and name of the calendar `o` is on, empty when the
    /// calendar list has not arrived.
    fn colour_name(&self, o: &Occurrence) -> (String, String) {
        // A task is on no calendar; it says Tasks where an event says its own.
        if mailrs_client::tasks::calendar::task_of(o).is_some() {
            return (String::new(), mailrs_domain::translate::gettext("Tasks"));
        }
        match self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
        {
            Some(calendar) => (calendar.color.clone(), calendar.name.clone()),
            None => (String::new(), String::new()),
        }
    }

    /// Whether the person may drag `o`.
    pub(super) fn movable(&self, o: &Occurrence) -> bool {
        let access = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .map(|c| c.access);
        let (offers, withheld) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == o.account_id)
            .map_or((false, true), |(_, offers, withheld)| {
                (offers.calendar, withheld.calendar)
            });
        access.is_some_and(|access| drag::can_move(o, access, offers, withheld))
    }

    /// Whether declined events show, and the event waiting to open.
    fn keeping(&self) -> (bool, Option<(AccountId, String, String, EpochMillis)>) {
        let show_declined = self
            .owned
            .upgrade()
            .is_some_and(|owned| owned.settings.settings().show_declined_events);
        (show_declined, self.run().and_then(|run| run.pending()))
    }

    /// The month: six week rows folded to the height Swift reported, or to
    /// what each needs before it reported any.
    fn month_page(&self, owned: &Rc<Owned>, found: Vec<Occurrence>) -> CalendarPageData {
        let settings = owned.settings.settings();
        let zone = chrono::Local;
        let range = self.range();
        let month = range.month();
        let days: Vec<NaiveDate> = (0..(month::WEEKS * 7) as u64)
            .map(|i| range.first + Days::new(i))
            .collect();
        let places = kinds::workplaces(&found, &days, &zone);
        let (show_declined, pending) = self.keeping();
        let found: Vec<Occurrence> = found
            .into_iter()
            .filter(|o| shown::keep(o, show_declined, pending.as_ref()))
            .collect();
        let (heading, line) = (MONTH_HEADING, MONTH_LINE);
        let needs: Vec<usize> = month::weeks(range, &found, &[], &zone)
            .iter()
            .map(|week| week.needs)
            .collect();
        let (heights, fits): (Vec<i32>, Vec<usize>) = match self.size.get() {
            Some((_, height)) => {
                let heights = layout::week_heights(&needs, height as i32, heading, line);
                let fits = heights
                    .iter()
                    .map(|&h| layout::week_rows(h, heading, line))
                    .collect();
                (heights, fits)
            }
            None => (
                needs
                    .iter()
                    .map(|&n| heading + n.max(1) as i32 * line)
                    .collect(),
                Vec::new(),
            ),
        };
        let laid = month::weeks(range, &found, &fits, &zone);
        let today = chrono::Local::now().date_naive();
        let mut weeks = Vec::new();
        for (week, row) in laid.iter().enumerate() {
            let fit = fits.get(week).copied().unwrap_or(row.needs).max(1);
            let bars = row
                .bars
                .iter()
                .map(|bar| {
                    let o = &found[bar.index];
                    let (colour, name) = self.colour_name(o);
                    let first_cell = week * 7 + bar.first;
                    let mut block = EventBlockData::of(
                        o,
                        &colour,
                        &name,
                        true,
                        self.movable(o),
                        Some(days[first_cell]),
                    );
                    if bar.multi_day {
                        // A bar cut at a week's edge still names the whole
                        // span of its event.
                        block.spoken = words::bar_words(o, &name, &zone);
                        block.tooltip = block.spoken.clone();
                    }
                    MonthBarData {
                        block,
                        first: bar.first as u32,
                        span: bar.span as u32,
                        line: bar.line as u32,
                        multi_day: bar.multi_day,
                        starts_before: bar.starts_before,
                        ends_after: bar.ends_after,
                    }
                })
                .collect();
            let cells = (0..7)
                .map(|column| {
                    let day = days[week * 7 + column];
                    let place = places.get(week * 7 + column).cloned().flatten();
                    let more = row
                        .more
                        .iter()
                        .find(|(c, _)| *c == column)
                        .map(|(_, hidden)| {
                            let mut in_day = month::day_occurrences(&found, day);
                            in_day.sort_by_key(|o| (!o.event.all_day, o.start));
                            MoreCardData {
                                column: column as u32,
                                lane: (fit - 1) as u32,
                                top: 0.0,
                                bottom: 0.0,
                                all_day: false,
                                end_column: column as u32 + 1,
                                label: words::more_count_words(hidden.len()),
                                spoken: words::month_more_words(hidden.len(), day),
                                spots: in_day.into_iter().map(EventSpotData::of).collect(),
                            }
                        });
                    MonthDayData {
                        day: day.to_string(),
                        number: day.day(),
                        today: day == today,
                        in_month: day.month() == month.month() && day.year() == month.year(),
                        shaded: !settings.working_hours.is_working_day(day.weekday()),
                        spoken: kinds::heading_words(
                            &words::full_date_words(day),
                            place.as_deref(),
                        ),
                        place,
                        more,
                    }
                })
                .collect();
            weeks.push(MonthWeekData {
                height: f64::from(heights.get(week).copied().unwrap_or(0)),
                days: cells,
                bars,
            });
        }
        let (title, rest, week) = range.title();
        let mut page = empty_page(ViewKind::Month);
        page.spoken = [title, rest, week]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        page.weeks = weeks;
        // The weekday names over the columns: the first week's days say them.
        page.days = days
            .iter()
            .take(7)
            .map(|&day| DayHeadingData {
                day: day.to_string(),
                weekday: super::records::weekday_of(day),
                number: super::records::number_of(day),
                today: false,
                place: None,
                spoken: super::records::weekday_name_of(day),
            })
            .collect();
        page
    }

    /// The agenda's days for `found`, each row worded as the list says it.
    fn agenda_days(&self, found: &[Occurrence]) -> Vec<AgendaDayData> {
        let zone = chrono::Local;
        agenda::days_of(found, &zone)
            .into_iter()
            .map(|(day, occurrences)| AgendaDayData {
                day: day.to_string(),
                heading: words::full_date_words(day),
                rows: occurrences.iter().map(|o| self.agenda_row(o)).collect(),
            })
            .collect()
    }

    pub(super) fn agenda_row(&self, o: &Occurrence) -> AgendaRowData {
        let zone = chrono::Local;
        let (colour, name) = self.colour_name(o);
        let mut block = EventBlockData::of(o, &colour, &name, true, self.movable(o), None);
        block.spoken = agenda::row_words(o, &name, &zone);
        block.tooltip = block.spoken.clone();
        AgendaRowData {
            when: words::agenda_span_words(o, &zone),
            subtitle: words::agenda_subtitle_words(&o.event.place, &name),
            block,
        }
    }

    /// `found` without the declined events the settings hide.
    fn kept(&self, found: Vec<Occurrence>, first: NaiveDate, last: NaiveDate) -> Vec<Occurrence> {
        let (show_declined, pending) = self.keeping();
        agenda::keep_agenda_events(found, show_declined, pending.as_ref(), first, last)
    }

    /// Sends what the agenda gained or lost.
    fn say_agenda(&self, change: AgendaChange) {
        match &change {
            AgendaChange::Replace { days } | AgendaChange::Redraw { days } => {
                self.agenda_first
                    .replace(days.first().map(|d| d.day.clone()));
            }
            AgendaChange::Prepend { days } => {
                if let Some(first) = days.first() {
                    self.agenda_first.replace(Some(first.day.clone()));
                }
            }
            AgendaChange::Append { .. } | AgendaChange::NoEarlier => {}
        }
        self.sink.agenda(change);
    }

    /// Redraws the month from what the page last read, as when Swift
    /// reports a size that folds its rows differently.
    fn redraw_month(&self) {
        if !self.live() || self.kind.get() != ViewKind::Month {
            return;
        }
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        let found = self.found.borrow().clone();
        let page = self.month_page(&owned, found);
        if self.sent.borrow().as_ref() == Some(&page) {
            return;
        }
        self.sent.replace(Some(page.clone()));
        self.sink.page(page);
    }

    /// The page for `found`, over the range on screen.
    fn page_of(&self, found: Vec<Occurrence>) -> CalendarPageData {
        let Some(owned) = self.owned.upgrade() else {
            return empty_page(self.kind.get());
        };
        // The agenda draws from its own changes.
        match self.kind.get() {
            ViewKind::Agenda => return empty_page(ViewKind::Agenda),
            ViewKind::Month => return self.month_page(&owned, found),
            ViewKind::Day | ViewKind::Week | ViewKind::Days(_) => {}
        }
        let settings = owned.settings.settings();
        let zone = chrono::Local;
        let range = self.range();
        let days: Vec<NaiveDate> = (0..range.days)
            .map(|i| range.first + Days::new(u64::from(i)))
            .collect();
        // Working locations leave `found` below, so their words under each
        // day's heading come from the whole read.
        let places = kinds::workplaces(&found, &days, &zone);
        let pending = self.run().and_then(|run| run.pending());
        let found: Vec<Occurrence> = found
            .into_iter()
            .filter(|o| shown::keep(o, settings.show_declined_events, pending.as_ref()))
            .collect();
        // The Tasks row takes the tasks; the grid and the all-day row draw
        // the events.
        let tasks = mailrs_client::tasks::calendar::lane(&days, &found)
            .into_iter()
            .map(TaskLaneDayData::from)
            .collect();
        let found: Vec<Occurrence> = found
            .into_iter()
            .filter(|o| mailrs_client::tasks::calendar::task_of(o).is_none())
            .collect();
        let colour_name = |o: &Occurrence| self.colour_name(o);
        let movable = |o: &Occurrence| self.movable(o);
        let today = chrono::Local::now().date_naive();
        let headings = days
            .iter()
            .zip(
                places
                    .iter()
                    .map(Option::as_ref)
                    .chain(std::iter::repeat(None)),
            )
            .map(|(&day, place)| {
                let full = words::full_date_words(day);
                DayHeadingData {
                    day: day.to_string(),
                    weekday: super::records::weekday_of(day),
                    number: super::records::number_of(day),
                    today: day == today,
                    place: place.cloned(),
                    spoken: kinds::heading_words(&full, place.map(String::as_str)),
                }
            })
            .collect();
        let columns = grid::place(&days, &found, &zone);
        let mut timed = Vec::new();
        let mut more = Vec::new();
        for (column, placed) in columns.iter().enumerate() {
            for card in &placed.cards {
                let o = &found[card.index];
                let (colour, name) = colour_name(o);
                timed.push(TimedBlockData {
                    block: EventBlockData::of(
                        o,
                        &colour,
                        &name,
                        card.compact,
                        movable(o),
                        card.named_day,
                    ),
                    column: column as u32,
                    lane: card.lane as u32,
                    lanes: card.lanes as u32,
                    top: card.top,
                    bottom: card.bottom,
                    reach: card.reach,
                    lines: card.lines,
                });
            }
            for group in &placed.more {
                more.push(MoreCardData {
                    column: column as u32,
                    lane: (mailrs_client::calendar_layout::MOST_LANES - 1) as u32,
                    top: group.top,
                    bottom: group.bottom,
                    all_day: false,
                    end_column: column as u32 + 1,
                    label: grid::more_label(group.hidden.len()),
                    spoken: grid::more_label(group.hidden.len()),
                    spots: group
                        .hidden
                        .iter()
                        .map(|&i| super::records::EventSpotData::of(&found[i]))
                        .collect(),
                });
            }
        }
        let laid = grid::strip(&days, &found, &zone);
        let strip = laid
            .cards
            .iter()
            .map(|card| {
                let o = &found[card.index];
                let (colour, name) = colour_name(o);
                StripCardData {
                    block: EventBlockData::of(
                        o,
                        &colour,
                        &name,
                        true,
                        movable(o),
                        (days.len() > 1).then(|| days[card.first]),
                    ),
                    first: card.first as u32,
                    end: card.end as u32,
                    lane: card.lane as u32,
                }
            })
            .collect();
        for group in &laid.more {
            more.push(MoreCardData {
                column: group.first as u32,
                lane: group.lane as u32,
                top: 0.0,
                bottom: 0.0,
                all_day: true,
                end_column: group.end as u32,
                label: grid::more_label(group.hidden.len()),
                spoken: grid::more_label(group.hidden.len()),
                spots: group
                    .hidden
                    .iter()
                    .map(|&i| super::records::EventSpotData::of(&found[i]))
                    .collect(),
            });
        }
        let now = mailrs_sync::now_millis();
        let now_line = grid::now_column(now, &days, &zone).map(|(column, hour)| NowLineData {
            column: column as u32,
            hour,
        });
        let working = working_bands(&settings.working_hours, &days);
        let (title, rest, week) = range.title();
        let spoken = [title, rest, week]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        CalendarPageData {
            view: range.kind.into(),
            spoken,
            days: headings,
            timed,
            strip,
            strip_rows: laid.rows as u32,
            more,
            now: now_line,
            working,
            weeks: Vec::new(),
            tasks,
        }
    }
}

fn empty_page(view: ViewKind) -> CalendarPageData {
    CalendarPageData {
        view: view.into(),
        spoken: String::new(),
        days: Vec::new(),
        timed: Vec::new(),
        strip: Vec::new(),
        strip_rows: 0,
        more: Vec::new(),
        now: None,
        working: Vec::new(),
        weeks: Vec::new(),
        tasks: Vec::new(),
    }
}

/// The hours outside the working stretch, per column, as runs.
fn working_bands(
    hours: &mailrs_domain::calendar::hours::WorkingHours,
    days: &[NaiveDate],
) -> Vec<WorkingBandData> {
    let mut bands = Vec::new();
    for (column, day) in days.iter().enumerate() {
        let weekday = day.weekday();
        let mut from: Option<u32> = None;
        for hour in 0..=24u32 {
            let shaded = hour < 24 && hours.hour_shaded(weekday, hour);
            match (shaded, from) {
                (true, None) => from = Some(hour),
                (false, Some(start)) => {
                    bands.push(WorkingBandData {
                        column: column as u32,
                        from: f64::from(start),
                        to: f64::from(hour),
                    });
                    from = None;
                }
                _ => {}
            }
        }
    }
    bands
}

impl Desk for Ports {
    fn accounts(&self) -> Vec<AccountId> {
        self.open()
            .map(|open| open.account_ids())
            .unwrap_or_default()
    }

    fn waiting_accounts(&self) -> Vec<AccountId> {
        self.open()
            .map(|open| {
                open.accounts
                    .borrow()
                    .iter()
                    .filter(|(_, offers, withheld)| offers.calendar && !withheld.calendar)
                    .map(|(account, _, _)| account.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn shows(&self, place: Place) -> Shows {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return Shows::Away;
        };
        match place {
            Place::Page(id) if id == open.page.get() => Shows::Range(open.range()),
            Place::Page(_) => Shows::Away,
            Place::Search => Shows::Text(open.search.borrow().trim().to_string()),
            Place::Open => Shows::Calendar,
            Place::Scroll(_)
            | Place::Sidebar
            | Place::Waiting
            | Place::List
            | Place::Older
            | Place::Next => Shows::Anything,
        }
    }

    fn pages(&self) -> Vec<(PageId, Range)> {
        match self.open().filter(|open| !open.closed.get()) {
            Some(open) => vec![(open.page.get(), open.range())],
            None => Vec::new(),
        }
    }

    fn showing_list(&self) -> bool {
        self.open()
            .is_some_and(|open| open.kind.get() == ViewKind::Agenda)
    }

    fn mini(&self) -> Range {
        let month = self
            .open()
            .map_or_else(|| self.today(), |open| open.mini_month());
        Range::around(ViewKind::Month, month)
    }

    fn wanted_from(&self) -> EpochMillis {
        let Some(open) = self.open() else { return 0 };
        match open.kind.get() {
            ViewKind::Agenda => {
                mailrs_client::calendar::run::day_span(
                    range::agenda_window(open.day.get()).0,
                    range::agenda_window(open.day.get()).0,
                )
                .0
            }
            _ => open.range().span(&chrono::Local).0,
        }
    }

    fn list_window(&self) -> (NaiveDate, NaiveDate) {
        let day = self
            .open()
            .map_or_else(|| self.today(), |open| open.day.get());
        range::agenda_window(day)
    }

    fn today(&self) -> NaiveDate {
        chrono::Local::now().date_naive()
    }

    fn now(&self) -> EpochMillis {
        mailrs_sync::now_millis()
    }

    fn network(&self) -> bool {
        self.open()
            .and_then(|open| open.owned.upgrade())
            .is_some_and(|owned| owned.core.network())
    }
}

impl Effects for Ports {
    fn occurrences(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Answer<'_, Result<Vec<Occurrence>, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        let birthdays = open.birthday_accounts();
        // Cancelled events show beside declined ones, under the same switch.
        let (cancelled, tasks) = open.owned.upgrade().map_or((false, false), |owned| {
            let settings = owned.settings.settings();
            (
                settings.show_declined_events,
                settings.tasks_enabled && settings.show_tasks_in_calendar,
            )
        });
        open.held(
            "page",
            calendar.occurrences(accounts, birthdays, cancelled, tasks, from, to),
        )
    }

    fn sidebar(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Answer<'_, Result<SidebarRead, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        let birthdays = open.birthday_accounts();
        open.held("sidebar", calendar.sidebar(accounts, birthdays, from, to))
    }

    fn waiting(
        &self,
        accounts: Vec<AccountId>,
        now: EpochMillis,
    ) -> Answer<'_, Result<Vec<Waiting>, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        open.held("waiting", calendar.waiting(accounts, now))
    }

    fn search(
        &self,
        accounts: Vec<AccountId>,
        text: String,
        now: EpochMillis,
    ) -> Answer<'_, Result<Vec<Occurrence>, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        let birthdays = open.birthday_accounts();
        open.held("search", calendar.search(accounts, birthdays, text, now))
    }

    fn event(
        &self,
        key: mailrs_client::calendar::EventKey,
    ) -> Answer<'_, Result<Option<Event>, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        let birthdays = open.birthday_accounts();
        open.held("event", calendar.event(birthdays, key))
    }

    fn older_missing(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
    ) -> Answer<'_, Result<bool, String>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { closed() });
        };
        open.held("older", calendar.older_missing(accounts, from))
    }

    fn reach_back(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
    ) -> Answer<'_, Result<(), Unreached>> {
        let (Some(open), Some(calendar)) =
            (self.open(), self.open().and_then(|o| o.core_calendar()))
        else {
            return Box::pin(async { Err(Unreached::Failed("the calendar closed".to_string())) });
        };
        open.held("reach", calendar.reach_back(accounts, from))
    }

    // The Mac page has no layout to wait for: it draws what it is given.
    fn laid_out(&self, _page: PageId) -> Answer<'_, ()> {
        Box::pin(async {})
    }

    fn after_layout(&self, _page: PageId) -> Answer<'_, ()> {
        Box::pin(async {})
    }

    fn idle(&self) -> Answer<'_, ()> {
        Box::pin(async {})
    }

    fn spawn(&self, work: Work) {
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            owned.tasks.spawner().spawn(work);
        }
    }

    fn draw_page(&self, page: PageId, found: Vec<Occurrence>) {
        let Some(open) = self
            .open()
            .filter(|open| open.live() && open.page.get() == page)
        else {
            return;
        };
        open.found.replace(found.clone());
        let data = open.page_of(found);
        open.sent.replace(Some(data.clone()));
        open.sink.page(data);
    }

    fn scroll_to(&self, _page: PageId, hour: f64) {
        if let Some(open) = self.open().filter(|open| open.live()) {
            open.sink.scroll(hour);
        }
    }

    fn open_popover(&self, _page: PageId, o: &Occurrence) -> bool {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return false;
        };
        // The page the block is on has drawn, or this event is not on it.
        if open.page.get() != _page {
            return false;
        }
        open.sink.show_details(open.details_of(o));
        true
    }

    fn open_in_list(&self, o: &Occurrence) {
        if let Some(open) = self.open().filter(|open| open.live()) {
            open.sink.show_details(open.details_of(o));
        }
    }

    fn draw_sidebar(&self, listed: Vec<Listed>, busy: Vec<Occurrence>, mini: Range) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let mut by_key: Calendars = HashMap::new();
        for one in &listed {
            for calendar in &one.calendars {
                by_key.insert((one.account_id, calendar.id.clone()), calendar.clone());
            }
        }
        for account in open.birthday_accounts() {
            let calendar = mailrs_sync::calendar_copy::birthdays::calendar();
            by_key.insert((account, calendar.id.clone()), calendar);
        }
        open.calendars.replace(by_key);
        open.hidden.replace(
            listed
                .iter()
                .flat_map(|one| one.unlisted.iter().map(|id| (one.account_id, id.clone())))
                .collect(),
        );
        let (show_declined, pending) = open.keeping();
        let kept: Vec<Occurrence> = busy
            .into_iter()
            .filter(|o| shown::keep(o, show_declined, pending.as_ref()))
            .collect();
        open.busy_days.replace(shown::busy_days(
            &kept,
            mini.first,
            mini.days,
            &chrono::Local,
        ));
        open.listed.replace(listed);
        open.show_bar();
        open.show_sidebar();
    }

    fn draw_waiting(&self, waiting: Vec<Waiting>) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let zone = chrono::Local;
        let today = chrono::Local::now().date_naive();
        let cards = waiting
            .iter()
            .map(|w| WaitingCardData {
                spot: EventSpotData {
                    account: w.account_id,
                    calendar: w.calendar.clone(),
                    id: w.id.clone(),
                    start: w.start,
                },
                title: w.title.clone(),
                when: words::waiting_when_words(w.start, w.all_day, &zone, today),
                detail: words::waiting_card_detail(w.start, w.all_day, &zone, today),
                mail: w.thread_id.as_ref().map(|thread_id| crate::ThreadKey {
                    account: w.account_id,
                    thread_id: thread_id.clone(),
                    message_id: None,
                }),
                mail_name: words::waiting_mail_name(&w.title),
            })
            .collect();
        open.sink.waiting(cards);
    }

    fn draw_list(&self, found: Vec<Occurrence>, first: NaiveDate, last: NaiveDate) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let days = open.agenda_days(&open.kept(found, first, last));
        open.say_agenda(AgendaChange::Replace { days });
    }

    fn redraw_list(&self, found: Vec<Occurrence>, first: NaiveDate, last: NaiveDate) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let days = open.agenda_days(&open.kept(found, first, last));
        open.say_agenda(AgendaChange::Redraw { days });
    }

    fn prepend_list(
        &self,
        found: Vec<Occurrence>,
        first: NaiveDate,
        last: NaiveDate,
        listed_from: EpochMillis,
    ) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let found = open.kept(shown::not_yet_listed(found, listed_from), first, last);
        let mut days = open.agenda_days(&found);
        // An event that began earlier and runs on has a day for each of its
        // days, but only the days up to where the list starts go above it:
        // the list says the rest where it holds them.
        if let Some(first_listed) = open.agenda_first.borrow().as_ref() {
            days.retain(|day| &day.day <= first_listed);
        }
        open.say_agenda(AgendaChange::Prepend { days });
    }

    fn append_list(&self, found: Vec<Occurrence>, first: NaiveDate, last: NaiveDate) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        // An event that runs across the seam is listed once.
        let found = agenda::starting_from(&found, first, last, &chrono::Local);
        let days = open.agenda_days(&open.kept(found, first, last));
        open.say_agenda(AgendaChange::Append { days });
    }

    fn no_earlier(&self) {
        if let Some(open) = self.open().filter(|open| open.live()) {
            open.say_agenda(AgendaChange::NoEarlier);
        }
    }

    fn draw_results(&self, found: Vec<Occurrence>) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        let days = open.agenda_days(&found);
        let none = days.is_empty().then(|| gettext("No matches"));
        open.sink.results(days, none);
    }

    fn older_note(&self, saying: Option<Older>) {
        let Some(open) = self.open().filter(|open| open.live()) else {
            return;
        };
        open.older.replace(bar::older_note(saying));
        open.show_bar();
    }

    fn go_to(&self, day: NaiveDate) {
        if let Some(open) = self.open() {
            open.go_to(day);
        }
    }

    fn refresh(&self) {
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            owned.calendars_now();
        }
    }
}

impl Changes for Ports {
    fn choose(
        &self,
        account_id: AccountId,
        change: EventChange,
        shown: Event,
        when: Option<String>,
    ) -> Answer<'_, Result<Option<mailrs_client::calendar::scope::Answer>, String>> {
        let Some((owned, key)) = self
            .open()
            .and_then(|open| open.owned.upgrade().map(|owned| (owned, open.key)))
        else {
            return Box::pin(async { closed() });
        };
        Box::pin(async move {
            super::changes::choose(&owned, key, account_id, &change, shown, when).await
        })
    }

    fn write(
        &self,
        account_id: AccountId,
        change: EventChange,
        answer: mailrs_client::calendar::scope::Answer,
        undo: Undo,
    ) -> Answer<'_, Result<Permitted<Option<u64>>, String>> {
        let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) else {
            return Box::pin(async { closed() });
        };
        Box::pin(
            async move { super::changes::write(&owned, account_id, change, answer, undo).await },
        )
    }

    fn offer_undo(&self, said: String, held: u64) {
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            super::changes::offer(&owned, said, held);
        }
    }

    fn needs_permission(&self, account_id: AccountId) {
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            super::changes::needs_permission(&owned, account_id);
        }
    }

    fn toast(&self, text: String) {
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            super::changes::toast(&owned, text);
        }
    }

    fn push(&self, account_id: AccountId) {
        let _ = account_id;
        if let Some(owned) = self.open().and_then(|open| open.owned.upgrade()) {
            owned.calendars_now();
        }
    }
}

impl OpenCalendar {
    /// Reads the accounts again, with what each offers and withheld.
    async fn read_accounts(&self, owned: &Rc<Owned>) {
        let listed = owned
            .core
            .read(mailrs_store::accounts::list_accounts)
            .await
            .unwrap_or_default();
        let accounts: Vec<CalendarAccount> = listed
            .into_iter()
            .map(|account| {
                let running = owned.core.account(account.id);
                let services = running.as_ref().map(|sync| sync.services());
                let offers = mailrs_client::offered::offers_for(services);
                let withheld = mailrs_client::offered::withheld_for(
                    running.as_ref().map(|sync| sync.services()),
                );
                (account, offers, withheld)
            })
            .collect();
        self.accounts.replace(accounts);
    }

    /// Reads the accounts and then the calendars again: an account that
    /// signed in, lost its password or was removed changes what the list
    /// says.
    pub(crate) fn refresh(self: &Rc<Self>) {
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        let open = Rc::clone(self);
        let spawner = owned.tasks.spawner();
        spawner.spawn(Box::pin(async move {
            open.read_accounts(&owned).await;
            if open.live() {
                open.show_bar();
                open.show_sidebar();
            }
            open.reload();
        }));
    }

    /// Reads the calendars again, and with them the page. The run fills the
    /// page once the calendars are in; filling it here as well started the
    /// agenda over, and took the reader back to today.
    pub(crate) fn reload(&self) {
        if self.closed.get() || !self.on_screen.get() {
            return;
        }
        if let Some(run) = self.run() {
            run.reload();
        }
    }

    /// Moves the page to the range around `day`.
    fn go_to(&self, day: NaiveDate) {
        self.day.set(day);
        self.show_bar();
        if let Some(run) = self.run() {
            run.range_moved();
        }
    }

    fn set_view(&self, kind: ViewKind) {
        if kind == self.kind.get() {
            self.show_bar();
            return;
        }
        self.kind.set(kind);
        if let Some(owned) = self.owned.upgrade() {
            owned.change_settings(Change::CalendarView(kind));
        }
        self.show_bar();
        if let Some(run) = self.run() {
            run.fill_all();
            run.reach_current();
            run.read_sidebar(false);
        }
    }
}

/// A calendar the main window shows. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct CalendarHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the calendar page: the header and the page are sent to `sink`
    /// as they are read.
    pub async fn open_calendar(
        self: Arc<Self>,
        sink: Arc<dyn CalendarSink>,
    ) -> Result<Arc<CalendarHandle>, FfiError> {
        self.open_calendar_with(sink, None).await
    }

    /// The sizes the page's drawing shares with Rust's placement.
    pub fn calendar_metrics(&self) -> CalendarMetricsData {
        CalendarMetricsData {
            hour: f64::from(grid::HOUR),
            short_card_minutes: grid::min_duration(grid::MIN_HEIGHT, grid::CARD_INSET, grid::HOUR)
                as f64
                / 60_000.0,
            most_lanes: mailrs_client::calendar_layout::MOST_LANES as u32,
            month_heading: f64::from(MONTH_HEADING),
            month_line: f64::from(MONTH_LINE),
        }
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_calendar`], with `hold` deciding when each answer
    /// is drawn, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_calendar_holding(
        self: Arc<Self>,
        sink: Arc<dyn CalendarSink>,
        hold: Arc<dyn CalendarHold>,
    ) -> Result<Arc<CalendarHandle>, FfiError> {
        self.open_calendar_with(sink, Some(hold)).await
    }

    async fn open_calendar_with(
        self: Arc<Self>,
        sink: Arc<dyn CalendarSink>,
        #[cfg(feature = "fake")] hold: Option<Holding>,
        #[cfg(not(feature = "fake"))] _hold: Option<std::convert::Infallible>,
    ) -> Result<Arc<CalendarHandle>, FfiError> {
        let key = NEXT_CALENDAR.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let open = Rc::new(OpenCalendar {
                    owned: Rc::downgrade(&owned),
                    key,
                    sink,
                    run: RefCell::new(None),
                    page: Cell::new(PageId(0)),
                    closed: Cell::new(false),
                    on_screen: Cell::new(true),
                    // The Mac app has no view of days, so its page,
                    // title and picker all take the week.
                    kind: Cell::new(match settings.calendar_view {
                        ViewKind::Days(_) => ViewKind::Week,
                        other => other,
                    }),
                    day: Cell::new(chrono::Local::now().date_naive()),
                    search: RefCell::default(),
                    accounts: RefCell::default(),
                    calendars: RefCell::default(),
                    hidden: RefCell::default(),
                    found: RefCell::default(),
                    sent: RefCell::default(),
                    size: Cell::new(None),
                    older: RefCell::default(),
                    listed: RefCell::default(),
                    busy_days: RefCell::default(),
                    mini_stepped: Cell::new(None),
                    sidebar_sent: RefCell::default(),
                    agenda_first: RefCell::default(),
                    nudging: RefCell::default(),
                    quicks: RefCell::default(),
                    next_quick: Cell::new(0),
                    #[cfg(feature = "fake")]
                    hold,
                });
                let ports = Rc::new(Ports(Rc::downgrade(&open)));
                let run = Rc::new(CalendarRun::new(
                    Rc::clone(&ports) as Rc<dyn Desk>,
                    ports as Rc<dyn Effects>,
                ));
                // The run numbers its pages; the open calendar answers for
                // the one it was given.
                open.page.set(run.new_page());
                open.run.replace(Some(Rc::clone(&run)));
                owned
                    .calendars_open
                    .borrow_mut()
                    .insert(key, Rc::clone(&open));
                open.read_accounts(&owned).await;
                open.show_bar();
                run.reload();
                run.fill_all();
            })
        })
        .await?;
        Ok(Arc::new(CalendarHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }
}

/// What a call answers when the calendar had closed before it ran.
pub(super) trait Closable {
    fn closed() -> Self;
}

impl Closable for Option<CalendarSheetData> {
    fn closed() -> Self {
        None
    }
}

impl Closable for Option<CalendarAskData> {
    fn closed() -> Self {
        None
    }
}

impl Closable for Vec<HolidayRegionData> {
    fn closed() -> Self {
        Vec::new()
    }
}

impl Closable for CalendarEditOutcome {
    fn closed() -> Self {
        CalendarEditOutcome::Closed
    }
}

impl Closable for Option<EventDetailsData> {
    fn closed() -> Self {
        None
    }
}

impl Closable for Option<crate::ThreadKey> {
    fn closed() -> Self {
        None
    }
}

impl Closable for Vec<AgendaRowData> {
    fn closed() -> Self {
        Vec::new()
    }
}

impl Closable for () {
    fn closed() -> Self {}
}

impl CalendarHandle {
    pub(super) fn mail_weak(&self) -> Weak<PenguinMail> {
        self.mail.clone()
    }

    /// Runs `job` on the owner's thread with this calendar, unless it has
    /// closed: then nothing runs and the answer says so.
    pub(super) async fn on_open<T: Closable + Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>, Rc<OpenCalendar>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Ok(T::closed());
        };
        let key = self.key;
        mail.run(move |owned| -> LocalBoxFuture<'static, T> {
            let open = owned
                .calendars_open
                .borrow()
                .get(&key)
                .cloned()
                .filter(|open| open.live());
            match open {
                Some(open) => job(owned, open),
                None => Box::pin(async { T::closed() }),
            }
        })
        .await
    }

    pub(super) fn post(&self, job: impl FnOnce(Rc<OpenCalendar>) + Send + 'static) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let open = owned.calendars_open.borrow().get(&key).cloned();
            if let Some(open) = open.filter(|open| !open.closed.get()) {
                job(open);
            }
        });
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// Says whether the calendar is on screen. Off screen it draws nothing
    /// and answers are dropped; on again it reads afresh.
    pub fn on_screen(&self, shown: bool) {
        self.post(move |open| {
            let was = open.on_screen.replace(shown);
            if shown && !was {
                open.show_bar();
                if let Some(run) = open.run() {
                    run.reload();
                    run.fill_all();
                }
            }
        });
    }

    /// Shows a day, a week, a month or the agenda, around the day the page
    /// is on, and remembers it in the settings.
    pub fn set_view(&self, view: CalendarViewKind) {
        self.post(move |open| open.set_view(view.into()));
    }

    /// Moves `by` ranges forward, or back when negative.
    pub fn step(&self, by: i32) {
        self.post(move |open| {
            let day = shown::stepped(open.effective_kind(), open.day.get(), by);
            open.go_to(day);
        });
    }

    pub fn today(&self) {
        self.post(|open| open.go_to(chrono::Local::now().date_naive()));
    }

    /// Goes to `day`, as `2026-09-24`. Anything else is ignored.
    pub fn go_to(&self, day: String) {
        let Ok(day) = day.parse::<NaiveDate>() else {
            return;
        };
        self.post(move |open| open.go_to(day));
    }

    /// Says midnight passed: today's mark moves, so the page reads again.
    pub fn day_changed(&self) {
        self.post(|open| {
            if let Some(run) = open.run() {
                run.fill_all();
            }
        });
    }

    /// The month's area is `width` by `height` points, which decides how
    /// many lines each week row holds before it folds into "N more".
    pub fn resized(&self, width: f64, height: f64) {
        self.post(move |open| {
            open.size.set(Some((width, height)));
            open.redraw_month();
        });
    }

    /// The agenda scrolled near its end: read the days after it.
    pub fn near_end(&self) {
        self.post(|open| {
            if let Some(run) = open.run() {
                run.load_later();
            }
        });
    }

    /// The agenda scrolled to its top: read the days before it.
    pub fn near_start(&self) {
        self.post(|open| {
            if let Some(run) = open.run() {
                run.load_earlier();
            }
        });
    }

    /// Lists the events that mention `text`. Empty text ends the search.
    pub fn search(&self, text: String) {
        self.post(move |open| {
            let text = text.trim().to_string();
            open.search.replace(text.clone());
            if let Some(run) = open.run() {
                run.search(&text);
            }
        });
    }

    /// Leaves the search: the page the search covered comes back.
    pub fn end_search(&self) {
        self.post(|open| {
            open.search.replace(String::new());
            if let Some(run) = open.run() {
                run.search("");
            }
            open.show_bar();
            open.reload();
        });
    }

    /// Goes to the day a search result falls on and opens it once the
    /// range has drawn.
    pub fn pick_result(&self, spot: EventSpotData) {
        self.post(move |open| {
            open.search.replace(String::new());
            if let Some(run) = open.run() {
                run.search("");
                run.open_once_drawn(
                    (spot.account, spot.calendar.clone(), spot.id.clone()),
                    spot.start,
                );
            }
            open.go_to(run::date_of(spot.start, false));
        });
    }

    /// Shows `day` alone, as a click on its number does.
    pub fn open_day(&self, day: String) {
        let Ok(day) = day.parse::<NaiveDate>() else {
            return;
        };
        self.post(move |open| {
            open.day.set(day);
            open.set_view(ViewKind::Day);
            open.go_to(day);
        });
    }

    /// Moves the mini month by `by` months and leaves the page where it is.
    pub fn mini_step(&self, by: i32) {
        self.post(move |open| open.step_mini(by));
    }

    /// Goes to the invitation a waiting card names and opens it once the
    /// range has drawn.
    pub fn open_waiting(&self, spot: EventSpotData) {
        self.post(move |open| {
            if let Some(run) = open.run() {
                run.open((spot.account, spot.calendar, spot.id), spot.start);
            }
        });
    }

    /// Shows or hides one calendar's events, then reads the ranges again.
    /// The provider never hears of it.
    pub async fn set_shown(
        &self,
        account: i64,
        calendar: String,
        shown: bool,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                if let Some(entry) = open
                    .calendars
                    .borrow_mut()
                    .get_mut(&(account, calendar.clone()))
                {
                    entry.shown = shown;
                }
                for one in open.listed.borrow_mut().iter_mut() {
                    for entry in one.calendars.iter_mut() {
                        if one.account_id == account && entry.id == calendar {
                            entry.shown = shown;
                        }
                    }
                }
                open.show_sidebar();
                let copy = owned.core.calendar_copy();
                let saved = owned
                    .core
                    .call(async move { copy.show_calendar(account, &calendar, shown).await })
                    .await
                    .map_err(|err| err.to_string());
                // A test holds the answer here to close the calendar under it.
                let saved = open.held("shown", Box::pin(async move { saved })).await;
                match saved {
                    Ok(()) if open.live() => {
                        if let Some(run) = open.run() {
                            run.reload();
                        }
                        owned.refresh_next_event();
                        CalendarEditOutcome::Done { line: None }
                    }
                    Ok(()) => {
                        owned.refresh_next_event();
                        CalendarEditOutcome::Closed
                    }
                    Err(err) => CalendarEditOutcome::Failed {
                        line: with_reason(
                            &gettext("Could not change the calendar list: {reason}"),
                            &err,
                            &[],
                        ),
                    },
                }
            })
        })
        .await
    }

    /// Takes a calendar off the list, or puts it back; the provider's own
    /// list follows where the account allows it.
    pub async fn set_listed(
        &self,
        account: i64,
        calendar: String,
        listed: bool,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let copy = owned.core.calendar_copy();
                let saved = owned
                    .core
                    .call(async move { copy.list_calendar(account, &calendar, listed).await })
                    .await;
                match saved {
                    Ok(Permitted::Done(())) if open.live() => {
                        if let Some(run) = open.run() {
                            run.reload();
                        }
                        owned.refresh_next_event();
                        CalendarEditOutcome::Done { line: None }
                    }
                    Ok(Permitted::Done(())) => {
                        owned.refresh_next_event();
                        CalendarEditOutcome::Closed
                    }
                    Ok(Permitted::NeedsPermission) => CalendarEditOutcome::NeedsPermission,
                    Err(err) => CalendarEditOutcome::Failed {
                        line: with_reason(
                            &gettext("Could not change the calendar list: {reason}"),
                            &err,
                            &[],
                        ),
                    },
                }
            })
        })
        .await
    }

    /// Mutes a calendar's event reminders, or turns them back on.
    pub async fn set_muted(
        &self,
        account: i64,
        calendar: String,
        muted: bool,
    ) -> Result<(), FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                owned.change_settings(Change::CalendarMuted {
                    account,
                    calendar,
                    muted,
                });
                open.show_sidebar();
            })
        })
        .await
    }

    /// Folds an account's calendars under its heading, or opens them.
    pub async fn set_folded(&self, account: i64, folded: bool) -> Result<(), FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let email = open
                    .accounts
                    .borrow()
                    .iter()
                    .find(|(a, _, _)| a.id == account)
                    .map(|(a, _, _)| a.email.clone());
                if let Some(email) = email {
                    owned.change_settings(Change::CalendarAccountFolded { email, folded });
                    open.show_sidebar();
                }
            })
        })
        .await
    }

    /// Lists contact birthdays in the calendar, or stops.
    pub async fn set_birthdays(&self, on: bool) -> Result<(), FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                owned.change_settings(Change::ShowContactBirthdays(on));
                open.show_sidebar();
                owned.reload_calendars();
            })
        })
        .await
    }

    /// Shows the tasks with a date in the calendar, or hides them.
    pub async fn set_tasks(&self, on: bool) -> Result<(), FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                owned.change_settings(Change::ShowTasksInCalendar(on));
                open.show_sidebar();
                owned.reload_calendars();
            })
        })
        .await
    }

    /// Closes the calendar: answers still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.calendars_open.borrow_mut().remove(&key) {
                open.closed.set(true);
                open.nudging.take();
                open.quicks.borrow_mut().clear();
                super::editor::close_for(owned, key);
                // A question this calendar asked counts as Cancel.
                owned.calendar_changes.cancel_for(key);
                // The run holds the ports, which hold the view weakly; the
                // run goes with the view.
                if let Some(run) = open.run() {
                    run.forget_pages([open.page.get()]);
                }
            }
        });
    }
}

impl Drop for CalendarHandle {
    fn drop(&mut self) {
        self.close();
    }
}
