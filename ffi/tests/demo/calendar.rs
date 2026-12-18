//! The calendar copy kept fresh by the owner, through `PenguinMail`,
//! against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, DemoVar, Running, demo_lock};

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
    CalendarBarData, CalendarHandle, CalendarHold, CalendarPageData, CalendarSink,
    CalendarViewKind,
};

/// What the page said, in order.
#[derive(Default)]
struct Heard {
    bars: Mutex<Vec<CalendarBarData>>,
    pages: Mutex<Vec<CalendarPageData>>,
    scrolls: Mutex<Vec<f64>>,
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
}

impl Heard {
    fn last_page(&self) -> Option<CalendarPageData> {
        self.pages.lock().unwrap().last().cloned()
    }

    fn last_bar(&self) -> Option<CalendarBarData> {
        self.bars.lock().unwrap().last().cloned()
    }
}

/// Waits, a little at a time, until `done` holds of what the page heard.
fn until(what: &str, heard: &Arc<Heard>, done: impl Fn(&Heard) -> bool) {
    for _ in 0..300 {
        if done(heard) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn open(running: &mut Running, heard: &Arc<Heard>) -> Arc<CalendarHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.open_calendar(Arc::clone(heard) as Arc<dyn CalendarSink>))
        .unwrap()
}

/// Holds every page read until the test lets them all go.
struct Gate {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl CalendarHold for Gate {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != "page" {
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
    let (reached, reaching) = async_channel::unbounded();
    let (let_go, release) = async_channel::bounded(1);
    (Arc::new(Gate { reached, release }), reaching, let_go)
}

fn first_day(heard: &Heard) -> Option<String> {
    heard
        .last_page()
        .and_then(|p| p.days.first().map(|d| d.day.clone()))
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
        assert_eq!(columns, [0, 1, 2, 3, 4], "{mode:?}: the weekday stand-up");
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
        let planning = page
            .timed
            .iter()
            .find(|t| t.block.title == "Sprint planning")
            .expect("sprint planning");
        let dentist = page
            .timed
            .iter()
            .find(|t| t.block.title == "Dentist" && t.column == planning.column)
            .expect("the dentist the same day");
        assert_eq!((planning.lanes, dentist.lanes), (2, 2));
        assert_ne!(planning.lane, dentist.lane);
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
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the week", &heard, week_with_blocks);
        let page = heard.last_page().unwrap();
        let review = page
            .timed
            .iter()
            .find(|t| t.block.title == "Design review")
            .expect("the design review");
        assert!(review.block.time.starts_with("11:00"), "{}", review.block.time);
        assert!(review.block.time.ends_with("12:00"), "{}", review.block.time);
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
        let after = first_day(&heard).unwrap().parse::<chrono::NaiveDate>().unwrap();
        assert_eq!(after, before.parse::<chrono::NaiveDate>().unwrap() + chrono::Days::new(7));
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
        until("today", &heard, |h| first_day(h).as_deref() == Some(home.as_str()));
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
                mail.on_owner(|core| -> futures::future::LocalBoxFuture<'static, std::path::PathBuf> {
                    let path = mailrs_client::settings::Settings::path_for(core.demo_folder());
                    Box::pin(async move { path })
                }),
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
        until("a scroll", &heard, |h| !h.scrolls.lock().unwrap().is_empty());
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
        // The newer read is out too before anything is let go.
        running.wait(30, async { reaching.recv().await }).unwrap();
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
