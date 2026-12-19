//! The calendar for Swift: the owner keeps the copy fresh (`keep`), and a
//! page the main window shows is read through the calendar run of
//! `mailrs_client` (`page`), its answers drawn as the records in `records`.

mod changes;
mod details;
mod keep;
mod manage;
mod page;
mod records;
mod spaces;

#[cfg(feature = "fake")]
pub use page::CalendarHold;
pub(crate) use changes::{OwnedChanges, commit_all};
pub use changes::{
    CalendarListener, CalendarUndoData, EventChangeOutcome, EventQuestionData, EventResponseData,
    EventResponseLook, EventScopeData,
};
pub use details::{
    DetailsFocusKind, DetailsGuestData, DetailsLinkData, EventAnswerData, EventAnswersData,
    EventDetailsData, EventFileData, NoteRunData,
};
pub use page::{CalendarHandle, CalendarSink};
pub(crate) use page::OpenCalendar;
pub(crate) use spaces::{on_screen, start_on_mail};
pub use spaces::{
    CalendarCommandData, CalendarCommandKind, CalendarKeyKind, GridKeyKind, SpaceKind,
    SpaceSwitchData, SpaceToggleData,
};
pub use records::{
    CalendarAskData, CalendarSheetData, HolidayRegionData,
    AddCalendarData, AddCalendarKind, CalendarAccountData, CalendarColorData, CalendarEditOutcome,
    CalendarFixData, CalendarFixKind, CalendarListRowData, CalendarRowItemData,
    CalendarRowItemKind, CalendarSidebarData, HiddenCalendarData, MiniDayData, MiniMonthData,
    WaitingCardData,
    AgendaChange, AgendaDayData, AgendaRowData,
    CalendarBarData, CalendarMetricsData, CalendarPageData, CalendarViewKind, DayHeadingData,
    EventBlockData, EventLookKind, EventSpotData, EventStateKind, EventTypeData, EventTypeKind,
    MoreCardData, MonthBarData, MonthDayData, MonthWeekData, NewEventData, NowLineData,
    StripCardData, TimedBlockData, ViewChoiceData, WorkingBandData,
};
