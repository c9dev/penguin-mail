//! Which task reminders are due, and when the app next needs to look: the
//! earliest of the next reminder, the end of a snooze and midnight, when
//! the badge, Today and the calendar move on. The event reminders' timer
//! takes the earlier of this and its own next wake.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate, TimeZone};
use mailrs_domain::EpochMillis;
use mailrs_store::tasks::Task;

/// What to post now and when to look again.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Ids of the tasks whose reminder is due.
    pub post: Vec<i64>,
    /// The next instant something changes.
    pub next: Option<EpochMillis>,
}

/// The reminders due at `now` in `zone`. A task is due when it is open, due
/// today, has a reminder time that has come, and has not posted today, so
/// one missed while the app was closed posts once at the next start. A
/// snoozed task posts when its snooze ends, whatever day it is due.
pub fn plan<Z: TimeZone>(
    tasks: &[Task],
    snoozed: &HashMap<i64, EpochMillis>,
    now: EpochMillis,
    zone: &Z,
) -> Plan {
    let Some(local) = zone.timestamp_millis_opt(now).earliest() else {
        return Plan::default();
    };
    let today = local.date_naive();
    let mut plan = Plan {
        next: at_midnight(today.succ_opt(), zone),
        ..Plan::default()
    };
    let mut wake = |at: EpochMillis| {
        plan.next = Some(plan.next.map_or(at, |next| next.min(at)));
    };
    let mut post = Vec::new();
    for task in tasks.iter().filter(|t| !t.is_done()) {
        let at = match snoozed.get(&task.id) {
            Some(&until) => Some(until),
            None if task.due == Some(today) && task.reminded != Some(today) => task
                .remind
                .and_then(|time| zone.from_local_datetime(&today.and_time(time)).earliest())
                .map(|at| at.timestamp_millis()),
            None => None,
        };
        match at {
            Some(at) if at <= now => post.push(task.id),
            Some(at) => wake(at),
            None => {}
        }
    }
    plan.post = post;
    plan
}

/// The instant `day` starts, or the hour after it where a clock change
/// skips midnight.
fn at_midnight<Z: TimeZone>(day: Option<NaiveDate>, zone: &Z) -> Option<EpochMillis> {
    let start = day?.and_hms_opt(0, 0, 0)?;
    zone.from_local_datetime(&start)
        .earliest()
        .or_else(|| {
            zone.from_local_datetime(&(start + Duration::hours(1)))
                .earliest()
        })
        .map(|at| at.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveTime, Utc};

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn at(d: u32, h: u32, m: u32) -> EpochMillis {
        day(d)
            .and_hms_opt(h, m, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn task(id: i64, due: u32, remind: Option<(u32, u32)>) -> Task {
        let mut task = Task::new(1, "t", 0);
        task.id = id;
        task.due = Some(day(due));
        task.remind = remind.and_then(|(h, m)| NaiveTime::from_hms_opt(h, m, 0));
        task
    }

    #[test]
    fn an_idle_day_wakes_only_at_midnight() {
        let plan = plan(&[], &HashMap::new(), at(21, 10, 0), &Utc);
        assert_eq!(
            plan,
            Plan {
                post: vec![],
                next: Some(at(22, 0, 0))
            }
        );
    }

    #[test]
    fn a_reminder_to_come_sets_the_wake_and_one_that_has_come_posts() {
        let tasks = [task(1, 21, Some((14, 0))), task(2, 21, Some((9, 30)))];
        let plan = plan(&tasks, &HashMap::new(), at(21, 10, 0), &Utc);
        assert_eq!((plan.post, plan.next), (vec![2], Some(at(21, 14, 0))));
    }

    #[test]
    fn a_reminder_that_posted_today_or_belongs_to_another_day_stays_quiet() {
        let mut posted = task(1, 21, Some((9, 0)));
        posted.reminded = Some(day(21));
        let tomorrow = task(2, 22, Some((9, 0)));
        let plan = plan(&[posted, tomorrow], &HashMap::new(), at(21, 10, 0), &Utc);
        assert_eq!((plan.post, plan.next), (vec![], Some(at(22, 0, 0))));
    }

    #[test]
    fn a_snooze_wakes_at_its_end_and_a_done_task_is_never_posted() {
        let mut done = task(2, 21, Some((9, 0)));
        done.done_at = Some(5);
        let snoozed = HashMap::from([(1, at(21, 10, 5)), (2, at(21, 9, 0))]);
        let tasks = [task(1, 21, Some((9, 0))), done];
        let waiting = plan(&tasks, &snoozed, at(21, 10, 0), &Utc);
        assert_eq!((waiting.post, waiting.next), (vec![], Some(at(21, 10, 5))));
        let over = plan(&tasks, &snoozed, at(21, 10, 6), &Utc);
        assert_eq!(over.post, vec![1]);
    }
}
