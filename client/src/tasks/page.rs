//! What the Tasks page shows, with no widget in it: the views and the lists
//! with their counts, the rows under their headings, the words of an empty
//! page, what the entry would make and what the open task's menus offer.
//! The GTK page and the Mac's both draw this.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate, NaiveTime, Weekday};
use mailrs_domain::calendar::EVENT_COLORS;
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::tasks::{List, Repeat, Task};

use super::group::{Group, groups};
use super::{entry, words};
use crate::clock_format::time_text;

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Today,
    Upcoming,
    All,
    FromMail,
    Done,
    List(i64),
}

impl Filter {
    /// The views above the lists, in the order the sidebar shows them.
    pub const VIEWS: [Filter; 5] = [
        Filter::Today,
        Filter::Upcoming,
        Filter::All,
        Filter::FromMail,
        Filter::Done,
    ];

    /// Whether `task` belongs in this view on `today`.
    fn takes(self, task: &Task, today: NaiveDate) -> bool {
        let open = !task.is_done();
        match self {
            Filter::Today => open && task.due.is_some_and(|d| d <= today),
            Filter::Upcoming => open && task.due.is_some_and(|d| d > today),
            Filter::All => open,
            Filter::FromMail => open && task.link.is_some(),
            Filter::Done => task.is_done(),
            Filter::List(id) => open && task.list_id == id,
        }
    }
}

/// The page as it stands.
#[derive(Debug, Clone)]
pub struct Page {
    pub lists: Vec<List>,
    pub tasks: Vec<Task>,
    pub filter: Filter,
    /// The search text; `None` while the search is closed.
    pub query: Option<String>,
    /// The task whose pane is open.
    pub open: Option<i64>,
    /// Ticked tasks whose rows are still fading out.
    pub leaving: HashSet<i64>,
    pub today: NaiveDate,
    /// "free from 13:00 to 15:00", read from the calendar for today.
    pub free: Option<String>,
}

/// The heading above the first task of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub group: Group,
    pub label: String,
    /// Tomorrow's date in full.
    pub sub: Option<String>,
}

/// One row of the list, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub task: Task,
    pub heading: Option<Heading>,
    /// The list's name and its place in the palette.
    pub list: Option<(String, usize)>,
    /// The list shows in the row unless the view is that list.
    pub show_list: bool,
    /// Today's own tasks need no date: the heading says it.
    pub hide_today: bool,
    /// The first row of a group has no line above it.
    pub first: bool,
    pub today: NaiveDate,
}

/// What a mark in a row's second line stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The person the task's message names.
    Mail,
    /// The task's list, by its place in the palette.
    List(usize),
    Reminder,
    Repeat,
    Steps,
}

impl Row {
    /// The date at the row's end, empty when there is nothing to say.
    pub fn when(&self) -> String {
        if self.task.is_done() || (self.hide_today && self.task.due == Some(self.today)) {
            String::new()
        } else {
            words::due_words(self.task.due, self.today)
        }
    }

    /// Whether the task is open and its day has passed.
    pub fn late(&self) -> bool {
        is_late(&self.task, self.today)
    }

    /// The marks of the row's second line, in order.
    pub fn marks(&self) -> Vec<(Mark, String)> {
        let task = &self.task;
        let mut marks = Vec::new();
        if let Some(link) = &task.link {
            marks.push((Mark::Mail, words::party_words(link)));
        }
        if let (true, Some((name, hue))) = (self.show_list, &self.list) {
            marks.push((Mark::List(*hue), name.clone()));
        }
        if let Some(at) = task.remind {
            marks.push((Mark::Reminder, time_text(at)));
        }
        if let Some(repeat) = task.repeat {
            marks.push((Mark::Repeat, words::repeat_words(repeat, task.due)));
        }
        if !task.steps.is_empty() {
            let done = task.steps.iter().filter(|s| s.done).count();
            let words = fill(
                &gettext("{done} of {total}"),
                &[
                    ("done", &done.to_string()),
                    ("total", &task.steps.len().to_string()),
                ],
            );
            marks.push((Mark::Steps, words));
        }
        marks
    }

    /// What a screen reader says for the row.
    pub fn spoken(&self) -> String {
        let mut said = vec![self.task.title.clone()];
        if self.task.is_done() {
            said.push(gettext("Done"));
        } else if self.task.due.is_some() {
            said.push(words::due_words(self.task.due, self.today));
        }
        if let Some((name, _)) = &self.list {
            said.push(name.clone());
        }
        if let Some(link) = &self.task.link {
            said.push(words::party_words(link));
        }
        said.join(", ")
    }
}

/// Whether `task` is open and its day has passed.
pub fn is_late(task: &Task, today: NaiveDate) -> bool {
    !task.is_done() && task.due.is_some_and(|d| d < today)
}

/// One line of the sidebar: a view or a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nav {
    pub filter: Filter,
    pub label: String,
    /// The open tasks in it. Done counts none.
    pub count: usize,
    /// A list's place in the palette.
    pub hue: Option<usize>,
    /// What a screen reader says, with the count.
    pub spoken: String,
}

/// What an empty page says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empty {
    pub title: String,
    pub body: String,
    /// The page offers Show Upcoming.
    pub upcoming: bool,
}

/// What the entry would make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    /// The day typed, or the one the view implies.
    pub due: Option<NaiveDate>,
    pub remind: Option<NaiveTime>,
    /// The list typed, the one on screen, or the first.
    pub list: Option<i64>,
}

impl Draft {
    /// The task this makes, or `None` while it has no name.
    pub fn task(&self, now: EpochMillis) -> Option<Task> {
        if self.title.trim().is_empty() {
            return None;
        }
        let mut task = Task::new(self.list.unwrap_or(0), &self.title, now);
        task.due = self.due;
        task.remind = self.remind;
        Some(task)
    }
}

/// What a delete of a list that holds tasks asks first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub heading: String,
    pub body: String,
    pub delete: String,
}

/// The palette place of a stored color, 0 for one it does not know.
pub fn hue_of(color: &str) -> usize {
    EVENT_COLORS
        .iter()
        .position(|(_, hex)| hex.eq_ignore_ascii_case(color))
        .unwrap_or(0)
}

/// The `#rrggbb` of the palette color at `index`.
pub fn hue_color(index: usize) -> &'static str {
    EVENT_COLORS[index % EVENT_COLORS.len()].1
}

/// The group heading's words.
pub fn group_words(group: Group) -> String {
    match group {
        Group::Overdue => gettext("Overdue"),
        Group::Today => gettext("Today"),
        Group::Tomorrow => gettext("Tomorrow"),
        Group::ThisWeek => gettext("This week"),
        Group::Later => gettext("Later"),
        Group::NoDate => gettext("No date"),
    }
}

impl Page {
    pub fn new(today: NaiveDate) -> Page {
        Page {
            lists: Vec::new(),
            tasks: Vec::new(),
            filter: Filter::Today,
            query: None,
            open: None,
            leaving: HashSet::new(),
            today,
            free: None,
        }
    }

    /// Moves off a list that is gone, back to Today, and closes the pane of
    /// a task that is.
    pub fn settle(&mut self) {
        if let Filter::List(id) = self.filter
            && !self.lists.iter().any(|l| l.id == id)
        {
            self.filter = Filter::Today;
        }
        if let Some(open) = self.open
            && self.task(open).is_none()
        {
            self.open = None;
        }
    }

    /// Forgets ticked tasks no row shows, such as one ticked in the pane
    /// during a search that leaves it out: no row fades to say it went.
    pub fn let_hidden_go(&mut self) {
        if self.leaving.is_empty() {
            return;
        }
        let shown: HashSet<i64> = self.visible().into_iter().map(|(_, t)| t.id).collect();
        self.leaving.retain(|id| shown.contains(id));
    }

    pub fn task(&self, id: i64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn list(&self, id: i64) -> Option<&List> {
        self.lists.iter().find(|l| l.id == id)
    }

    /// The tasks the view shows, in the order the rows take them.
    pub fn visible(&self) -> Vec<(Option<Group>, Task)> {
        if let Some(query) = self.query.as_deref().filter(|q| !q.trim().is_empty()) {
            let needle = entry::fold(query.trim());
            let mut found: Vec<Task> = self
                .tasks
                .iter()
                .filter(|t| {
                    let from = t.link.as_ref().map_or(String::new(), |l| {
                        format!("{} {}", words::party_words(l), l.from.email)
                    });
                    entry::fold(&format!("{} {}", t.title, from)).contains(&needle)
                })
                .cloned()
                .collect();
            found.sort_by_key(|t| (t.is_done(), t.due, t.created_at));
            return found.into_iter().map(|t| (None, t)).collect();
        }
        let mut mine: Vec<Task> = self
            .tasks
            .iter()
            .filter(|t| self.filter.takes(t, self.today) || self.leaving.contains(&t.id))
            .cloned()
            .collect();
        if self.filter == Filter::Done {
            mine.sort_by_key(|t| std::cmp::Reverse(t.done_at));
            return mine.into_iter().map(|t| (None, t)).collect();
        }
        groups(&mine, self.today)
            .into_iter()
            .flat_map(|(group, tasks)| tasks.into_iter().map(move |t| (Some(group), t)))
            .collect()
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut previous = None;
        self.visible()
            .into_iter()
            .enumerate()
            .map(|(at, (group, task))| {
                let opens = group.is_some() && group != previous;
                previous = group;
                let heading = group.filter(|_| opens).map(|group| Heading {
                    group,
                    label: group_words(group),
                    sub: (group == Group::Tomorrow).then(|| {
                        crate::calendar_words::full_date_words(words::after(self.today, 1))
                    }),
                });
                Row {
                    first: at == 0 || heading.is_some(),
                    heading,
                    list: self
                        .list(task.list_id)
                        .map(|l| (l.name.clone(), hue_of(&l.color))),
                    show_list: !matches!(self.filter, Filter::List(_)),
                    hide_today: self.filter == Filter::Today,
                    task,
                    today: self.today,
                }
            })
            .collect()
    }

    pub fn title(&self) -> String {
        self.title_of(self.filter)
    }

    fn title_of(&self, filter: Filter) -> String {
        match filter {
            Filter::Today => gettext("Today"),
            Filter::Upcoming => gettext("Upcoming"),
            Filter::All => gettext("All Tasks"),
            Filter::FromMail => gettext("From Mail"),
            Filter::Done => gettext("Done"),
            Filter::List(id) => self.list(id).map(|l| l.name.clone()).unwrap_or_default(),
        }
    }

    /// The line under the title: the date on Today, with the free time
    /// where there is room, and how many tasks show elsewhere. `narrow`
    /// says the date short and drops the free time.
    pub fn sub(&self, shown: usize, narrow: bool) -> String {
        if self.filter != Filter::Today {
            return fill_plural(
                "{count} task",
                "{count} tasks",
                shown,
                &[("count", &shown.to_string())],
            );
        }
        if narrow {
            return self
                .today
                .format_localized("%a %-d %b", date_locale())
                .to_string();
        }
        let date = crate::calendar_words::full_date_words(self.today);
        match &self.free {
            Some(free) => format!("{date} \u{b7} {free}"),
            None => date,
        }
    }

    /// Why the list is empty.
    pub fn empty(&self) -> Empty {
        let coming = self
            .tasks
            .iter()
            .filter(|t| Filter::Upcoming.takes(t, self.today))
            .count();
        let searching = self.query.as_deref().is_some_and(|q| !q.trim().is_empty());
        let (title, body) = if searching {
            (
                gettext("No task matches"),
                gettext("Try a word from the task, or the name of the person who wrote to you."),
            )
        } else if self.filter == Filter::Today {
            (
                gettext("Nothing left for today"),
                match coming {
                    0 => gettext("Add a task above, or make one from a message."),
                    n => fill_plural(
                        "{count} task is coming up.",
                        "{count} tasks are coming up.",
                        n,
                        &[("count", &n.to_string())],
                    ),
                },
            )
        } else if self.filter == Filter::Done {
            (
                gettext("Nothing done yet"),
                gettext("Tasks you tick off stay here for 30 days."),
            )
        } else {
            (
                gettext("No tasks here"),
                gettext("Add one above, or press Add Task on a message."),
            )
        };
        Empty {
            title,
            body,
            upcoming: self.filter == Filter::Today && coming > 0 && !searching,
        }
    }

    fn nav(&self, filter: Filter) -> Nav {
        let count = match filter {
            Filter::Done => 0,
            _ => self
                .tasks
                .iter()
                .filter(|t| filter.takes(t, self.today))
                .count(),
        };
        let label = self.title_of(filter);
        let spoken = match count {
            0 => label.clone(),
            n => fill_plural(
                "{name}, {count} task",
                "{name}, {count} tasks",
                n,
                &[("name", &label), ("count", &n.to_string())],
            ),
        };
        Nav {
            filter,
            label,
            count,
            hue: match filter {
                Filter::List(id) => self.list(id).map(|l| hue_of(&l.color)),
                _ => None,
            },
            spoken,
        }
    }

    /// The sidebar's views.
    pub fn views(&self) -> Vec<Nav> {
        Filter::VIEWS.into_iter().map(|f| self.nav(f)).collect()
    }

    /// The sidebar's lists.
    pub fn list_rows(&self) -> Vec<Nav> {
        self.lists
            .iter()
            .map(|l| self.nav(Filter::List(l.id)))
            .collect()
    }

    /// Open tasks due today or before.
    pub fn due_count(&self) -> i64 {
        self.tasks
            .iter()
            .filter(|t| Filter::Today.takes(t, self.today))
            .count() as i64
    }

    /// Whether the page has its entry: Done takes no new task, and a search
    /// stands in the entry's place.
    pub fn takes_entry(&self) -> bool {
        self.filter != Filter::Done && self.query.is_none()
    }

    /// What `text` in the entry would make.
    pub fn draft(&self, text: &str) -> Draft {
        let found = entry::read(text, self.today, &self.lists);
        let on_screen = match self.filter {
            Filter::List(id) => Some(id),
            _ => None,
        };
        Draft {
            due: found.due.or_else(|| {
                (found.remind.is_some() || self.filter == Filter::Today).then_some(self.today)
            }),
            list: found
                .list
                .or(on_screen)
                .or_else(|| self.lists.first().map(|l| l.id)),
            title: found.title,
            remind: found.remind,
        }
    }

    /// The overdue tasks on screen, which Move to Today moves.
    pub fn overdue(&self) -> Vec<Task> {
        self.visible()
            .into_iter()
            .map(|(_, t)| t)
            .filter(|t| is_late(t, self.today))
            .collect()
    }

    /// What deleting list `id` asks, or `None` for one with nothing in it.
    pub fn delete_question(&self, id: i64) -> Option<Question> {
        let list = self.list(id)?;
        let count = self.tasks.iter().filter(|t| t.list_id == id).count();
        if count == 0 {
            return None;
        }
        Some(Question {
            heading: fill(&gettext("Delete “{name}”?"), &[("name", &list.name)]),
            body: fill_plural(
                "The {count} task in this list is deleted with it. You can undo this right after.",
                "The {count} tasks in this list are deleted with it. You can undo this right after.",
                count,
                &[("count", &count.to_string())],
            ),
            delete: gettext("Delete"),
        })
    }
}

/// One line of a menu of the open task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<T> {
    pub label: String,
    /// The weekday beside "Next week".
    pub hint: Option<String>,
    pub checked: bool,
    /// What it sets, or `None` for the line that asks for a date or a time.
    pub sets: Option<T>,
}

impl<T: PartialEq> Choice<T> {
    fn of(label: String, value: T, now: &T) -> Choice<T> {
        Choice {
            label,
            hint: None,
            checked: value == *now,
            sets: Some(value),
        }
    }

    fn asks(label: String) -> Choice<T> {
        Choice {
            label,
            hint: None,
            checked: false,
            sets: None,
        }
    }
}

pub fn due_choices(task: &Task, today: NaiveDate) -> Vec<Choice<Option<NaiveDate>>> {
    let next_week = words::after(today, 7);
    let weekday = next_week.format_localized("%A", date_locale()).to_string();
    vec![
        Choice::of(gettext("Today"), Some(today), &task.due),
        Choice::of(
            gettext("Tomorrow"),
            Some(words::after(today, 1)),
            &task.due,
        ),
        Choice {
            hint: Some(weekday),
            ..Choice::of(gettext("Next week"), Some(next_week), &task.due)
        },
        Choice::asks(gettext("Pick a date\u{2026}")),
        Choice::of(gettext("No date"), None, &task.due),
    ]
}

/// Off, four times of the day and the one set by hand, so the menu shows
/// what is set.
pub fn remind_choices(task: &Task) -> Vec<Choice<Option<NaiveTime>>> {
    let mut times: Vec<NaiveTime> = [9, 12, 14, 18]
        .into_iter()
        .filter_map(|h| NaiveTime::from_hms_opt(h, 0, 0))
        .collect();
    if let Some(at) = task.remind
        && !times.contains(&at)
    {
        times.push(at);
        times.sort();
    }
    let mut choices = vec![Choice::of(gettext("Off"), None, &task.remind)];
    choices.extend(
        times
            .into_iter()
            .map(|at| Choice::of(time_text(at), Some(at), &task.remind)),
    );
    choices.push(Choice::asks(gettext("Pick a time\u{2026}")));
    choices
}

pub fn repeat_choices(task: &Task) -> Vec<Choice<Option<Repeat>>> {
    let mut choices: Vec<_> = [
        Repeat::Daily,
        Repeat::Weekly,
        Repeat::Monthly,
        Repeat::Yearly,
    ]
    .into_iter()
    .map(|r| Choice::of(words::repeat_words(r, task.due), Some(r), &task.repeat))
    .collect();
    choices.push(Choice::of(gettext("Never"), None, &task.repeat));
    choices
}

/// The days New Task offers for a message: today, tomorrow, the next Monday
/// and no date, with the day the message names first when it is none of them.
pub fn new_task_days(
    suggested: Option<NaiveDate>,
    today: NaiveDate,
) -> Vec<(String, Option<NaiveDate>)> {
    let monday = (2..=8)
        .map(|days| words::after(today, days))
        .find(|day| day.weekday() == Weekday::Mon)
        .unwrap_or(today);
    let mut days = vec![
        (gettext("Today"), Some(today)),
        (gettext("Tomorrow"), Some(words::after(today, 1))),
        (words::due_words(Some(monday), today), Some(monday)),
        (gettext("No date"), None),
    ];
    if let Some(day) = suggested
        && !days.iter().any(|(_, d)| *d == Some(day))
    {
        days.insert(0, (crate::format::short_date(day, today), Some(day)));
    }
    days
}

/// The strip above a conversation's first message for one open task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip {
    pub id: i64,
    pub title: String,
    pub hue: usize,
    /// "Due Tomorrow · Work".
    pub sub: String,
}

fn strip(task: &Task, list: Option<&List>, today: NaiveDate) -> Strip {
    let due = match task.due {
        Some(_) => fill(
            &gettext("Due {day}"),
            &[("day", &words::due_words(task.due, today))],
        ),
        None => gettext("No date"),
    };
    Strip {
        id: task.id,
        title: task.title.clone(),
        hue: list.map_or(0, |l| hue_of(&l.color)),
        sub: match list {
            Some(l) => format!("{due} \u{b7} {}", l.name),
            None => due,
        },
    }
}

/// The strips over a conversation: one for each of `tasks` still open.
pub fn strips<'a>(tasks: &'a [Task], lists: &[List], today: NaiveDate) -> Vec<(&'a Task, Strip)> {
    tasks
        .iter()
        .filter(|t| !t.is_done())
        .map(|t| {
            let list = lists.iter().find(|l| l.id == t.list_id);
            (t, strip(t, list, today))
        })
        .collect()
}

/// Today's longest free stretch inside the working hours, in words, read
/// from the calendars of `accounts` that show.
pub async fn free_time(
    core: &crate::core::Core,
    accounts: Vec<AccountId>,
    hours: mailrs_domain::calendar::hours::WorkingHours,
    today: NaiveDate,
) -> Option<String> {
    use chrono::{Local, TimeZone, Timelike};
    if !hours.is_working_day(today.weekday()) {
        return None;
    }
    let start = Local
        .from_local_datetime(&today.and_hms_opt(0, 0, 0)?)
        .earliest()?
        .timestamp_millis();
    let end = start + chrono::Duration::hours(24).num_milliseconds();
    let found = core
        .read(move |c| {
            mailrs_store::calendar::occurrences(
                c,
                &accounts,
                start,
                end,
                mailrs_store::calendar::CalendarScope::Shown,
            )
        })
        .await
        .ok()?;
    let minute = |at: EpochMillis| ((at - start) / 60_000).clamp(0, 24 * 60) as u16;
    let busy: Vec<(u16, u16)> = found
        .iter()
        .filter(|o| !o.event.all_day && o.event.busy)
        .map(|o| (minute(o.start), minute(o.end)))
        .collect();
    let now = Local::now();
    let now = (now.hour() * 60 + now.minute()) as u16;
    let (from, to) = words::longest_gap(&busy, now, hours.start_minutes, hours.end_minutes)?;
    let clock = |m: u16| {
        let (hour, minute) = (u32::from(m) / 60, u32::from(m) % 60);
        time_text(NaiveTime::from_hms_opt(hour, minute, 0).unwrap_or_default())
    };
    Some(fill(
        &gettext("free from {from} to {to}"),
        &[("from", &clock(from)), ("to", &clock(to))],
    ))
}
