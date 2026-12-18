//! The calendar for Swift: the owner keeps the copy fresh (`keep`), and a
//! page the main window shows is read through the calendar run of
//! `mailrs_client` (`page`), its answers drawn as the records in `records`.

mod keep;
mod page;
mod records;

#[cfg(feature = "fake")]
pub use page::CalendarHold;
pub use page::{CalendarHandle, CalendarSink};
pub(crate) use page::OpenCalendar;
pub use records::{
    AgendaChange, AgendaDayData, AgendaRowData,
    CalendarBarData, CalendarMetricsData, CalendarPageData, CalendarViewKind, DayHeadingData,
    EventBlockData, EventLookKind, EventSpotData, EventStateKind, EventTypeData, EventTypeKind,
    MoreCardData, MonthBarData, MonthDayData, MonthWeekData, NewEventData, NowLineData,
    StripCardData, TimedBlockData, ViewChoiceData, WorkingBandData,
};
