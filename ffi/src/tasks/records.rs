//! The Tasks page as Swift draws it. The words, the order and what each
//! menu offers come from `mailrs_client::tasks::page`.

use chrono::{NaiveDate, NaiveTime};
use mailrs_client::clock_format::time_text;
use mailrs_client::tasks::page::{self, Choice, Filter, Mark, Nav, Page, Row};
use mailrs_client::tasks::run::Edit;
use mailrs_client::tasks::words;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks::{Repeat, Task};

const DATE: &str = "%Y-%m-%d";
const CLOCK: &str = "%H:%M";

/// A view or a list of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TaskFilterKind {
    Today,
    Upcoming,
    All,
    FromMail,
    Done,
    List { id: i64 },
}

impl From<Filter> for TaskFilterKind {
    fn from(filter: Filter) -> Self {
        match filter {
            Filter::Today => Self::Today,
            Filter::Upcoming => Self::Upcoming,
            Filter::All => Self::All,
            Filter::FromMail => Self::FromMail,
            Filter::Done => Self::Done,
            Filter::List(id) => Self::List { id },
        }
    }
}

impl From<TaskFilterKind> for Filter {
    fn from(kind: TaskFilterKind) -> Self {
        match kind {
            TaskFilterKind::Today => Self::Today,
            TaskFilterKind::Upcoming => Self::Upcoming,
            TaskFilterKind::All => Self::All,
            TaskFilterKind::FromMail => Self::FromMail,
            TaskFilterKind::Done => Self::Done,
            TaskFilterKind::List { id } => Self::List(id),
        }
    }
}

/// One line of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskNavData {
    pub filter: TaskFilterKind,
    pub label: String,
    /// The open tasks in it, 0 for none and for Done.
    pub count: u32,
    /// A list's color, `#rrggbb`.
    pub color: Option<String>,
    /// A list's place in the palette, for its Color menu.
    pub hue: Option<u32>,
    pub spoken: String,
}

impl From<Nav> for TaskNavData {
    fn from(nav: Nav) -> Self {
        TaskNavData {
            filter: nav.filter.into(),
            label: nav.label,
            count: nav.count as u32,
            color: nav.hue.map(color),
            hue: nav.hue.map(|h| h as u32),
            spoken: nav.spoken,
        }
    }
}

fn color(hue: usize) -> String {
    page::hue_color(hue).to_string()
}

/// What a small mark stands for: in a row's second line, or under the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TaskMarkKind {
    Mail,
    List,
    Reminder,
    Repeat,
    Steps,
    Due,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskMarkData {
    pub kind: TaskMarkKind,
    pub text: String,
    /// A list's color.
    pub color: Option<String>,
}

/// The heading above the first task of a group.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskHeadingData {
    pub label: String,
    pub sub: Option<String>,
    /// The overdue group, which offers Move to Today.
    pub overdue: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskRowData {
    pub id: i64,
    pub title: String,
    pub done: bool,
    /// Ticked, and its row is on its way out.
    pub leaving: bool,
    pub late: bool,
    pub color: String,
    pub heading: Option<TaskHeadingData>,
    pub marks: Vec<TaskMarkData>,
    /// The date at the end, empty when there is nothing to say.
    pub when: String,
    pub spoken: String,
    /// What the circle does, for its tooltip, and with the task's name for
    /// a screen reader.
    pub tick_help: String,
    pub tick_name: String,
    /// The day it is due, "YYYY-MM-DD", for the date picker.
    pub due: Option<String>,
    /// It is not due tomorrow already.
    pub can_wait: bool,
}

/// What an empty page says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TasksEmptyData {
    pub title: String,
    pub body: String,
    /// The page offers Show Upcoming.
    pub upcoming: bool,
}

/// One line of a menu of the open task. `value` goes back as it is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskChoiceData {
    pub label: String,
    pub hint: Option<String>,
    pub checked: bool,
    /// The line asks for a date or a time instead of setting `value`.
    pub asks: bool,
    pub value: Option<String>,
}

fn choices<T>(
    from: Vec<Choice<Option<T>>>,
    text: impl Fn(T) -> String,
) -> Vec<TaskChoiceData> {
    from.into_iter()
        .map(|c| TaskChoiceData {
            label: c.label,
            hint: c.hint,
            checked: c.checked,
            asks: c.sets.is_none(),
            value: c.sets.flatten().map(&text),
        })
        .collect()
}

/// The message a task came from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskMessageData {
    pub from: String,
    /// The sender's name alone, for the picture.
    pub name: String,
    pub email: String,
    pub date: Option<String>,
    pub subject: String,
    pub snippet: String,
    pub done_on_reply: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskStepData {
    pub title: String,
    pub done: bool,
    /// "Remove step: Get the quote".
    pub remove_name: String,
}

/// The open task.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskPaneData {
    pub id: i64,
    pub title: String,
    pub notes: String,
    pub done: bool,
    pub late: bool,
    pub color: String,
    pub tick_help: String,
    pub tick_name: String,
    /// The day and the time as the pickers take them, "YYYY-MM-DD" and
    /// "HH:MM".
    pub due: Option<String>,
    pub remind: Option<String>,
    pub due_words: String,
    pub remind_words: String,
    pub repeat_words: String,
    pub list: i64,
    pub list_name: String,
    pub due_choices: Vec<TaskChoiceData>,
    pub remind_choices: Vec<TaskChoiceData>,
    pub repeat_choices: Vec<TaskChoiceData>,
    pub message: Option<TaskMessageData>,
    pub steps: Vec<TaskStepData>,
}

/// The whole page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TasksPageData {
    pub filter: TaskFilterKind,
    pub title: String,
    /// The line under the title, and the one a narrow window shows.
    pub sub: String,
    pub short_sub: String,
    pub views: Vec<TaskNavData>,
    pub lists: Vec<TaskNavData>,
    pub rows: Vec<TaskRowData>,
    /// Why there are no rows, when there are none.
    pub empty: Option<TasksEmptyData>,
    /// The page has its entry.
    pub takes_entry: bool,
    pub open: Option<TaskPaneData>,
}

pub(super) fn tick_words(task: &Task) -> (String, String) {
    let (help, name) = match task.is_done() {
        true => (gettext("Mark not done"), gettext("Mark not done: {title}")),
        false => (gettext("Mark done"), gettext("Mark done: {title}")),
    };
    (help, fill(&name, &[("title", &task.title)]))
}

fn row(row: Row, page: &Page) -> TaskRowData {
    let (tick_help, tick_name) = tick_words(&row.task);
    let marks = row
        .marks()
        .into_iter()
        .map(|(mark, text)| TaskMarkData {
            kind: match mark {
                Mark::Mail => TaskMarkKind::Mail,
                Mark::List(_) => TaskMarkKind::List,
                Mark::Reminder => TaskMarkKind::Reminder,
                Mark::Repeat => TaskMarkKind::Repeat,
                Mark::Steps => TaskMarkKind::Steps,
            },
            text,
            color: match mark {
                Mark::List(hue) => Some(color(hue)),
                _ => None,
            },
        })
        .collect();
    TaskRowData {
        marks,
        when: row.when(),
        spoken: row.spoken(),
        late: row.late(),
        id: row.task.id,
        done: row.task.is_done(),
        leaving: page.leaving.contains(&row.task.id),
        color: color(row.list.as_ref().map_or(0, |(_, hue)| *hue)),
        heading: row.heading.map(|h| TaskHeadingData {
            overdue: h.group == mailrs_client::tasks::group::Group::Overdue,
            label: h.label,
            sub: h.sub,
        }),
        tick_help,
        tick_name,
        due: row.task.due.map(date_text),
        can_wait: !row.task.is_done() && row.task.due != Some(words::after(row.today, 1)),
        title: row.task.title,
    }
}

fn pane(task: &Task, page: &Page) -> TaskPaneData {
    let (tick_help, tick_name) = tick_words(task);
    let list = page.list(task.list_id);
    TaskPaneData {
        id: task.id,
        title: task.title.clone(),
        notes: task.notes.clone(),
        done: task.is_done(),
        late: page::is_late(task, page.today),
        color: color(list.map_or(0, |l| page::hue_of(&l.color))),
        tick_help,
        tick_name,
        due: task.due.map(date_text),
        remind: task.remind.map(clock_text),
        due_words: words::due_words(task.due, page.today),
        remind_words: task.remind.map_or_else(|| gettext("Off"), time_text),
        repeat_words: task
            .repeat
            .map_or_else(|| gettext("Never"), |r| words::repeat_words(r, task.due)),
        list: task.list_id,
        list_name: list.map(|l| l.name.clone()).unwrap_or_default(),
        due_choices: choices(page::due_choices(task, page.today), date_text),
        remind_choices: choices(page::remind_choices(task), clock_text),
        repeat_choices: choices(page::repeat_choices(task), |r| r.as_str().to_string()),
        message: task.link.as_ref().map(|link| TaskMessageData {
            from: words::party_words(link),
            name: link.from.display().to_string(),
            email: link.from.email.clone(),
            date: link
                .sent_at
                .map(|at| mailrs_client::format::relative_date(at, chrono::Local::now())),
            subject: link.subject.clone(),
            snippet: link.snippet.clone(),
            done_on_reply: task.done_on_reply,
        }),
        steps: task
            .steps
            .iter()
            .map(|s| TaskStepData {
                title: s.title.clone(),
                done: s.done,
                remove_name: fill(&gettext("Remove step: {title}"), &[("title", &s.title)]),
            })
            .collect(),
    }
}

impl From<&Page> for TasksPageData {
    fn from(page: &Page) -> Self {
        let rows: Vec<TaskRowData> = page.rows().into_iter().map(|r| row(r, page)).collect();
        TasksPageData {
            filter: page.filter.into(),
            title: page.title(),
            sub: page.sub(rows.len(), false),
            short_sub: page.sub(rows.len(), true),
            views: page.views().into_iter().map(Into::into).collect(),
            lists: page.list_rows().into_iter().map(Into::into).collect(),
            empty: rows.is_empty().then(|| {
                let words = page.empty();
                TasksEmptyData {
                    title: words.title,
                    body: words.body,
                    upcoming: words.upcoming,
                }
            }),
            rows,
            takes_entry: page.takes_entry(),
            open: page.open.and_then(|id| page.task(id)).map(|t| pane(t, page)),
        }
    }
}

/// What was read in the entry: the day, the time and the list.
pub(super) fn chips(page: &Page, text: &str) -> Vec<TaskMarkData> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let draft = page.draft(text);
    let mut chips = vec![TaskMarkData {
        kind: TaskMarkKind::Due,
        text: words::due_words(draft.due, page.today),
        color: None,
    }];
    if let Some(at) = draft.remind {
        chips.push(TaskMarkData {
            kind: TaskMarkKind::Reminder,
            text: time_text(at),
            color: None,
        });
    }
    if let Some(list) = draft.list.and_then(|id| page.list(id)) {
        chips.push(TaskMarkData {
            kind: TaskMarkKind::List,
            text: list.name.clone(),
            color: Some(color(page::hue_of(&list.color))),
        });
    }
    chips
}

/// One change to the open task. A time is "HH:MM", and a repeat is what
/// [`TaskChoiceData::value`] gave.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TaskEditData {
    Text { title: String, notes: String },
    Remind { at: Option<String> },
    Repeat { every: Option<String> },
    List { id: i64 },
    DoneOnReply { on: bool },
    AddStep { title: String },
    TickStep { at: u32 },
    RemoveStep { at: u32 },
}

impl TaskEditData {
    /// The edit, or `None` for a time or a repeat that cannot be read.
    pub(super) fn read(self) -> Option<Edit> {
        Some(match self {
            Self::Text { title, notes } => Edit::Text { title, notes },
            Self::Remind { at } => Edit::Remind(match at {
                Some(text) => Some(NaiveTime::parse_from_str(&text, CLOCK).ok()?),
                None => None,
            }),
            Self::Repeat { every } => Edit::Repeat(match every {
                Some(text) => Some(text.parse::<Repeat>().ok()?),
                None => None,
            }),
            Self::List { id } => Edit::List(id),
            Self::DoneOnReply { on } => Edit::DoneOnReply(on),
            Self::AddStep { title } => Edit::AddStep(title),
            Self::TickStep { at } => Edit::TickStep(at as usize),
            Self::RemoveStep { at } => Edit::RemoveStep(at as usize),
        })
    }
}

pub(super) fn date_text(day: NaiveDate) -> String {
    day.format(DATE).to_string()
}

fn clock_text(at: NaiveTime) -> String {
    at.format(CLOCK).to_string()
}

/// The day `text` names: `Some(None)` clears it, and `None` is no day at all.
pub(super) fn day_of(text: Option<String>) -> Option<Option<NaiveDate>> {
    match text {
        Some(text) => NaiveDate::parse_from_str(&text, DATE).ok().map(Some),
        None => Some(None),
    }
}

/// What just happened, with Undo while there is something to take back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TasksLaneData {
    pub words: String,
    pub undo: bool,
    /// Give it to `TasksHandle::lane_done` after `seconds`.
    pub token: u64,
    pub seconds: u32,
}

/// What deleting a list asks.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskListQuestionData {
    pub heading: String,
    pub body: String,
    pub delete: String,
}

/// The conversation a task came from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskThreadData {
    pub account: i64,
    pub thread: String,
}

/// A color a list can take.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TaskColorData {
    pub name: String,
    pub color: String,
}
