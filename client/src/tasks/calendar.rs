//! A task as the calendar draws it: an all-day occurrence on its due date,
//! so Month and Agenda list it with the day's other all-day items, after
//! them. Day and Week take it out again for their Tasks row.

use chrono::NaiveDate;
use mailrs_domain::calendar::{Event, Occurrence};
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
