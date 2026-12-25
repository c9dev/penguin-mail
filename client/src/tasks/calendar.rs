//! A task as the calendar draws it: an all-day occurrence on its due date,
//! so Month and Agenda list it with the day's other all-day items, after
//! them. Day and Week take it out again for their Tasks row.

use chrono::NaiveDate;
use mailrs_domain::calendar::{Event, Occurrence};
use mailrs_domain::translate::fill_plural;
use mailrs_store::tasks::{List, Task};

/// The calendar id every task occurrence carries. No account owns it.
pub const CALENDAR: &str = "tasks";

const DAY: i64 = 86_400_000;

/// `task` as an occurrence on its due date, in its list's color. `None`
/// for a task with no date, or one that is done.
pub fn occurrence(task: &Task, color: &str) -> Option<Occurrence> {
    let due = task.due.filter(|_| !task.is_done())?;
    // An all-day event spans UTC midnight to the next. One millisecond
    // into the day sorts the task after the day's own all-day events.
    let midnight = due.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
    let event = Event {
        calendar: CALENDAR.into(),
        id: format!("task-{}", task.id),
        uid: format!("task-{}@penguin-mail", task.id),
        start: midnight + 1,
        end: midnight + DAY,
        zone: "UTC".into(),
        all_day: true,
        title: task.title.clone(),
        color: Some(color.to_string()),
        ..Event::default()
    };
    Some(Occurrence {
        account_id: 0,
        event: event.into(),
        start: midnight + 1,
        end: midnight + DAY,
    })
}

/// The open tasks due from `first` to `last`, both included, as
/// occurrences. A task's color is its list's.
pub fn occurrences(
    tasks: &[Task],
    lists: &[List],
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<Occurrence> {
    tasks
        .iter()
        .filter(|t| t.due.is_some_and(|d| d >= first && d <= last))
        .filter_map(|task| {
            let color = lists
                .iter()
                .find(|l| l.id == task.list_id)
                .map_or("", |l| l.color.as_str());
            occurrence(task, color)
        })
        .collect()
}

/// The task an occurrence stands for, if it is one.
pub fn task_of(o: &Occurrence) -> Option<i64> {
    if o.event.calendar != CALENDAR {
        return None;
    }
    o.event.id.strip_prefix("task-")?.parse().ok()
}

/// The most tasks a day of the Tasks row lists before "N more" takes the
/// rest.
const MOST: usize = 4;

/// A task in the Tasks row: a ring that ticks and a name that opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub title: String,
    /// Its list's place in the palette.
    pub hue: usize,
}

/// One day of the Tasks row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaneDay {
    pub shown: Vec<Item>,
    /// What "N more" lists.
    pub rest: Vec<Item>,
}

/// `o` as the Tasks row and the rings draw it, if it is a task.
pub fn item_of(o: &Occurrence) -> Option<Item> {
    Some(Item {
        id: task_of(o)?,
        title: o.event.title.clone(),
        hue: super::page::hue_of(o.event.color.as_deref().unwrap_or("")),
    })
}

/// The Tasks row of Day and Week, one entry for each of `days`, or nothing
/// while none of them has a task. Four fit a day; a fifth turns the last
/// two into "N more".
pub fn lane(days: &[NaiveDate], found: &[Occurrence]) -> Vec<LaneDay> {
    let on = |o: &Occurrence| {
        // An all-day item falls on its UTC date.
        chrono::DateTime::from_timestamp_millis(o.start).map(|d| d.date_naive())
    };
    let row: Vec<LaneDay> = days
        .iter()
        .map(|day| {
            let mut shown: Vec<Item> = found
                .iter()
                .filter(|o| on(o) == Some(*day))
                .filter_map(item_of)
                .collect();
            let rest = match shown.len() > MOST {
                true => shown.split_off(MOST - 1),
                false => Vec::new(),
            };
            LaneDay { shown, rest }
        })
        .collect();
    match row.iter().all(|day| day.shown.is_empty()) {
        true => Vec::new(),
        false => row,
    }
}

/// "2 more", under a day's tasks.
pub fn more_words(count: usize) -> String {
    fill_plural(
        "{count} more",
        "{count} more",
        count,
        &[("count", &count.to_string())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn task(id: i64, due: Option<NaiveDate>) -> Task {
        let mut task = Task::new(1, "Pay the bill", 0);
        task.id = id;
        task.due = due;
        task
    }

    #[test]
    fn an_open_dated_task_is_an_all_day_item_after_the_days_events() {
        let o = occurrence(&task(7, Some(day(3))), "#039be5").unwrap();
        let midnight = day(3)
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        assert!(o.event.all_day);
        assert_eq!((o.start, o.end), (midnight + 1, midnight + DAY));
        assert_eq!(task_of(&o), Some(7));
        assert_eq!(o.event.color.as_deref(), Some("#039be5"));
    }

    #[test]
    fn a_task_with_no_date_or_already_done_is_not_drawn() {
        assert!(occurrence(&task(1, None), "").is_none());
        let mut done = task(2, Some(day(3)));
        done.done_at = Some(5);
        assert!(occurrence(&done, "").is_none());
    }

    #[test]
    fn a_day_lists_four_tasks_and_a_fifth_folds_the_last_two() {
        let on = |d, many: i64| (0..many).map(move |i| task(i64::from(d) * 10 + i, Some(day(d))));
        let tasks: Vec<Task> = on(3, 4).chain(on(4, 5)).collect();
        let found = occurrences(&tasks, &[], day(1), day(9));
        let row = lane(&[day(2), day(3), day(4)], &found);
        let counts: Vec<_> = row.iter().map(|d| (d.shown.len(), d.rest.len())).collect();
        assert_eq!(counts, [(0, 0), (4, 0), (3, 2)]);
        assert_eq!(row[2].rest[0].id, 43);
        assert_eq!(more_words(2), "2 more");
    }

    #[test]
    fn the_row_is_empty_while_no_day_on_screen_has_a_task() {
        let found = occurrences(&[task(1, Some(day(9)))], &[], day(1), day(9));
        assert!(lane(&[day(2), day(3)], &found).is_empty());
    }

    #[test]
    fn only_the_days_asked_for_are_read() {
        let tasks = [
            task(1, Some(day(2))),
            task(2, Some(day(5))),
            task(3, Some(day(9))),
        ];
        let found = occurrences(&tasks, &[], day(3), day(8));
        assert_eq!(
            found.iter().filter_map(task_of).collect::<Vec<_>>(),
            vec![2]
        );
    }
}
