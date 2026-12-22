//! When a repeating task comes back.

use chrono::{Days, Months, NaiveDate};
use mailrs_store::tasks::Repeat;

/// The first date after both `due` and `today` that the repeat lands on.
/// A monthly task keeps the day it started on and falls on the last day
/// of a shorter month, so the 31st goes to the 28th, then back to the 31st.
pub fn next(due: NaiveDate, repeat: Repeat, today: NaiveDate) -> NaiveDate {
    let after = due.max(today);
    (1u32..)
        .map(|k| step(due, repeat, k))
        .find(|date| date.is_none_or(|d| d > after))
        .flatten()
        .unwrap_or(NaiveDate::MAX)
}

/// The next copy of a repeating task ticked on `today`: its due date and
/// the day the repeat counts from. The repeat keeps the day it started
/// from, so a task on the 31st comes back on the 31st after a short month.
pub fn next_copy(
    task: &mailrs_store::tasks::Task,
    today: NaiveDate,
) -> Option<(NaiveDate, NaiveDate)> {
    let repeat = task.repeat?;
    let from = task.repeat_from.or(task.due).unwrap_or(today);
    let after = task.due.unwrap_or(today).max(today);
    Some((next(from, repeat, after), from))
}

fn step(due: NaiveDate, repeat: Repeat, k: u32) -> Option<NaiveDate> {
    match repeat {
        Repeat::Daily => due.checked_add_days(Days::new(u64::from(k))),
        Repeat::Weekly => due.checked_add_days(Days::new(7 * u64::from(k))),
        Repeat::Monthly => due.checked_add_months(Months::new(k)),
        Repeat::Yearly => due.checked_add_months(Months::new(12 * k)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn a_monthly_task_on_the_31st_lands_on_the_last_day_of_a_short_month() {
        let due = day(2026, 1, 31);
        let feb = next(due, Repeat::Monthly, due);
        assert_eq!(feb, day(2026, 2, 28));
        // The next one is counted from the first due date, not from the 28th.
        let mar = next(due, Repeat::Monthly, day(2026, 2, 28));
        assert_eq!(mar, day(2026, 3, 31));
    }

    #[test]
    fn a_monthly_task_keeps_its_day_through_a_short_month_when_ticked_through_the_store() {
        let conn = mailrs_store::open_in_memory().unwrap();
        let list = mailrs_store::tasks::save_list(
            &conn,
            &mailrs_store::tasks::List {
                id: 0,
                name: "A".into(),
                color: "#000000".into(),
                position: 0,
            },
        )
        .unwrap();
        let mut task = mailrs_store::tasks::Task::new(list, "Rent", 1);
        task.due = Some(day(2026, 1, 31));
        task.repeat = Some(Repeat::Monthly);
        let mut id = mailrs_store::tasks::save(&conn, &task).unwrap();
        let mut seen = Vec::new();
        for _ in 0..3 {
            let open = mailrs_store::tasks::tasks(&conn)
                .unwrap()
                .into_iter()
                .find(|t| t.id == id)
                .unwrap();
            let today = open.due.unwrap();
            let ticked = mailrs_store::tasks::tick(&conn, id, 5, next_copy(&open, today)).unwrap();
            let copy = ticked.next.unwrap();
            seen.push(copy.due.unwrap());
            id = copy.id;
        }
        assert_eq!(seen, [day(2026, 2, 28), day(2026, 3, 31), day(2026, 4, 30)]);
    }

    #[test]
    fn a_late_repeating_task_moves_past_today() {
        // Due Monday 2 November, ticked on Wednesday 2 December.
        let due = day(2026, 11, 2);
        let today = day(2026, 12, 2);
        assert_eq!(next(due, Repeat::Weekly, today), day(2026, 12, 7));
        assert_eq!(next(due, Repeat::Daily, today), day(2026, 12, 3));
        assert_eq!(next(due, Repeat::Monthly, today), day(2027, 1, 2));
        assert_eq!(next(due, Repeat::Yearly, today), day(2027, 11, 2));
    }

    #[test]
    fn an_early_tick_lands_after_the_due_date() {
        let due = day(2026, 12, 9);
        assert_eq!(
            next(due, Repeat::Weekly, day(2026, 12, 2)),
            day(2026, 12, 16)
        );
    }

    #[test]
    fn the_29th_of_february_repeats_on_the_28th() {
        let due = day(2028, 2, 29);
        assert_eq!(next(due, Repeat::Yearly, due), day(2029, 2, 28));
    }
}
