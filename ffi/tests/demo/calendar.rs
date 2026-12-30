//! The calendar copy kept fresh by the owner, through `PenguinMail`,
//! against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, DemoVar, Running, demo_lock};
use mailrs_client::clock_format;

#[test]
fn a_tick_with_a_network_reads_the_copy() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let read = running.wait(30, mail.calendar_tick_for_tests());
        assert!(read, "{mode:?}: the demo's calendars were read");
    }
}

#[test]
fn a_tick_without_a_network_reads_nothing() {
    let _demo = demo_lock();
    let _offline = DemoVar::set("MAILRS_DEMO_NETWORK", "off");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let read = running.wait(30, mail.calendar_tick_for_tests());
        assert!(!read, "{mode:?}: nothing is read offline");
    }
}

use std::sync::Mutex;

use mailrs_ffi::{
    AgendaChange, AgendaDayData, AgendaRowData, CalendarBarData, CalendarCommandKind,
    CalendarEditOutcome, CalendarFixKind, CalendarHandle, CalendarHold, CalendarKeyKind,
    CalendarPageData, CalendarSidebarData, CalendarSink, CalendarViewKind, GridKeyKind,
    KeyPressData, SpaceKind, SpaceSwitchData, WaitingCardData,
};

/// What the page said, in order.
#[derive(Default)]
pub(crate) struct Heard {
    pub(crate) bars: Mutex<Vec<CalendarBarData>>,
    pub(crate) pages: Mutex<Vec<CalendarPageData>>,
    pub(crate) scrolls: Mutex<Vec<f64>>,
    pub(crate) agendas: Mutex<Vec<AgendaChange>>,
    pub(crate) results: Mutex<Vec<(Vec<AgendaDayData>, Option<String>)>>,
    pub(crate) sidebars: Mutex<Vec<CalendarSidebarData>>,
    pub(crate) waitings: Mutex<Vec<Vec<WaitingCardData>>>,
    pub(crate) opened: Mutex<Vec<mailrs_ffi::EventDetailsData>>,
}

impl CalendarSink for Heard {
    fn bar(&self, bar: CalendarBarData) {
        self.bars.lock().unwrap().push(bar);
    }

    fn page(&self, page: CalendarPageData) {
        self.pages.lock().unwrap().push(page);
    }

    fn scroll(&self, hour: f64) {
        self.scrolls.lock().unwrap().push(hour);
    }

    fn agenda(&self, change: AgendaChange) {
        self.agendas.lock().unwrap().push(change);
    }

    fn results(&self, days: Vec<AgendaDayData>, none: Option<String>) {
        self.results.lock().unwrap().push((days, none));
    }

    fn sidebar(&self, sidebar: CalendarSidebarData) {
        self.sidebars.lock().unwrap().push(sidebar);
    }

    fn waiting(&self, cards: Vec<WaitingCardData>) {
        self.waitings.lock().unwrap().push(cards);
    }

    fn nudge_over(&self, _spot: mailrs_ffi::EventSpotData, _done: bool) {}

    fn show_details(&self, details: mailrs_ffi::EventDetailsData) {
        self.opened.lock().unwrap().push(details);
    }
}

impl Heard {
    pub(crate) fn last_page(&self) -> Option<CalendarPageData> {
        self.pages.lock().unwrap().last().cloned()
    }

    pub(crate) fn last_sidebar(&self) -> Option<CalendarSidebarData> {
        self.sidebars.lock().unwrap().last().cloned()
    }

    pub(crate) fn last_bar(&self) -> Option<CalendarBarData> {
        self.bars.lock().unwrap().last().cloned()
    }
}

/// Waits, a little at a time, until `done` holds of what the page heard.
pub(crate) fn until(what: &str, heard: &Arc<Heard>, done: impl Fn(&Heard) -> bool) {
    for _ in 0..300 {
        if done(heard) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

pub(crate) fn open(running: &mut Running, heard: &Arc<Heard>) -> Arc<CalendarHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.open_calendar(Arc::clone(heard) as Arc<dyn CalendarSink>),
        )
        .unwrap()
}

/// Holds every page read until the test lets them all go.
pub(crate) struct Gate {
    only: &'static str,
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl CalendarHold for Gate {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != self.only {
            return None;
        }
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            // The sender closing lets every held answer go.
            let _ = release.recv().await;
        }))
    }
}

fn gated() -> (
    Arc<Gate>,
    async_channel::Receiver<()>,
    async_channel::Sender<()>,
) {
    gated_on("page")
}

pub(crate) fn gated_on(
    only: &'static str,
) -> (
    Arc<Gate>,
    async_channel::Receiver<()>,
    async_channel::Sender<()>,
) {
    let (reached, reaching) = async_channel::unbounded();
    let (let_go, release) = async_channel::bounded(1);
    (
        Arc::new(Gate {
            only,
            reached,
            release,
        }),
        reaching,
        let_go,
    )
}

pub(crate) fn first_day(heard: &Heard) -> Option<String> {
    heard
        .last_page()
        .and_then(|p| p.days.first().map(|d| d.day.clone()))
}

/// Waits until the calendar has drawn nothing for a second. The first page
/// with events is not the last one at start: another account's calendars,
/// or a sync tick, can draw again a moment later, and a test that counts
/// what a step draws must count from after that. A slow computer takes longer
/// to get there than a fast one.
fn quiet(heard: &Heard) {
    let drawn = || heard.sidebars.lock().unwrap().len() + heard.pages.lock().unwrap().len();
    let mut last = (drawn(), std::time::Instant::now());
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while last.1.elapsed() < std::time::Duration::from_secs(1) && std::time::Instant::now() < limit
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
        if drawn() != last.0 {
            last = (drawn(), std::time::Instant::now());
        }
    }
}

fn week_with_blocks(h: &Heard) -> bool {
    h.last_page().is_some_and(|p| !p.timed.is_empty())
}

#[test]
fn the_demo_week_shows_its_events_in_their_columns() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let page = heard.last_page().unwrap();
        assert_eq!(page.view, CalendarViewKind::Week);
        assert_eq!(page.days.len(), 7);
        let mut columns: Vec<u32> = page
            .timed
            .iter()
            .filter(|t| t.block.title == "Stand-up")
            .map(|t| t.column)
            .collect();
        columns.sort_unstable();
        // The week starts on Monday or Sunday, depending on the locale.
        let weekdays: Vec<u32> = (0..)
            .zip(&page.days)
            .filter(|(_, day)| !matches!(day.weekday.as_str(), "Sat" | "Sun"))
            .map(|(column, _)| column)
            .collect();
        assert_eq!(columns, weekdays, "{mode:?}: the weekday stand-up");
        assert!(page.days.iter().any(|d| d.today));
        running.mail.close();
    }
}

#[test]
fn two_events_at_once_share_their_column() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let page = heard.last_page().unwrap();
        // Which day holds the overlap moves with the weekday the demo runs
        // on: Sprint planning sits on Wednesday until its update moves that
        // one to Thursday, and the next-event card's own "Sprint planning"
        // starts ten minutes from now. So the test asks for a pair, not for
        // a day or a title.
        let side_by_side = page.timed.iter().any(|a| {
            page.timed.iter().any(|b| {
                a.column == b.column
                    && a.lane != b.lane
                    && (a.lanes, b.lanes) == (2, 2)
                    && a.top < b.bottom
                    && b.top < a.bottom
            })
        });
        assert!(side_by_side, "{mode:?}: no two events share a column");
        running.mail.close();
    }
}

#[test]
fn an_all_day_event_sits_in_the_strip() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the strip", &heard, |h| {
            h.last_page().is_some_and(|p| !p.strip.is_empty())
        });
        let page = heard.last_page().unwrap();
        let birthday = page
            .strip
            .iter()
            .find(|c| c.block.title == "Ana's birthday")
            .expect("the birthday");
        assert_eq!(birthday.block.time, "");
        assert!(birthday.first < birthday.end);
        assert!(page.strip_rows >= 1);
        assert!(page.timed.iter().all(|t| t.block.title != "Ana's birthday"));
        running.mail.close();
    }
}

#[test]
fn a_block_says_its_title_its_time_and_its_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // Automatic would follow the clock of the machine the test runs on.
        let mail = Arc::clone(&running.mail);
        let set = mail.on_owner(|_| {
            clock_format::set_preference(Some(mailrs_domain::calendar::clock::ClockFormat::Hour24));
            Box::pin(async {})
        });
        running.wait(30, set).unwrap();
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let page = heard.last_page().unwrap();
        let review = page
            .timed
            .iter()
            .find(|t| t.block.title == "Design review")
            .expect("the design review");
        assert!(
            review.block.time.starts_with("11:00"),
            "{}",
            review.block.time
        );
        assert!(
            review.block.time.ends_with("12:00"),
            "{}",
            review.block.time
        );
        assert_eq!(review.block.start_time, "11:00");
        assert!(review.block.spoken.starts_with("Design review, "));
        assert!(
            review.block.spoken.ends_with("11:00 to 12:00, Design team"),
            "{}",
            review.block.spoken
        );
        assert_eq!(review.block.color, "#9141ac");
        assert_eq!((review.top, review.bottom), (11.0, 12.0));
        assert!(review.block.movable);
        assert!(review.block.hint.starts_with("Shift+Up"));
        running.mail.close();
    }
}

#[test]
fn stepping_forward_shows_the_next_week_and_its_title() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let before = first_day(&heard).unwrap();
        let week_before = heard.last_bar().unwrap().week;
        calendar.step(1);
        until("the next week", &heard, |h| {
            first_day(h).is_some_and(|d| d != before)
        });
        let after = first_day(&heard)
            .unwrap()
            .parse::<chrono::NaiveDate>()
            .unwrap();
        assert_eq!(
            after,
            before.parse::<chrono::NaiveDate>().unwrap() + chrono::Days::new(7)
        );
        let bar = heard.last_bar().unwrap();
        assert_ne!(bar.week, week_before);
        assert_eq!(bar.next, "Next Week");
        running.mail.close();
    }
}

#[test]
fn today_comes_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let home = first_day(&heard).unwrap();
        calendar.step(3);
        until("three weeks on", &heard, |h| {
            first_day(h).is_some_and(|d| d != home)
        });
        calendar.today();
        until("today", &heard, |h| {
            first_day(h).as_deref() == Some(home.as_str())
        });
        running.mail.close();
    }
}

#[test]
fn a_day_shows_one_column() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Day);
        until("a day", &heard, |h| {
            h.last_page()
                .is_some_and(|p| p.view == CalendarViewKind::Day && p.days.len() == 1)
        });
        let bar = heard.last_bar().unwrap();
        assert_eq!(bar.view, CalendarViewKind::Day);
        assert_eq!(bar.previous, "Previous Day");
        running.mail.close();
    }
}

#[test]
fn the_view_is_remembered_in_the_settings() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Month);
        // The owner has heard it once it answers something else.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let mail = Arc::clone(&running.mail);
        let path = running
            .wait(
                30,
                mail.on_owner(
                    |core| -> futures::future::LocalBoxFuture<'static, std::path::PathBuf> {
                        let path = mailrs_client::settings::Settings::path_for(core.demo_folder());
                        Box::pin(async move { path })
                    },
                ),
            )
            .unwrap();
        // The saver writes on a thread of its own.
        let mut saved = mailrs_client::settings::Settings::load(&path).calendar_view;
        for _ in 0..50 {
            if saved == mailrs_client::settings::CalendarView::Month {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            saved = mailrs_client::settings::Settings::load(&path).calendar_view;
        }
        assert_eq!(saved, mailrs_client::settings::CalendarView::Month);
        running.mail.close();
    }
}

#[test]
fn the_first_page_scrolls_to_its_first_hour() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("a scroll", &heard, |h| {
            !h.scrolls.lock().unwrap().is_empty()
        });
        let hour = heard.scrolls.lock().unwrap()[0];
        assert!((0.0..24.0).contains(&hour), "{hour}");
        running.mail.close();
    }
}

#[test]
fn a_step_while_a_read_is_out_draws_only_the_newer_week() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated();
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        running.wait(30, async { reaching.recv().await }).unwrap();
        calendar.step(1);
        // The step has run once a later call answers. The old week can be read
        // twice as the calendar opens, so the next read out proves nothing.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        until("a page", &heard, |h| h.last_page().is_some());
        std::thread::sleep(std::time::Duration::from_millis(500));
        let days: Vec<String> = heard
            .pages
            .lock()
            .unwrap()
            .iter()
            .filter_map(|p| p.days.first().map(|d| d.day.clone()))
            .collect();
        let first = days.first().expect("a page").clone();
        assert!(
            days.iter().all(|d| *d == first),
            "{mode:?}: only one week was drawn: {days:?}"
        );
        // The headings come from the week on screen whatever was read, so the
        // events tell: an old read drawn here has none on the new days.
        assert!(
            heard
                .pages
                .lock()
                .unwrap()
                .iter()
                .all(|p| p.timed.iter().any(|t| t.block.title == "Stand-up")),
            "{mode:?}: an old read was drawn over the new week"
        );
        let today = chrono::Local::now().date_naive();
        assert!(
            first.parse::<chrono::NaiveDate>().unwrap() > today,
            "{mode:?}: the week drawn is the one stepped to: {first}"
        );
        running.mail.close();
    }
}

#[test]
fn a_calendar_off_screen_draws_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        quiet(&heard);
        let before = heard.pages.lock().unwrap().len();
        let home = first_day(&heard).unwrap();
        calendar.on_screen(false);
        calendar.step(1);
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        std::thread::sleep(std::time::Duration::from_millis(700));
        assert_eq!(heard.pages.lock().unwrap().len(), before, "{mode:?}");
        calendar.on_screen(true);
        until("the page again", &heard, |h| {
            first_day(h).is_some_and(|d| d != home)
        });
        running.mail.close();
    }
}

#[test]
fn closing_the_calendar_drops_a_page_on_its_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated();
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        running.wait(30, async { reaching.recv().await }).unwrap();
        calendar.close();
        // The owner has heard the close once it answers something else.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(700));
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        assert!(
            heard.pages.lock().unwrap().is_empty(),
            "{mode:?}: the page on its way was dropped"
        );
        running.mail.close();
    }
}

fn days_of(change: &AgendaChange) -> &[AgendaDayData] {
    match change {
        AgendaChange::Replace { days }
        | AgendaChange::Redraw { days }
        | AgendaChange::Prepend { days }
        | AgendaChange::Append { days } => days,
        AgendaChange::NoEarlier => &[],
    }
}

fn agendas(heard: &Heard) -> Vec<AgendaChange> {
    heard.agendas.lock().unwrap().clone()
}

fn replaced(h: &Heard) -> bool {
    agendas(h)
        .iter()
        .any(|c| matches!(c, AgendaChange::Replace { days } if !days.is_empty()))
}

fn month_page(heard: &Heard) -> Option<CalendarPageData> {
    heard.last_page().filter(|p| p.weeks.len() == 6)
}

#[test]
fn the_demo_month_has_six_weeks_and_shares_its_height() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Month);
        calendar.resized(1000.0, 780.0);
        until("the month at its size", &heard, |h| {
            month_page(h).is_some_and(|p| {
                (p.weeks.iter().map(|w| w.height).sum::<f64>() - 780.0).abs() < 0.5
            })
        });
        let page = month_page(&heard).unwrap();
        assert_eq!(page.view, CalendarViewKind::Month);
        assert!(page.weeks.iter().all(|w| w.days.len() == 7));
        // The columns' names, which the cells do not carry.
        assert_eq!(page.days.len(), 7, "{mode:?}: a heading for each weekday");
        assert!(page.days.iter().all(|d| !d.weekday.is_empty()));
        let days: Vec<_> = page.weeks.iter().flat_map(|w| w.days.iter()).collect();
        assert_eq!(days.iter().filter(|d| d.today).count(), 1);
        assert!(days.iter().any(|d| d.in_month) && days.iter().any(|d| !d.in_month || d.in_month));
        assert!(days.iter().any(|d| d.shaded), "the weekend is shaded");
        assert!(page.weeks.iter().any(|w| !w.bars.is_empty()));
        running.mail.close();
    }
}

#[test]
fn a_short_month_page_folds_a_crowded_day_into_more() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Month);
        // One line to a week row, so any day with two events folds.
        calendar.resized(1000.0, 288.0);
        until("a folded month", &heard, |h| {
            month_page(h).is_some_and(|p| {
                p.weeks
                    .iter()
                    .flat_map(|w| w.days.iter())
                    .any(|d| d.more.is_some())
            })
        });
        let page = month_page(&heard).unwrap();
        let more = page
            .weeks
            .iter()
            .flat_map(|w| w.days.iter())
            .find_map(|d| d.more.clone())
            .unwrap();
        assert!(more.label.ends_with("more"), "{}", more.label);
        assert!(more.spoken.contains(" on "), "{}", more.spoken);
        assert!(more.spots.len() >= 2, "the day's events are behind it");
        running.mail.close();
    }
}

#[test]
fn the_agenda_groups_days_with_all_day_first() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Agenda);
        until("the agenda", &heard, replaced);
        let first = agendas(&heard)
            .into_iter()
            .find(|c| matches!(c, AgendaChange::Replace { .. }))
            .unwrap();
        let days = days_of(&first);
        let dates: Vec<&str> = days.iter().map(|d| d.day.as_str()).collect();
        let mut sorted = dates.clone();
        sorted.sort_unstable();
        assert_eq!(dates, sorted, "earliest day first");
        for day in days {
            let whole: Vec<bool> = day.rows.iter().map(|r| r.when == "All day").collect();
            let mut ordered = whole.clone();
            ordered.sort_by_key(|all_day| !*all_day);
            assert_eq!(whole, ordered, "{}: all-day rows lead", day.day);
            assert!(!day.heading.is_empty());
        }
        assert!(
            days.iter()
                .any(|d| d.rows.iter().any(|r| r.when == "All day"))
        );
        running.mail.close();
    }
}

#[test]
fn reaching_the_end_appends_later_days_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Agenda);
        until("the agenda", &heard, replaced);
        calendar.near_end();
        calendar.near_end();
        until("later days", &heard, |h| {
            agendas(h)
                .iter()
                .any(|c| matches!(c, AgendaChange::Append { .. }))
        });
        std::thread::sleep(std::time::Duration::from_millis(700));
        let appended = agendas(&heard)
            .iter()
            .filter(|c| matches!(c, AgendaChange::Append { .. }))
            .count();
        assert_eq!(
            appended, 1,
            "{mode:?}: the second ask found one already out"
        );
        running.mail.close();
    }
}

/// A change to the copy, as a sync makes, keeps the days the reader has
/// loaded: a list that started over would take them back to today.
#[test]
fn a_change_to_the_copy_redraws_the_agenda_in_place() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Agenda);
        until("the agenda", &heard, replaced);
        calendar.near_end();
        until("later days", &heard, |h| {
            agendas(h)
                .iter()
                .any(|c| matches!(c, AgendaChange::Append { .. }))
        });
        let before = agendas(&heard);
        let last = days_of(before.last().unwrap()).last().unwrap().day.clone();
        // Leaving a search reads the copy again, as a sync's end does.
        calendar.end_search();
        until("the agenda again", &heard, |h| agendas(h).len() > before.len());
        std::thread::sleep(std::time::Duration::from_millis(700));
        let after = agendas(&heard).split_off(before.len());
        for change in &after {
            let AgendaChange::Redraw { days } = change else {
                panic!("{mode:?}: the list started over: {change:?}");
            };
            assert!(days.last().unwrap().day >= last, "{mode:?}: it lost days");
        }
        running.mail.close();
    }
}

#[test]
fn reaching_the_top_prepends_earlier_days_or_says_there_are_none() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Agenda);
        until("the agenda", &heard, replaced);
        let first_day = days_of(
            &agendas(&heard)
                .into_iter()
                .find(|c| matches!(c, AgendaChange::Replace { .. }))
                .unwrap(),
        )[0]
        .day
        .clone();
        let mut heard_so_far = 0;
        for _ in 0..200 {
            calendar.near_start();
            until("an earlier read", &heard, |h| {
                agendas(h).len() > heard_so_far
            });
            heard_so_far = agendas(&heard).len();
            if matches!(agendas(&heard).last(), Some(AgendaChange::NoEarlier)) {
                break;
            }
        }
        let all = agendas(&heard);
        assert!(
            matches!(all.last(), Some(AgendaChange::NoEarlier)),
            "{mode:?}: ten years back ends the list"
        );
        let earlier: Vec<&AgendaDayData> = all
            .iter()
            .filter(|c| matches!(c, AgendaChange::Prepend { .. }))
            .flat_map(days_of)
            .collect();
        assert!(
            earlier.iter().all(|d| d.day <= first_day),
            "only days up to the first: first {first_day}, got {:?}",
            earlier.iter().map(|d| d.day.clone()).collect::<Vec<_>>()
        );
        running.mail.close();
    }
}

/// Every row of a search's days, soonest first.
fn result_rows(days: &[AgendaDayData]) -> Vec<AgendaRowData> {
    days.iter().flat_map(|d| d.rows.clone()).collect()
}

#[test]
fn a_search_groups_its_results_under_a_heading_per_day() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        search_for(&mut running, &calendar, &heard, "Stand");
        let (days, none) = heard.results.lock().unwrap().last().cloned().unwrap();
        assert!(none.is_none());
        assert!(
            days.len() > 1,
            "{mode:?}: the stand-ups fall on several days"
        );
        for day in &days {
            assert!(
                !day.heading.is_empty(),
                "{mode:?}: {} has a heading",
                day.day
            );
            assert!(!day.rows.is_empty());
        }
        let ordered: Vec<&str> = days.iter().map(|d| d.day.as_str()).collect();
        let mut sorted = ordered.clone();
        sorted.sort_unstable();
        assert_eq!(ordered, sorted, "{mode:?}: days run soonest first");
        running.mail.close();
    }
}

fn search_for(
    running: &mut Running,
    calendar: &Arc<CalendarHandle>,
    heard: &Arc<Heard>,
    text: &str,
) {
    let before = heard.results.lock().unwrap().len();
    calendar.search(text.to_string());
    until("results", heard, |h| {
        h.results.lock().unwrap().len() > before
    });
    let _ = running;
}

#[test]
fn a_search_finds_an_event_by_a_word_of_its_title() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        search_for(&mut running, &calendar, &heard, "Lunch");
        let (days, none) = heard.results.lock().unwrap().last().cloned().unwrap();
        let rows = result_rows(&days);
        assert!(none.is_none());
        assert!(
            rows.iter().any(|r| r.block.title == "Lunch with Ana"),
            "{:?}",
            rows.iter()
                .map(|r| r.block.title.clone())
                .collect::<Vec<_>>()
        );
        search_for(&mut running, &calendar, &heard, "zzzznothing");
        let (days, none) = heard.results.lock().unwrap().last().cloned().unwrap();
        assert!(result_rows(&days).is_empty());
        assert_eq!(none.as_deref(), Some("No matches"));
        running.mail.close();
    }
}

#[test]
fn a_search_typed_over_shows_only_the_newer_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("search");
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &heard, week_with_blocks);
        calendar.search("Lunch".into());
        running.wait(30, async { reaching.recv().await }).unwrap();
        calendar.search("Gym".into());
        running.wait(30, async { reaching.recv().await }).unwrap();
        let_go.close();
        until("a result", &heard, |h| {
            !h.results.lock().unwrap().is_empty()
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        let results = heard.results.lock().unwrap().clone();
        assert_eq!(results.len(), 1, "{mode:?}: the older words were dropped");
        assert!(
            result_rows(&results[0].0)
                .iter()
                .any(|r| r.block.title == "Gym")
        );
        running.mail.close();
    }
}

#[test]
fn picking_a_result_goes_to_its_day() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let home = first_day(&heard).unwrap();
        // The week after next holds no Lunch with Ana, so picking goes there.
        search_for(&mut running, &calendar, &heard, "Lunch");
        let (days, _) = heard.results.lock().unwrap().last().cloned().unwrap();
        let far = result_rows(&days)
            .iter()
            .filter(|r| r.block.title == "Lunch with Ana")
            .map(|r| r.block.spot.clone())
            .max_by_key(|s| s.start)
            .expect("a lunch");
        calendar.pick_result(far.clone());
        let day = chrono::DateTime::from_timestamp_millis(far.start)
            .unwrap()
            .with_timezone(&chrono::Local)
            .date_naive();
        until("its week", &heard, |h| {
            h.last_page()
                .is_some_and(|p| p.days.iter().any(|d| d.day == day.to_string()))
        });
        let _ = home;
        running.mail.close();
    }
}

#[test]
fn a_day_number_in_the_month_opens_that_day() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        calendar.set_view(CalendarViewKind::Month);
        calendar.resized(1000.0, 780.0);
        until("the month", &heard, |h| month_page(h).is_some());
        let day = month_page(&heard).unwrap().weeks[3].days[2].day.clone();
        calendar.open_day(day.clone());
        until("the day", &heard, |h| {
            h.last_page()
                .is_some_and(|p| p.view == CalendarViewKind::Day && p.days.len() == 1)
        });
        assert_eq!(heard.last_page().unwrap().days[0].day, day);
        assert_eq!(heard.last_bar().unwrap().view, CalendarViewKind::Day);
        running.mail.close();
    }
}

#[test]
fn going_far_back_says_older_events_are_loading() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("reach");
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &heard, week_with_blocks);
        calendar.go_to("2012-03-05".into());
        running.wait(30, async { reaching.recv().await }).unwrap();
        let bar = heard.last_bar().unwrap();
        assert_eq!(bar.older.as_deref(), Some("Loading older events"));
        assert!(bar.older_busy);
        let_go.close();
        until("the note to go", &heard, |h| {
            h.last_bar().is_some_and(|b| b.older.is_none())
        });
        running.mail.close();
    }
}

#[test]
fn closing_the_calendar_drops_a_search_on_its_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("search");
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &heard, week_with_blocks);
        calendar.search("Lunch".into());
        running.wait(30, async { reaching.recv().await }).unwrap();
        calendar.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(700));
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        assert!(
            heard.results.lock().unwrap().is_empty(),
            "{mode:?}: the search on its way was dropped"
        );
        running.mail.close();
    }
}

fn switch(running: &mut Running) -> SpaceSwitchData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.spaces().await })
        .unwrap()
}

/// The switch once the accounts have started and offer a calendar.
fn started_switch(running: &mut Running) -> SpaceSwitchData {
    for _ in 0..300 {
        let now = switch(running);
        if now.toggles.iter().any(|t| t.kind == SpaceKind::Calendar) {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the calendar was never offered");
}

fn key(code: u16, characters: &str) -> KeyPressData {
    KeyPressData {
        key_code: code,
        characters: characters.into(),
        command: false,
        shift: false,
        option: false,
        control: false,
    }
}

fn show(running: &mut Running, space: SpaceKind) -> SpaceSwitchData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.show_space(space).await })
        .unwrap()
}

#[test]
fn the_demo_offers_mail_calendar_contacts_and_tasks() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let now = started_switch(&mut running);
        assert!(now.visible, "{mode:?}");
        let kinds: Vec<SpaceKind> = now.toggles.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                SpaceKind::Mail,
                SpaceKind::Calendar,
                SpaceKind::Contacts,
                SpaceKind::Tasks
            ]
        );
        assert_eq!(now.shown, SpaceKind::Mail);
        assert_eq!(now.toggles[0].title, "Mail");
        assert_eq!(now.toggles[1].title, "Calendar");
        assert_eq!(now.toggles[2].title, "Contacts");
        assert_eq!(now.toggles[2].badge, 0);
        assert_eq!(now.toggles[3].title, "Tasks");
        assert_eq!(now.toggles[3].badge, 5, "the demo has five tasks due");
        running.mail.close();
    }
}

/// A window reads the switch again on an engine event while a switch it
/// asked for is still on its way. The read comes after the switch, so it
/// must not say the old space is still on screen.
#[test]
fn a_read_of_the_switch_behind_a_switch_sees_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        let mail = Arc::clone(&running.mail);
        let (shown, read) = running.wait(30, async move {
            // `join` polls the switch first, so it reaches the owner first.
            futures::join!(mail.show_space(SpaceKind::Calendar), mail.spaces())
        });
        assert_eq!(shown.unwrap().shown, SpaceKind::Calendar, "{mode:?}");
        assert_eq!(read.unwrap().shown, SpaceKind::Calendar, "{mode:?}: the read waits for the switch");
        running.mail.close();
    }
}

#[test]
fn showing_the_calendar_is_remembered() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        let now = show(&mut running, SpaceKind::Calendar);
        assert_eq!(now.shown, SpaceKind::Calendar);
        let mail = Arc::clone(&running.mail);
        let path = running
            .wait(
                30,
                mail.on_owner(
                    |core| -> futures::future::LocalBoxFuture<'static, std::path::PathBuf> {
                        let path = mailrs_client::settings::Settings::path_for(core.demo_folder());
                        Box::pin(async move { path })
                    },
                ),
            )
            .unwrap();
        let mut space = mailrs_client::settings::Settings::load(&path).space;
        for _ in 0..50 {
            if space == mailrs_client::settings::Space::Calendar {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            space = mailrs_client::settings::Settings::load(&path).space;
        }
        assert_eq!(space, mailrs_client::settings::Space::Calendar);
        assert_eq!(switch(&mut running).shown, SpaceKind::Calendar);
        running.mail.close();
    }
}

#[test]
fn the_calendar_toggle_counts_what_waits_for_an_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        let mail_shows = show(&mut running, SpaceKind::Mail);
        let calendar = mail_shows
            .toggles
            .iter()
            .find(|t| t.kind == SpaceKind::Calendar)
            .unwrap();
        assert!(calendar.badge >= 1, "the demo's invitation is unanswered");
        assert!(
            calendar.spoken.starts_with("Calendar, ")
                && calendar.spoken.ends_with("waiting for your answer"),
            "{}",
            calendar.spoken
        );
        assert_eq!(calendar.badge_text, Some(calendar.badge.to_string()));
        // The space on screen shows its own numbers, so it carries none.
        let calendar_shows = show(&mut running, SpaceKind::Calendar);
        let calendar = calendar_shows
            .toggles
            .iter()
            .find(|t| t.kind == SpaceKind::Calendar)
            .unwrap();
        assert_eq!(calendar.badge, 0);
        assert_eq!(calendar.spoken, "Calendar");
        running.mail.close();
    }
}

#[test]
fn the_calendar_commands_carry_their_words_and_chords() {
    let _demo = demo_lock();
    for mode in BOTH {
        let running = Running::open(mode);
        let commands = running.mail.calendar_commands();
        let of = |kind| commands.iter().find(|c| c.kind == kind).expect("a command");
        assert_eq!(of(CalendarCommandKind::Today).title, "Today");
        assert_eq!(
            of(CalendarCommandKind::ShowDeclinedEvents).title,
            "Show Declined Events"
        );
        let refresh = of(CalendarCommandKind::Refresh)
            .key
            .clone()
            .expect("Command-R");
        assert_eq!(
            (refresh.key.as_str(), refresh.command, refresh.option),
            ("r", true, false)
        );
        let mail = of(CalendarCommandKind::ShowMail)
            .key
            .clone()
            .expect("Option-1");
        assert_eq!(
            (mail.key.as_str(), mail.command, mail.option),
            ("1", false, true)
        );
        let calendar = of(CalendarCommandKind::ShowCalendar)
            .key
            .clone()
            .expect("Option-2");
        assert_eq!(calendar.key, "2");
        // A letter answers through calendar_letter and shows no chord.
        assert_eq!(of(CalendarCommandKind::Day).key, None);
        running.mail.close();
    }
}

#[test]
fn t_is_today_only_while_the_calendar_shows_and_not_while_typing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        assert_eq!(
            running.mail.calendar_letter(key(17, "t"), false),
            None,
            "{mode:?}: mail shows"
        );
        show(&mut running, SpaceKind::Calendar);
        assert_eq!(
            running.mail.calendar_letter(key(17, "t"), false),
            Some(CalendarKeyKind::Today)
        );
        assert_eq!(running.mail.calendar_letter(key(17, "t"), true), None);
        let shift_up = KeyPressData {
            shift: true,
            ..key(126, "")
        };
        assert_eq!(
            running.mail.grid_letter(shift_up),
            Some(GridKeyKind::Move { steps: -1 })
        );
        running.mail.close();
    }
}

#[test]
fn show_declined_events_redraws_the_week_with_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let has_vendor = |h: &Heard| {
            h.last_page()
                .is_some_and(|p| p.timed.iter().any(|t| t.block.title == "Vendor demo"))
        };
        assert!(!has_vendor(&heard), "{mode:?}: declined events are hidden");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move { mail.set_show_declined(true).await })
            .unwrap();
        until("the declined event", &heard, has_vendor);
        assert!(heard.last_bar().unwrap().show_declined);
        running.mail.close();
    }
}

#[test]
fn with_no_network_the_bar_says_offline() {
    let _demo = demo_lock();
    let _offline = DemoVar::set("MAILRS_DEMO_NETWORK", "off");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("an offline bar", &heard, |h| {
            h.last_bar().is_some_and(|b| b.offline.is_some())
        });
        let line = heard.last_bar().unwrap().offline.unwrap();
        assert!(line.starts_with("Offline"), "{line}");
        running.mail.close();
    }
}

#[test]
fn with_a_network_the_bar_says_nothing_of_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        assert_eq!(heard.last_bar().unwrap().offline, None, "{mode:?}");
        running.mail.close();
    }
}

// ---- The calendar list and the mini month --------------------------------

pub(crate) fn with_sidebar(heard: &Heard) -> bool {
    heard
        .last_sidebar()
        .is_some_and(|s| s.accounts.iter().any(|a| !a.rows.is_empty()))
}

/// The first calendar the list shows, with the account it is on.
fn a_row(heard: &Heard) -> (i64, String) {
    let side = heard.last_sidebar().unwrap();
    let row = side
        .accounts
        .iter()
        .flat_map(|a| a.rows.iter())
        .find(|r| r.shown)
        .expect("a shown calendar");
    (row.account, row.calendar.clone())
}

fn rows_of(heard: &Heard) -> Vec<(i64, String)> {
    heard
        .last_sidebar()
        .map(|s| {
            s.accounts
                .iter()
                .flat_map(|a| a.rows.iter().map(|r| (r.account, r.calendar.clone())))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_demo_sidebar_lists_each_accounts_calendars_in_their_colors() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let side = heard.last_sidebar().unwrap();
        assert!(side.accounts.len() >= 2, "{mode:?}: one part per account");
        for account in side.accounts.iter().filter(|a| !a.rows.is_empty()) {
            for row in &account.rows {
                assert!(
                    row.color.starts_with('#'),
                    "{mode:?}: {} has a color",
                    row.name
                );
                assert!(!row.name.is_empty());
                assert!(
                    row.detail.contains(&account.address),
                    "{mode:?}: the account's address tells two Personals apart"
                );
                assert!(!row.menu.is_empty());
            }
        }
        assert!(side.mini.days.len() >= 28 && side.mini.days.len() % 7 == 0);
        assert_eq!(side.mini.weekdays.len(), 7);
        assert_eq!(side.mini.days.iter().filter(|d| d.today).count(), 1);
        assert!(!side.colors.is_empty());
        running.mail.close();
    }
}

#[test]
fn the_mini_month_marks_its_busy_days() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let side = heard.last_sidebar().unwrap();
        assert!(
            side.mini.days.iter().any(|d| d.busy && d.in_month),
            "{mode:?}: the demo's week has events"
        );
        assert!(
            side.mini.days.iter().any(|d| d.in_view),
            "{mode:?}: the week shows as a band"
        );
        running.mail.close();
    }
}

#[test]
fn a_step_of_the_mini_month_leaves_the_page_alone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        until("the week", &heard, week_with_blocks);
        let before = heard.last_sidebar().unwrap().mini;
        quiet(&heard);
        let pages = heard.pages.lock().unwrap().len();
        let first = first_day(&heard);
        calendar.mini_step(1);
        until("the next month", &heard, |h| {
            h.last_sidebar()
                .is_some_and(|s| s.mini.title != before.title)
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(first_day(&heard), first, "{mode:?}: the page did not move");
        assert_eq!(
            heard.pages.lock().unwrap().len(),
            pages,
            "{mode:?}: no page was drawn"
        );
        calendar.mini_step(-1);
        until("back", &heard, |h| {
            h.last_sidebar()
                .is_some_and(|s| s.mini.title == before.title)
        });
        running.mail.close();
    }
}

#[test]
fn hiding_a_calendar_takes_its_events_off_the_week() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        until("the week", &heard, week_with_blocks);
        let on_page = |h: &Heard, account: i64, id: &str| {
            h.last_page().is_some_and(|p| {
                p.timed
                    .iter()
                    .map(|t| &t.block.spot)
                    .chain(p.strip.iter().map(|c| &c.block.spot))
                    .any(|s| s.account == account && s.calendar == id)
            })
        };
        // A calendar whose events the week shows.
        let (account, id) = rows_of(&heard)
            .into_iter()
            .find(|(a, c)| on_page(&heard, *a, c))
            .expect("a calendar with events this week");
        let done = running
            .wait(30, calendar.set_shown(account, id.clone(), false))
            .unwrap();
        assert_eq!(done, CalendarEditOutcome::Done { line: None });
        until("its events gone", &heard, |h| !on_page(h, account, &id));
        let side = heard.last_sidebar().unwrap();
        let row = side
            .accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .find(|r| r.account == account && r.calendar == id)
            .unwrap();
        assert!(!row.shown, "{mode:?}: the check is off");
        let done = running
            .wait(30, calendar.set_shown(account, id.clone(), true))
            .unwrap();
        assert_eq!(done, CalendarEditOutcome::Done { line: None });
        until("its events back", &heard, |h| on_page(h, account, &id));
        running.mail.close();
    }
}

#[test]
fn a_calendar_taken_off_the_list_goes_under_hidden_calendars_and_comes_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, id) = a_row(&heard);
        let done = running
            .wait(30, calendar.set_listed(account, id.clone(), false))
            .unwrap();
        assert_eq!(done, CalendarEditOutcome::Done { line: None }, "{mode:?}");
        until("it hidden", &heard, |h| {
            h.last_sidebar().is_some_and(|s| {
                s.hidden
                    .iter()
                    .any(|x| x.account == account && x.calendar == id)
                    && s.hidden_title.is_some()
            })
        });
        assert!(
            !rows_of(&heard).contains(&(account, id.clone())),
            "{mode:?}: off the list"
        );
        let done = running
            .wait(30, calendar.set_listed(account, id.clone(), true))
            .unwrap();
        assert_eq!(done, CalendarEditOutcome::Done { line: None });
        until("it back", &heard, |h| {
            rows_of(h).contains(&(account, id.clone()))
        });
        assert!(heard.last_sidebar().unwrap().hidden.is_empty());
        running.mail.close();
    }
}

#[test]
fn muting_a_calendar_is_kept_in_the_settings() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, id) = a_row(&heard);
        running
            .wait(30, calendar.set_muted(account, id.clone(), true))
            .unwrap();
        let muted = |h: &Heard| {
            h.last_sidebar().is_some_and(|s| {
                s.accounts
                    .iter()
                    .flat_map(|a| a.rows.iter())
                    .any(|r| r.account == account && r.calendar == id && r.muted)
            })
        };
        until("muted", &heard, muted);
        // Another reader of the settings finds it so.
        let other = Arc::new(Heard::default());
        let _second = open(&mut running, &other);
        until("the second sidebar", &other, with_sidebar);
        assert!(muted(&other), "{mode:?}: the setting was kept");
        running
            .wait(30, calendar.set_muted(account, id.clone(), false))
            .unwrap();
        running.mail.close();
    }
}

#[test]
fn folding_an_account_is_kept() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let account = heard
            .last_sidebar()
            .unwrap()
            .accounts
            .into_iter()
            .find(|a| !a.rows.is_empty())
            .unwrap()
            .account;
        running
            .wait(30, calendar.set_folded(account, true))
            .unwrap();
        let folded = |h: &Heard| {
            h.last_sidebar()
                .is_some_and(|s| s.accounts.iter().any(|a| a.account == account && a.folded))
        };
        until("folded", &heard, folded);
        let other = Arc::new(Heard::default());
        let _second = open(&mut running, &other);
        until("the second sidebar", &other, with_sidebar);
        assert!(folded(&other), "{mode:?}: the fold was kept");
        running
            .wait(30, calendar.set_folded(account, false))
            .unwrap();
        running.mail.close();
    }
}

#[test]
fn a_waiting_card_opens_its_event() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        until("a waiting card", &heard, |h| {
            h.waitings
                .lock()
                .unwrap()
                .last()
                .is_some_and(|c| !c.is_empty())
        });
        let cards = heard.waitings.lock().unwrap().last().cloned().unwrap();
        let card = cards.last().unwrap().clone();
        assert!(!card.title.is_empty() && !card.when.is_empty() && !card.mail_name.is_empty());
        let day = chrono::DateTime::from_timestamp_millis(card.spot.start)
            .unwrap()
            .with_timezone(&chrono::Local)
            .date_naive()
            .to_string();
        calendar.open_waiting(card.spot.clone());
        until("its week", &heard, |h| {
            h.last_page()
                .is_some_and(|p| p.days.iter().any(|d| d.day == day))
        });
        running.mail.close();
    }
}

#[test]
fn an_account_that_withheld_the_calendar_offers_grant_access() {
    let _demo = demo_lock();
    let _withheld = DemoVar::set("MAILRS_DEMO_WITHHOLD_CALENDAR", "1");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the grant row", &heard, |h| {
            h.last_sidebar().is_some_and(|s| {
                s.accounts.iter().any(|a| {
                    a.fix
                        .as_ref()
                        .is_some_and(|f| f.kind == CalendarFixKind::GrantAccess)
                })
            })
        });
        let side = heard.last_sidebar().unwrap();
        let account = side
            .accounts
            .iter()
            .find(|a| {
                a.fix
                    .as_ref()
                    .is_some_and(|f| f.kind == CalendarFixKind::GrantAccess)
            })
            .unwrap();
        assert!(
            account.rows.is_empty(),
            "{mode:?}: no calendars of that account show"
        );
        assert!(account.line.is_some());
        assert!(
            account
                .fix
                .as_ref()
                .unwrap()
                .spoken
                .contains(&account.address)
        );
        running.mail.close();
    }
}

#[test]
fn a_calendar_account_its_server_refused_offers_sign_in_again() {
    let _demo = demo_lock();
    let _account = DemoVar::set("MAILRS_DEMO_CALENDAR_ACCOUNT", "1");
    for mode in BOTH {
        let mut first = Running::open(mode);
        let mail = Arc::clone(&first.mail);
        let accounts = first.wait(30, mail.accounts()).expect("the accounts");
        // The mail accounts come first; the calendar account is the next.
        let calendar_account = accounts.iter().map(|a| a.id).max().expect("accounts") + 1;
        first.mail.close();
        // The demo reads this when an account starts, so the next core
        // finds that account's password refused.
        let _refused = DemoVar::set("MAILRS_DEMO_REFUSED_KEYRING", calendar_account.to_string());
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the sign in row", &heard, |h| {
            h.last_sidebar().is_some_and(|s| {
                s.accounts.iter().any(|a| {
                    a.account == calendar_account
                        && a.calendar_only
                        && a.fix
                            .as_ref()
                            .is_some_and(|f| f.kind == CalendarFixKind::SignInAgain)
                        && a.line.is_some()
                })
            })
        });
        running.mail.close();
    }
}

#[test]
fn closing_the_calendar_drops_a_sidebar_on_its_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("sidebar");
        let mail = Arc::clone(&running.mail);
        let calendar = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        running.wait(30, async { reaching.recv().await }).unwrap();
        // A change to an account draws the sidebar at once from what is
        // known, without the read held here. The demo's own sync can do the
        // same, so what counts is what comes after the close.
        let mail = Arc::clone(&running.mail);
        let account = running.wait(30, Arc::clone(&mail).accounts()).unwrap()[0].id;
        running
            .wait(30, mail.rename_account(account, "Renamed".into()))
            .unwrap();
        until("the renamed account", &heard, |h| {
            !h.sidebars.lock().unwrap().is_empty()
        });
        calendar.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let before = heard.sidebars.lock().unwrap().len();
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(700));
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        assert_eq!(
            heard.sidebars.lock().unwrap().len(),
            before,
            "{mode:?}: the sidebar on its way was dropped"
        );
        running.mail.close();
    }
}

#[test]
fn a_calendar_shown_after_close_stays_shown_and_draws_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let first = Arc::new(Heard::default());
        let calendar = open(&mut running, &first);
        until("the sidebar", &first, with_sidebar);
        let (account, id) = a_row(&first);
        running
            .wait(30, calendar.set_shown(account, id.clone(), false))
            .unwrap();
        calendar.close();
        // A second view, which holds the answer of the write.
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("shown");
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("its sidebar", &heard, with_sidebar);
        let asking = Arc::clone(&held);
        let id_for = id.clone();
        let outcome = std::thread::spawn(move || {
            futures::executor::block_on(asking.set_shown(account, id_for, true))
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        quiet(&heard);
        let drawn = heard.sidebars.lock().unwrap().len() + heard.pages.lock().unwrap().len();
        held.close();
        // The close is a job on the owner's thread: let it run first.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        let outcome = outcome.join().unwrap().unwrap();
        assert_eq!(outcome, CalendarEditOutcome::Closed, "{mode:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(
            heard.sidebars.lock().unwrap().len() + heard.pages.lock().unwrap().len(),
            drawn,
            "{mode:?}: nothing was drawn after the close"
        );
        // The write stood: a new view lists it shown.
        let again = Arc::new(Heard::default());
        let _third = open(&mut running, &again);
        until("the third sidebar", &again, with_sidebar);
        let shown = again
            .last_sidebar()
            .unwrap()
            .accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .any(|r| r.account == account && r.calendar == id && r.shown);
        assert!(shown, "{mode:?}: the calendar stayed shown");
        running.mail.close();
    }
}

// ---- Managing calendars ---------------------------------------------------

/// The account of the first changeable calendar row, and the row.
pub(crate) fn changeable_row(heard: &Heard) -> (i64, mailrs_ffi::CalendarListRowData) {
    let side = heard.last_sidebar().unwrap();
    side.accounts
        .iter()
        .filter(|a| a.fix.is_none())
        .flat_map(|a| a.rows.iter())
        .find(|r| {
            r.menu
                .iter()
                .any(|i| i.kind == mailrs_ffi::CalendarRowItemKind::Rename)
        })
        .map(|r| (r.account, r.clone()))
        .expect("a calendar the account owns")
}

fn row_named(heard: &Heard, name: &str) -> Option<mailrs_ffi::CalendarListRowData> {
    heard.last_sidebar().and_then(|s| {
        s.accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .find(|r| r.name == name)
            .cloned()
    })
}

#[test]
fn a_new_calendar_shows_in_the_list_in_its_color() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, _) = changeable_row(&heard);
        let sheet = running
            .wait(30, calendar.new_calendar_page(account))
            .unwrap()
            .expect("the sheet");
        assert_eq!(sheet.heading, "New Calendar");
        assert!(sheet.body.unwrap().contains("every device"));
        let colors = heard.last_sidebar().unwrap().colors;
        assert!(colors.len() > 2);
        assert_eq!(colors[sheet.color as usize].name, "Blue");
        let done = running
            .wait(30, calendar.new_calendar(account, "  Hobbies ".into(), 2))
            .unwrap();
        assert!(
            matches!(done, CalendarEditOutcome::Done { .. }),
            "{mode:?}: {done:?}"
        );
        until("its row", &heard, |h| row_named(h, "Hobbies").is_some());
        let row = row_named(&heard, "Hobbies").unwrap();
        assert_eq!(
            row.color, colors[2].hex,
            "{mode:?}: the color it was made in"
        );
        running.mail.close();
    }
}

#[test]
fn renaming_a_calendar_renames_its_row() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, row) = changeable_row(&heard);
        let sheet = running
            .wait(30, calendar.rename_page(account, row.calendar.clone()))
            .unwrap()
            .expect("the sheet");
        assert_eq!(sheet.heading, "Rename Calendar");
        assert_eq!(
            sheet.text, row.name,
            "{mode:?}: the field starts on the name"
        );
        let done = running
            .wait(
                30,
                calendar.rename_calendar(account, row.calendar.clone(), "Renamed".into()),
            )
            .unwrap();
        assert!(
            matches!(done, CalendarEditOutcome::Done { .. }),
            "{mode:?}: {done:?}"
        );
        until("the new name", &heard, |h| {
            row_named(h, "Renamed").is_some()
        });
        assert_eq!(row_named(&heard, "Renamed").unwrap().calendar, row.calendar);
        running.mail.close();
    }
}

#[test]
fn deleting_a_calendar_asks_with_its_event_count_then_removes_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        // A calendar the account owns, other than its primary.
        let side = heard.last_sidebar().unwrap();
        let row = side
            .accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .find(|r| {
                r.menu
                    .iter()
                    .any(|i| i.kind == mailrs_ffi::CalendarRowItemKind::Delete)
            })
            .cloned()
            .expect("a calendar that can be deleted");
        let account = row.account;
        let ask = running
            .wait(30, calendar.delete_question(account, row.calendar.clone()))
            .unwrap()
            .expect("the question");
        assert_eq!(ask.heading, format!("Delete “{}”?", row.name));
        assert!(ask.body.contains("This cannot be undone."), "{}", ask.body);
        assert!(ask.destructive && ask.verb == "Delete");
        let done = running
            .wait(30, calendar.delete_calendar(account, row.calendar.clone()))
            .unwrap();
        assert_eq!(
            done,
            CalendarEditOutcome::Done {
                line: Some(format!("Deleted “{}”", row.name))
            },
            "{mode:?}"
        );
        until("its row gone", &heard, |h| {
            !rows_of(h).contains(&(account, row.calendar.clone()))
        });
        running.mail.close();
    }
}

#[test]
fn a_new_color_redraws_the_week() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        until("the week", &heard, week_with_blocks);
        let colors = heard.last_sidebar().unwrap().colors;
        let (account, row) = changeable_row(&heard);
        let target = colors.iter().position(|c| c.hex != row.color).unwrap();
        let done = running
            .wait(
                30,
                calendar.recolor_calendar(account, row.calendar.clone(), Some(target as u32)),
            )
            .unwrap();
        assert!(
            matches!(done, CalendarEditOutcome::Done { .. }),
            "{mode:?}: {done:?}"
        );
        until("the row in its new color", &heard, |h| {
            row_named(h, &row.name).is_some_and(|r| r.color == colors[target].hex)
        });
        let on_page = |h: &Heard| {
            h.last_page().is_some_and(|p| {
                p.timed.iter().any(|t| {
                    t.block.spot.account == account
                        && t.block.spot.calendar == row.calendar
                        && t.block.color == colors[target].hex
                })
            })
        };
        // Only a calendar with events this week shows on the page.
        if heard.last_page().is_some_and(|p| {
            p.timed
                .iter()
                .any(|t| t.block.spot.calendar == row.calendar)
        }) {
            until("the week in the new color", &heard, on_page);
        }
        running.mail.close();
    }
}

#[test]
fn a_holiday_calendar_is_added_and_taken_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, _) = changeable_row(&heard);
        // The provider may rename a holiday calendar once it hears of it,
        // so the rows are counted rather than named.
        let holidays = |h: &Heard| {
            h.last_sidebar().map_or(0, |s| {
                s.accounts
                    .iter()
                    .filter(|a| a.account == account)
                    .flat_map(|a| a.rows.iter())
                    .filter(|r| r.name.starts_with("Holidays"))
                    .count()
            })
        };
        let before = holidays(&heard);
        let regions = running.wait(30, calendar.holidays(account)).unwrap();
        assert!(regions.len() > 10, "{mode:?}: the regions");
        let first = regions
            .iter()
            .find(|r| !r.added)
            .expect("a region the account lacks")
            .clone();
        assert!(first.spoken.contains(&first.title));
        let done = running
            .wait(30, calendar.set_holiday(account, first.id.clone(), true))
            .unwrap();
        assert!(
            matches!(done, CalendarEditOutcome::Done { .. }),
            "{mode:?}: {done:?}"
        );
        until("its row", &heard, |h| holidays(h) == before + 1);
        // The list the switches read follows the row a moment later.
        let mut added = false;
        for _ in 0..50 {
            let regions = running.wait(30, calendar.holidays(account)).unwrap();
            added = regions.iter().any(|r| r.id == first.id && r.added);
            if added {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(added, "{mode:?}: the switch is on");
        let done = running
            .wait(30, calendar.set_holiday(account, first.id.clone(), false))
            .unwrap();
        assert!(
            matches!(done, CalendarEditOutcome::Done { .. }),
            "{mode:?}: {done:?}"
        );
        until("its row gone", &heard, |h| holidays(h) == before);
        running.mail.close();
    }
}

#[test]
fn subscribing_says_the_events_arrive_later() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let (account, _) = changeable_row(&heard);
        let sheet = running
            .wait(30, calendar.subscribe_page(account))
            .unwrap()
            .expect("the sheet");
        assert_eq!(sheet.heading, "Subscribe to Calendar");
        let done = running
            .wait(
                30,
                calendar.subscribe(account, "https://example.com/fixtures.ics".into()),
            )
            .unwrap();
        assert_eq!(
            done,
            CalendarEditOutcome::Done {
                line: Some(
                    "Subscribed. The events arrive once Google Calendar reads the address.".into()
                )
            },
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn a_read_only_calendar_offers_only_hide_and_color_as_rust_lists_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let side = heard.last_sidebar().unwrap();
        let read_only: Vec<_> = side
            .accounts
            .iter()
            .flat_map(|a| a.rows.iter())
            .filter(|r| r.detail.contains("only read"))
            .collect();
        assert!(
            !read_only.is_empty(),
            "{mode:?}: the demo holds a calendar it only reads"
        );
        for row in read_only {
            let kinds: Vec<_> = row.menu.iter().map(|i| i.kind).collect();
            assert!(
                !kinds.contains(&mailrs_ffi::CalendarRowItemKind::Rename)
                    && !kinds.contains(&mailrs_ffi::CalendarRowItemKind::Delete),
                "{mode:?}: {} offers {kinds:?}",
                row.name
            );
            assert!(kinds.contains(&mailrs_ffi::CalendarRowItemKind::Hide));
        }
        running.mail.close();
    }
}

#[test]
fn an_edit_answered_after_close_is_kept_and_says_closed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("edit");
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the sidebar", &heard, with_sidebar);
        let (account, _) = changeable_row(&heard);
        let asking = Arc::clone(&held);
        let outcome = std::thread::spawn(move || {
            futures::executor::block_on(asking.new_calendar(account, "Late".into(), 1))
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        quiet(&heard);
        let drawn = heard.sidebars.lock().unwrap().len() + heard.pages.lock().unwrap().len();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        let outcome = outcome.join().unwrap().unwrap();
        assert_eq!(outcome, CalendarEditOutcome::Closed, "{mode:?}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(
            heard.sidebars.lock().unwrap().len() + heard.pages.lock().unwrap().len(),
            drawn,
            "{mode:?}: nothing was drawn after the close"
        );
        // The calendar was made all the same.
        let again = Arc::new(Heard::default());
        let _second = open(&mut running, &again);
        until("the new list", &again, |h| row_named(h, "Late").is_some());
        running.mail.close();
    }
}

// ---- An event's details ---------------------------------------------------

/// The spot of the block titled `title` on the week the page shows.
pub(crate) fn spot_of(heard: &Heard, title: &str) -> Option<mailrs_ffi::EventSpotData> {
    heard.last_page().and_then(|p| {
        p.timed
            .iter()
            .find(|t| t.block.title == title)
            .map(|t| t.block.spot.clone())
    })
}

/// The spot of the block titled `title` on the lowest-numbered account that
/// has one. The second demo account holds an event or two of its own under
/// the first account's titles ("Lunch with Ana"), and which of them comes
/// first on the grid changes with the weekday.
pub(crate) fn first_account_spot_of(
    heard: &Heard,
    title: &str,
) -> Option<mailrs_ffi::EventSpotData> {
    heard.last_page().and_then(|p| {
        p.timed
            .iter()
            .filter(|t| t.block.title == title)
            .map(|t| &t.block.spot)
            .min_by_key(|spot| spot.account)
            .cloned()
    })
}

/// The spot of a block of the Sprint planning series: the Wednesday one, or
/// the one its update moved to Thursday, which is all of it there is in a
/// week whose Wednesday still lies ahead.
pub(crate) fn series_spot_of(heard: &Heard) -> Option<mailrs_ffi::EventSpotData> {
    heard.last_page().and_then(|p| {
        p.timed
            .iter()
            .find(|t| t.block.spot.id.starts_with("sprint-planning"))
            .map(|t| t.block.spot.clone())
    })
}

#[test]
fn the_demo_quarterly_review_shows_join_and_its_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, |h| {
            spot_of(h, "Quarterly review").is_some()
        });
        let spot = spot_of(&heard, "Quarterly review").unwrap();
        let shown = running
            .wait(30, calendar.details(spot.clone()))
            .unwrap()
            .expect("the details");
        assert_eq!(shown.spot, spot);
        assert_eq!(shown.title, "Quarterly review");
        assert_eq!(shown.calendar, "Design team");
        assert_eq!(shown.join.as_ref().unwrap().title, "Join with Google Meet");
        assert!(
            shown
                .join
                .unwrap()
                .url
                .starts_with("https://meet.google.com/")
        );
        assert_eq!(shown.place.unwrap().title, "Room 2.04, Rua Augusta 24");
        // The notes run past the cap, so Show More has a short form, and the
        // address in them is a link of its own.
        assert!(shown.notes_short.is_some(), "{mode:?}");
        assert!(
            shown
                .notes
                .iter()
                .any(|r| r.link.as_deref() == Some("https://docs.example.com/quarterly-review"))
        );
        assert_eq!(shown.people.as_deref(), Some("4 of 6 said yes"));
        running.mail.close();
    }
}

#[test]
fn the_demo_quarterly_review_lists_its_guests_and_its_files() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, |h| {
            spot_of(h, "Quarterly review").is_some()
        });
        let spot = spot_of(&heard, "Quarterly review").unwrap();
        let shown = running.wait(30, calendar.details(spot)).unwrap().unwrap();
        assert_eq!(shown.guests.len(), 6, "{mode:?}");
        assert_eq!(shown.guests_shown, 5);
        assert_eq!(shown.guests_more.as_deref(), Some("and 1 more"));
        assert_eq!(shown.guests[0].name, "Rita Lopes, organizer");
        assert_eq!(shown.files.len(), 1);
        let file = &shown.files[0];
        assert_eq!(file.title, "Quarterly review deck");
        assert!(
            file.url
                .as_deref()
                .unwrap()
                .starts_with("https://drive.google.com/")
        );
        assert!(file.spoken.contains("Quarterly review deck"));
        // The guest's three answers, none given yet.
        let answers = shown.answers.expect("a guest answers");
        assert_eq!(answers.buttons.len(), 3);
        assert!(answers.buttons.iter().all(|b| !b.filled));
        assert_eq!(answers.hint, "Not answered yet");
        running.mail.close();
    }
}

#[test]
fn an_invitation_on_the_calendar_finds_its_mail() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, |h| {
            spot_of(h, "Call with Rita").is_some()
        });
        let call = spot_of(&heard, "Call with Rita").unwrap();
        // The design review repeats on Tuesdays, which may have passed.
        calendar.step(1);
        until("next week", &heard, |h| {
            spot_of(h, "Offline editor design review").is_some()
        });
        let invited = spot_of(&heard, "Offline editor design review").unwrap();
        let found = running
            .wait(30, calendar.invitation_mail(invited.clone()))
            .unwrap()
            .expect("the mail the invitation came in");
        assert_eq!(found.account, invited.account);
        assert!(!found.thread_id.is_empty());
        assert!(
            running
                .wait(30, calendar.invitation_mail(call))
                .unwrap()
                .is_none(),
            "{mode:?}: no mail brought it"
        );
        running.mail.close();
    }
}

#[test]
fn a_more_card_lists_what_it_hides() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the week", &heard, |h| {
            h.last_page().is_some_and(|p| p.timed.len() > 3)
        });
        let page = heard.last_page().unwrap();
        let spots: Vec<_> = page
            .timed
            .iter()
            .take(3)
            .map(|t| t.block.spot.clone())
            .collect();
        let rows = running.wait(30, calendar.rows(spots.clone())).unwrap();
        let titles: Vec<_> = rows.iter().map(|r| r.block.title.clone()).collect();
        let wanted: Vec<_> = page
            .timed
            .iter()
            .take(3)
            .map(|t| t.block.title.clone())
            .collect();
        assert_eq!(titles, wanted, "{mode:?}");
        assert!(rows.iter().all(|r| !r.when.is_empty()));
        running.mail.close();
    }
}

#[test]
fn a_waiting_card_opens_its_event_with_its_details() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("a waiting card", &heard, |h| {
            h.waitings
                .lock()
                .unwrap()
                .last()
                .is_some_and(|c| !c.is_empty())
        });
        let card = heard.waitings.lock().unwrap().last().unwrap()[0].clone();
        calendar.open_waiting(card.spot.clone());
        until("its details", &heard, |h| {
            h.opened.lock().unwrap().iter().any(|d| d.spot == card.spot)
        });
        running.mail.close();
    }
}

#[test]
fn closing_the_calendar_drops_details_on_their_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (gate, reaching, let_go) = gated_on("details");
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_calendar_holding(Arc::clone(&heard) as Arc<dyn CalendarSink>, gate),
            )
            .unwrap();
        until("the week", &heard, |h| {
            spot_of(h, "Quarterly review").is_some()
        });
        let spot = spot_of(&heard, "Quarterly review").unwrap();
        let asking = Arc::clone(&held);
        let answer = std::thread::spawn(move || futures::executor::block_on(asking.details(spot)));
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let_go.close();
        assert_eq!(answer.join().unwrap().unwrap(), None, "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn a_saved_view_of_days_shows_as_the_week() {
    let _demo = demo_lock();
    let folder = tempfile::tempdir().expect("a folder for the settings");
    let path = folder.path().join("settings.toml");
    std::fs::write(&path, "calendar_view = \"3-days\"\n").expect("the settings write");
    let _settings = DemoVar::set("MAILRS_SETTINGS", &path);
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        // The kinds on the wire have no view of days, so only the range
        // and the arrows show which one the calendar took.
        assert_eq!(heard.last_page().unwrap().days.len(), 7);
        assert_eq!(heard.last_bar().unwrap().next, "Next Week");
        running.mail.close();
    }
}
