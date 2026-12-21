//! The headings of a list of open tasks.

use chrono::{Datelike, Days, NaiveDate};
use mailrs_store::tasks::Task;

/// Where a task sits relative to today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Overdue,
    Today,
    Tomorrow,
    /// After tomorrow, to the end of the week the calendar shows.
    ThisWeek,
    Later,
    NoDate,
}

/// The group of a task due `due` on `today`.
pub fn group_of(due: Option<NaiveDate>, today: NaiveDate) -> Group {
    let Some(due) = due else {
        return Group::NoDate;
    };
    let tomorrow = today.checked_add_days(Days::new(1)).unwrap_or(today);
    if due < today {
        Group::Overdue
    } else if due == today {
        Group::Today
    } else if due == tomorrow {
        Group::Tomorrow
    } else if due <= end_of_week(today) {
        Group::ThisWeek
    } else {
        Group::Later
    }
}

/// The last day of the week `today` is in, by the week start the calendar uses.
fn end_of_week(today: NaiveDate) -> NaiveDate {
    let start = crate::locale_time::week_start_weekday().num_days_from_monday();
    let into = (today.weekday().num_days_from_monday() + 7 - start) % 7;
    today
        .checked_add_days(Days::new(u64::from(6 - into)))
        .unwrap_or(today)
}

/// The open tasks in groups, in the order the headings show, the earlier
/// dates first within a group and the ones made first within a date.
/// A group with no tasks is left out. Done tasks are the caller's to
/// filter out.
pub fn groups(tasks: &[Task], today: NaiveDate) -> Vec<(Group, Vec<Task>)> {
    use Group::*;
    [Overdue, Today, Tomorrow, ThisWeek, Later, NoDate]
        .into_iter()
        .filter_map(|group| {
            let mut found: Vec<Task> = tasks
                .iter()
                .filter(|t| group_of(t.due, today) == group)
                .cloned()
                .collect();
            found.sort_by_key(|t| (t.due, t.created_at, t.id));
            (!found.is_empty()).then_some((group, found))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Weekday;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn task(id: i64, due: Option<NaiveDate>) -> Task {
        let mut task = Task::new(1, &format!("t{id}"), id);
        task.id = id;
        task.due = due;
        task
    }

    #[test]
    fn tasks_fall_into_the_groups_the_headings_name() {
        crate::locale_time::set_first_weekday_for_test(Weekday::Mon);
        // Wednesday 2 December: the week ends on Sunday the 6th.
        let today = day(2);
        let tasks = [
            task(1, Some(day(1))),
            task(2, Some(day(2))),
            task(3, Some(day(3))),
            task(4, Some(day(5))),
            task(5, Some(day(7))),
            task(6, None),
        ];
        let kinds: Vec<Group> = groups(&tasks, today).into_iter().map(|(g, _)| g).collect();
        assert_eq!(
            kinds,
            [
                Group::Overdue,
                Group::Today,
                Group::Tomorrow,
                Group::ThisWeek,
                Group::Later,
                Group::NoDate
            ]
        );
    }

    #[test]
    fn an_empty_group_leaves_no_heading_and_dates_sort_within_a_group() {
        crate::locale_time::set_first_weekday_for_test(Weekday::Mon);
        let tasks = [task(1, Some(day(6))), task(2, Some(day(4)))];
        let found = groups(&tasks, day(2));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.iter().map(|t| t.id).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn a_sunday_week_start_moves_the_end_of_the_week() {
        crate::locale_time::set_first_weekday_for_test(Weekday::Sun);
        // The week of Wednesday the 2nd ends on Saturday the 5th.
        assert_eq!(group_of(Some(day(5)), day(2)), Group::ThisWeek);
        assert_eq!(group_of(Some(day(6)), day(2)), Group::Later);
    }
}
