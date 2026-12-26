//! The calendar for Swift: the owner keeps the copy fresh (`keep`), and a
//! page the main window shows is read through the calendar run of
//! `mailrs_client` (`page`), its answers drawn as the records in `records`.

mod changes;
mod details;
mod drag;
mod editor;
mod keep;
mod manage;
mod next;
mod page;
mod quick;
mod records;
mod reminders;
pub(crate) mod spaces;

pub use changes::{
    CalendarListener, CalendarUndoData, EventChangeOutcome, EventQuestionData, EventResponseData,
    EventResponseLook, EventScopeData,
};
pub(crate) use changes::{Deleted, OwnedChanges, commit_all, delete_events};
pub use details::{
    DetailsFocusKind, DetailsGuestData, DetailsLinkData, EventAnswerData, EventAnswersData,
    EventDetailsData, EventFileData, NoteRunData,
};
pub use drag::{
    DragEdgeKind, DragGrabData, DragHandleKind, EventSpanData, drag_all_day_on, drag_banded,
    drag_by_days, drag_click_slot, drag_edge_at, drag_follow, drag_grab, drag_handle_at,
    drag_instant, drag_is_click, drag_month_day_at, drag_resize_days, drag_selection, drag_settle,
    drag_strip_landing, drag_timed_at,
};
#[cfg(feature = "fake")]
pub use editor::EventEditorHold;
pub(crate) use editor::OpenEditor;
pub use editor::{
    CustomRepeatData, EventEditorHandle, EventFormData, EventPartKind, FormCalendarData,
    FormColorData, FormDayData, FormDeclinesData, FormFileData, FormGuestData, FormReminderData,
    FormTimeData, FormVideoData, FormZoneData, GuestsAnswer, RepeatEndKind, RepeatUnitKind,
    UploadStateKind, custom_repeat_units, custom_repeat_words,
};
pub use next::NextEventData;
pub(crate) use next::OwnedNext;
#[cfg(feature = "fake")]
pub use page::CalendarHold;
pub(crate) use page::OpenCalendar;
pub use page::{CalendarHandle, CalendarSink};
pub use quick::{QuickCalendarData, QuickEventData, QuickWhenData};
pub use records::{
    AddCalendarData, AddCalendarKind, AgendaChange, AgendaDayData, AgendaRowData,
    CalendarAccountData, CalendarAskData, CalendarBarData, CalendarColorData, CalendarConnectData,
    CalendarEditOutcome, CalendarEmptyData, CalendarFixData, CalendarFixKind, CalendarListRowData,
    CalendarMetricsData, CalendarPageData, CalendarRowItemData, CalendarRowItemKind,
    CalendarSheetData, CalendarSidebarData, CalendarViewKind, DayHeadingData, EventBlockData,
    EventLookKind, EventSpotData, EventStateKind, EventTypeData, EventTypeKind, HiddenCalendarData,
    HolidayRegionData, MiniDayData, MiniMonthData, MonthBarData, MonthDayData, MonthWeekData,
    MoreCardData, NewEventData, NowLineData, StripCardData, TaskLaneDayData, TaskRingData,
    TimedBlockData, ViewChoiceData, WaitingCardData, WorkingBandData,
};
pub(crate) use reminders::{OwnedReminders, OwnedTaskReminders, Ports};
pub use reminders::{
    ReminderButtonData, ReminderButtonKind, ReminderNoticeData, ReminderOutcome, ReminderPoster,
};
pub use spaces::{
    CalendarCommandData, CalendarCommandKind, CalendarKeyKind, GridKeyKind, SpaceKind,
    SpaceSwitchData, SpaceToggleData,
};
pub(crate) use spaces::{on_screen, start_on_mail};
