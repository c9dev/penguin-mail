//! Dragging an event: the numbers a grid asks for as the pointer moves,
//! and the two calls that write the move. The numbers are plain functions
//! that answer at once, since a drag cannot wait on the owner thread; the
//! writes go to the owner like any change.

use std::rc::Rc;

use chrono::NaiveDate;
use chrono_tz::Tz;
use mailrs_client::calendar::changes as rules;
use mailrs_client::calendar::core_calendar::CoreCalendar;
use mailrs_client::calendar::drag::{self, Grab, Handle, Landing, Nudges};
use mailrs_client::calendar::run::Outcome;
use mailrs_domain::calendar::Occurrence;

use super::changes::{EventChangeOutcome, outcome};
use mailrs_client::calendar::draft::local_zone;
use super::page::{CalendarHandle, OpenCalendar};
use super::records::EventSpotData;
use super::spaces::GridKeyKind;
use crate::FfiError;
use crate::owner::Owned;

/// How far a press may wander and still be a click, in points: GTK's own
/// tolerance, which the Mac keeps.
const CLICK_TOLERANCE: f64 = 8.0;

/// The part of a card the pointer took hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DragHandleKind {
    /// The body moves the event.
    Move,
    /// The top edge moves its start.
    Start,
    /// The bottom edge moves its end.
    End,
}

/// One drag of an event, from the press on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct DragGrabData {
    pub handle: DragHandleKind,
    pub start: i64,
    pub end: i64,
    /// The pointer's time minus the grabbed edge's, at the press.
    pub offset: i64,
}

/// A span of time, and whether it covers whole days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct EventSpanData {
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
}

/// Which end of an all-day card the pointer took hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DragEdgeKind {
    Start,
    End,
}

fn handle_of(kind: DragHandleKind) -> Handle {
    match kind {
        DragHandleKind::Move => Handle::Body,
        DragHandleKind::Start => Handle::Start,
        DragHandleKind::End => Handle::End,
    }
}

fn grab_of(grab: DragGrabData) -> Grab {
    Grab {
        handle: handle_of(grab.handle),
        start: grab.start,
        end: grab.end,
        offset: grab.offset,
    }
}

fn span(start: i64, end: i64, all_day: bool) -> EventSpanData {
    EventSpanData {
        start,
        end,
        all_day,
    }
}

fn edge_of(edge: DragEdgeKind) -> drag::Edge {
    match edge {
        DragEdgeKind::Start => drag::Edge::Start,
        DragEdgeKind::End => drag::Edge::End,
    }
}

/// The zone an event is written in, UTC when it names none the app knows.
fn zone_of(name: &str) -> Tz {
    name.parse().unwrap_or(Tz::UTC)
}

fn day_of(day: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
}

/// The instant `hours` into `day` (`2026-09-24`) on the Mac's clock.
#[uniffi::export]
pub fn drag_instant(day: String, hours: f64) -> i64 {
    day_of(&day).map_or(0, |day| {
        mailrs_client::calendar_layout::instant_at(day, hours, &chrono::Local)
    })
}

/// Which part of a card `y` points at, `height` being the card's.
#[uniffi::export]
pub fn drag_handle_at(y: f64, height: f64) -> DragHandleKind {
    match drag::handle_at(y, height) {
        Handle::Body => DragHandleKind::Move,
        Handle::Start => DragHandleKind::Start,
        Handle::End => DragHandleKind::End,
    }
}

/// A drag that takes hold of an event at `pointer`.
#[uniffi::export]
pub fn drag_grab(handle: DragHandleKind, start: i64, end: i64, pointer: i64) -> DragGrabData {
    let grab = Grab::new(handle_of(handle), start, end, pointer);
    DragGrabData {
        handle,
        start,
        end,
        offset: grab.offset,
    }
}

/// The event's span with the pointer at `pointer`, unsnapped, so the card
/// moves as far as the hand does.
#[uniffi::export]
pub fn drag_follow(grab: DragGrabData, pointer: i64) -> EventSpanData {
    let (start, end) = grab_of(grab).follow(pointer);
    span(start, end, false)
}

/// Where the event lands on release: on the nearest quarter hour, inside
/// the day from `day_start` to `day_end`.
#[uniffi::export]
pub fn drag_settle(
    grab: DragGrabData,
    pointer: i64,
    day_start: i64,
    day_end: i64,
) -> EventSpanData {
    let (start, end) = grab_of(grab).settle(pointer, (day_start, day_end));
    span(start, end, false)
}

/// Whether a press that has moved `dx`, `dy` points still counts as a
/// click rather than a drag.
#[uniffi::export]
pub fn drag_is_click(dx: f64, dy: f64) -> bool {
    drag::is_click(dx, dy, CLICK_TOLERANCE)
}

/// The span a drag across empty time from `a` to `b` covers: whole
/// quarter hours, at least one.
#[uniffi::export]
pub fn drag_selection(a: i64, b: i64) -> EventSpanData {
    let (start, end) = drag::selection(a, b);
    span(start, end, false)
}

/// The half hour a single click on empty time at `at` opens quick create
/// at.
#[uniffi::export]
pub fn drag_click_slot(at: i64) -> EventSpanData {
    let offset = chrono::DateTime::from_timestamp_millis(at)
        .map_or(0, |at| {
            i64::from(at.with_timezone(&chrono::Local).offset().local_minus_utc()) * 1000
        });
    let (start, end) = drag::click_slot(at, offset);
    span(start, end, false)
}

/// A card's top, `top` points down a day `day` points tall, with
/// resistance past either edge.
#[uniffi::export]
pub fn drag_banded(top: f64, height: f64, day: f64) -> f64 {
    drag::banded(top, height, day)
}

/// The index of the Month cell under `(x, y)`, counted from the top left
/// of the six week rows, which are `weeks` points tall each.
#[uniffi::export]
pub fn drag_month_day_at(x: f64, y: f64, width: f64, weeks: Vec<i32>, rtl: bool) -> Option<u32> {
    drag::month_day_at(x, y, width, &weeks, rtl).and_then(|at| u32::try_from(at).ok())
}

/// The event moved `days` days: an all-day event by whole UTC days, a
/// timed one at the same wall-clock time in `zone`.
#[uniffi::export]
pub fn drag_by_days(start: i64, end: i64, all_day: bool, days: i64, zone: String) -> EventSpanData {
    let (start, end) = drag::by_days(start, end, all_day, days, zone_of(&zone));
    span(start, end, all_day)
}

/// Which end of an all-day card `x` points at, `width` being the card's.
#[uniffi::export]
pub fn drag_edge_at(x: f64, width: f64) -> Option<DragEdgeKind> {
    drag::edge_at(x, width).map(|edge| match edge {
        drag::Edge::Start => DragEdgeKind::Start,
        drag::Edge::End => DragEdgeKind::End,
    })
}

/// An all-day bar with its `edge` moved `days` days, never shorter than
/// one day.
#[uniffi::export]
pub fn drag_resize_days(start: i64, end: i64, edge: DragEdgeKind, days: i64) -> EventSpanData {
    let (start, end) = drag::resize_days(start, end, edge_of(edge), days);
    span(start, end, true)
}

/// Where a card in the all-day row lands after a drag of `days` columns,
/// by its body (`edge` none) or by one end.
#[uniffi::export]
pub fn drag_strip_landing(
    start: i64,
    end: i64,
    all_day: bool,
    edge: Option<DragEdgeKind>,
    days: i64,
    zone: String,
) -> EventSpanData {
    let landing = drag::strip_landing(start, end, all_day, edge.map(edge_of), days, zone_of(&zone));
    span(landing.start, landing.end, landing.all_day)
}

/// The span of an event made all-day on `day`.
#[uniffi::export]
pub fn drag_all_day_on(day: String) -> EventSpanData {
    day_of(&day).map_or_else(
        || span(0, 0, true),
        |day| {
            let (start, end) = drag::all_day_on(day);
            span(start, end, true)
        },
    )
}

/// The span of an all-day event dropped among the hours at `at`.
#[uniffi::export]
pub fn drag_timed_at(at: i64) -> EventSpanData {
    let (start, end) = drag::timed_at(at);
    span(start, end, false)
}

/// A run of keyboard nudges on one event: the quiet second after the last
/// press sends it as one move.
pub(crate) struct Nudging {
    spot: EventSpotData,
    occurrence: Occurrence,
    run: Nudges,
    /// Whether a timer already waits for the keyboard to rest.
    timing: bool,
}

impl OpenCalendar {
    /// Writes the move of `o` to `landing`: the question, the write and the
    /// Undo offer.
    async fn move_to(&self, o: &Occurrence, landing: Landing) -> Outcome {
        let (Some(owned), Some(run)) = (self.owned.upgrade(), self.run()) else {
            return Outcome::Failed;
        };
        let series = CoreCalendar(Rc::clone(&owned.core)).series_rules(o).await;
        run.change(rules::moving(o, &series, landing, local_zone()))
            .await
    }

    /// Sends the run of nudges as one move, once, or forgets one that
    /// ended where it began. A move that did not go through puts the page
    /// back as the copy holds it.
    fn send_nudges(self: &Rc<Self>, owned: &Rc<Owned>) {
        let Some(nudging) = self.nudging.take() else {
            return;
        };
        if !nudging.run.moved() {
            return;
        }
        let (start, end) = nudging.run.to;
        let open = Rc::clone(self);
        owned.tasks.spawner().spawn(Box::pin(async move {
            let done = open
                .move_to(
                    &nudging.occurrence,
                    Landing {
                        start,
                        end,
                        all_day: false,
                    },
                )
                .await;
            if done != Outcome::Done
                && open.live()
                && let Some(run) = open.run()
            {
                run.reload();
            }
            if !open.closed.get() {
                open.sink
                    .nudge_over(nudging.spot.clone(), done == Outcome::Done);
            }
        }));
    }

    /// Waits for the keyboard to rest, then sends the run. One timer serves
    /// the whole run: it waits out what [`Nudges::wait`] says is left each
    /// time it wakes.
    fn wait_for_nudges(self: &Rc<Self>, owned: &Rc<Owned>) {
        if let Some(nudging) = self.nudging.borrow_mut().as_mut() {
            if nudging.timing {
                return;
            }
            nudging.timing = true;
        }
        let (open, work) = (Rc::clone(self), Rc::clone(owned));
        owned.tasks.spawner().spawn(Box::pin(async move {
            let mut wait = drag::NUDGE_QUIET;
            loop {
                let pause = std::time::Duration::from_millis(u64::try_from(wait).unwrap_or(0));
                let _ = work
                    .core
                    .call(async move {
                        tokio::time::sleep(pause).await;
                        Ok::<(), mailrs_sync::SyncError>(())
                    })
                    .await;
                let now = i64::try_from(work.calendar_changes.now()).unwrap_or(i64::MAX);
                let left = open.nudging.borrow().as_ref().map(|n| n.run.wait(now));
                match left {
                    Some(0) => {
                        open.send_nudges(&work);
                        break;
                    }
                    Some(left) => wait = left,
                    None => break,
                }
            }
        }));
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// A drop moved or resized an event to `to`: the question, the write and
    /// the Undo offer. Anything but `Done` means the card goes back where
    /// it was. An event the person may not move is not asked about.
    pub async fn moved(
        &self,
        spot: EventSpotData,
        to: EventSpanData,
    ) -> Result<EventChangeOutcome, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let Some(o) = open.occurrence_of(&spot).await else {
                    return EventChangeOutcome::Failed;
                };
                if !open.movable(&o) {
                    return EventChangeOutcome::Canceled;
                }
                let landing = Landing {
                    start: to.start,
                    end: to.end,
                    all_day: to.all_day,
                };
                let done = open.move_to(&o, landing).await;
                let done = open.held("moved", Box::pin(async move { done })).await;
                if !open.live() {
                    return EventChangeOutcome::Closed;
                }
                outcome(done)
            })
        })
        .await
    }

    /// One press of a key that nudges the focused event: where its card sits
    /// now, or none when the event cannot be nudged. The presses of one
    /// quiet second go out as one move.
    pub async fn nudge(
        &self,
        spot: EventSpotData,
        key: GridKeyKind,
    ) -> Result<Option<EventSpanData>, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let o = open.occurrence_of(&spot).await?;
                if o.event.all_day || !open.movable(&o) {
                    return None;
                }
                // A run on another event is sent before this one starts.
                let other = open
                    .nudging
                    .borrow()
                    .as_ref()
                    .is_some_and(|n| n.spot != spot);
                if other {
                    open.send_nudges(&owned);
                }
                let now = i64::try_from(owned.calendar_changes.now()).unwrap_or(i64::MAX);
                let at = open
                    .nudging
                    .borrow()
                    .as_ref()
                    .map_or((o.start, o.end), |n| n.run.to);
                let to = match key {
                    GridKeyKind::Move { steps } => drag::nudge(at.0, at.1, i64::from(steps)),
                    GridKeyKind::Start { steps } => {
                        drag::stretch_start(at.0, at.1, i64::from(steps))
                    }
                    GridKeyKind::End { steps } => drag::stretch(at.0, at.1, i64::from(steps)),
                    GridKeyKind::Days { days } => {
                        drag::nudge_days(at.0, at.1, i64::from(days), zone_of(&o.event.zone))
                    }
                };
                {
                    let mut nudging = open.nudging.borrow_mut();
                    match nudging.as_mut() {
                        Some(n) => n.run.press(to, now),
                        None => {
                            let mut run = Nudges::start((o.start, o.end), now);
                            run.press(to, now);
                            *nudging = Some(Nudging {
                                spot: spot.clone(),
                                occurrence: o,
                                run,
                                timing: false,
                            });
                        }
                    }
                }
                open.wait_for_nudges(&owned);
                Some(span(to.0, to.1, false))
            })
        })
        .await
    }
}
