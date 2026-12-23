mod common;

use chrono::NaiveDate;
use common::{db, meta, store};
use mailrs_domain::Address;
use mailrs_store::tasks::{self, Link, List, Repeat, Step, Task};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn list(conn: &rusqlite::Connection, name: &str) -> i64 {
    tasks::save_list(
        conn,
        &List {
            id: 0,
            name: name.into(),
            color: "#039be5".into(),
            position: 0,
        },
    )
    .unwrap()
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
}

#[test]
fn a_task_keeps_its_steps_in_order() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let work = list(&conn, "Work");
    let mut task = Task::new(work, "Send the budget", 1);
    task.steps = ["Hotel", "Trains", "Total"]
        .iter()
        .map(|t| Step {
            id: 0,
            title: (*t).into(),
            done: *t == "Hotel",
        })
        .collect();
    let id = tasks::save(&conn, &task).unwrap();
    let mut saved = tasks::tasks(&conn).unwrap().pop().unwrap();
    let titles = |t: &Task| t.steps.iter().map(|s| s.title.clone()).collect::<Vec<_>>();
    assert_eq!(
        (saved.id, titles(&saved)),
        (id, ["Hotel", "Trains", "Total"].map(String::from).to_vec())
    );
    assert!(saved.steps[0].done && !saved.steps[1].done);
    // Taking one out and saving again keeps the rest in their order.
    saved.steps.remove(1);
    tasks::save(&conn, &saved).unwrap();
    let again = tasks::tasks(&conn).unwrap().pop().unwrap();
    assert_eq!(titles(&again), ["Hotel", "Total"]);
}

#[test]
fn deleting_a_list_and_undoing_brings_back_every_task() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let (home, work) = (list(&conn, "Home"), list(&conn, "Work"));
    for (at, title) in ["a", "b", "c"].iter().enumerate() {
        let mut task = Task::new(home, title, at as i64);
        task.steps = vec![Step {
            id: 0,
            title: format!("step of {title}"),
            done: false,
        }];
        task.due = Some(day(3));
        tasks::save(&conn, &task).unwrap();
    }
    tasks::save(&conn, &Task::new(work, "elsewhere", 9)).unwrap();
    let before = tasks::tasks(&conn).unwrap();

    let removed = tasks::delete_list(&conn, home).unwrap();
    assert_eq!(removed.tasks.len(), 3);
    assert_eq!(tasks::tasks(&conn).unwrap().len(), 1);
    let steps: i64 = conn
        .query_row("SELECT COUNT(*) FROM task_steps", [], |r| r.get(0))
        .unwrap();
    assert_eq!(steps, 0);

    tasks::restore(&conn, removed).unwrap();
    assert_eq!(tasks::tasks(&conn).unwrap(), before);
    assert_eq!(tasks::lists(&conn).unwrap().len(), 2);
}

#[test]
fn a_task_outlives_the_account_its_message_came_from() {
    let (conn, account) = db();
    store(&conn, &[meta(account, "m1", "t1", 1, &["INBOX"])]);
    let home = list(&conn, "Home");
    let mut task = Task::new(home, "Answer", 1);
    task.link = Some(Link {
        sent_at: Some(5),
        outgoing: false,
        account_id: Some(account),
        thread_id: "t1".into(),
        message_id: "m1".into(),
        from: Address {
            name: Some("Rita Lopes".into()),
            email: "rita@example.org".into(),
        },
        subject: "Budget".into(),
        snippet: "Could you send the numbers?".into(),
    });
    tasks::save(&conn, &task).unwrap();
    assert!(tasks::thread_exists(&conn, account, "t1").unwrap());
    assert_eq!(tasks::for_thread(&conn, account, "t1").unwrap().len(), 1);

    mailrs_store::accounts::delete_account(&conn, account).unwrap();

    let kept = tasks::tasks(&conn).unwrap().pop().expect("the task stays");
    let link = kept.link.expect("and keeps its link");
    assert_eq!(link.account_id, None);
    assert_eq!(
        (link.from.display(), link.subject.as_str()),
        ("Rita Lopes", "Budget")
    );
    assert!(!tasks::thread_exists(&conn, account, "t1").unwrap());
}

#[test]
fn done_tasks_go_after_thirty_days_and_open_ones_never() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let now = 100 * DAY;
    let mut old = Task::new(home, "old done", 0);
    old.done_at = Some(now - 31 * DAY);
    let mut recent = Task::new(home, "recent done", 0);
    recent.done_at = Some(now - 29 * DAY);
    let open = Task::new(home, "open for ever", 0);
    for task in [&old, &recent, &open] {
        tasks::save(&conn, task).unwrap();
    }
    assert_eq!(tasks::prune_done(&conn, now - 30 * DAY).unwrap(), 1);
    let left: Vec<String> = tasks::tasks(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(left, ["recent done", "open for ever"]);
}

#[test]
fn ticking_a_repeating_task_twice_makes_one_next_task() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let mut task = Task::new(home, "Water", 1);
    task.due = Some(day(2));
    task.repeat = Some(Repeat::Weekly);
    let id = tasks::save(&conn, &task).unwrap();

    let first = tasks::tick(&conn, id, 10, Some((day(9), day(2)))).unwrap();
    let second = tasks::tick(&conn, id, 11, Some((day(9), day(2)))).unwrap();
    assert!(first.next.is_some());
    assert_eq!(second.next, None);
    assert_eq!(tasks::tasks(&conn).unwrap().len(), 2);

    // Ticking, undoing and ticking again still leaves one open copy.
    tasks::untick(&conn, id, first.next.as_ref()).unwrap();
    assert_eq!(tasks::tasks(&conn).unwrap().len(), 1);
    let third = tasks::tick(&conn, id, 12, Some((day(9), day(2)))).unwrap();
    assert!(third.next.is_some());
    let open: Vec<_> = tasks::tasks(&conn)
        .unwrap()
        .into_iter()
        .filter(|t| !t.is_done())
        .collect();
    assert_eq!((open.len(), open[0].due), (1, Some(day(9))));
}

#[test]
fn the_calendar_and_the_badge_read_by_day() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    for (title, due) in [
        ("late", Some(day(1))),
        ("today", Some(day(2))),
        ("later", Some(day(9))),
        ("none", None),
    ] {
        let mut task = Task::new(home, title, 1);
        task.due = due;
        tasks::save(&conn, &task).unwrap();
    }
    let titles = |found: Vec<Task>| found.into_iter().map(|t| t.title).collect::<Vec<_>>();
    assert_eq!(
        titles(tasks::between(&conn, day(2), day(8)).unwrap()),
        ["today"]
    );
    assert_eq!(tasks::due_count(&conn, day(2)).unwrap(), 2);
}

#[test]
fn undoing_a_date_keeps_the_day_a_repeat_counts_from_and_the_reminder_shown() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let mut task = Task::new(home, "Rent", 1);
    task.due = Some(day(28));
    task.repeat = Some(tasks::Repeat::Monthly);
    task.repeat_from = Some(day(31));
    task.reminded = Some(day(28));
    let id = tasks::save(&conn, &task).unwrap();
    let before = tasks::tasks(&conn).unwrap().pop().unwrap();
    let mut moved = before.clone();
    moved.due = Some(day(29));
    tasks::set(&conn, id, &tasks::diff(&before, &moved)).unwrap();
    assert_eq!(tasks::tasks(&conn).unwrap()[0].repeat_from, None);
    tasks::set(&conn, id, &tasks::undo(&before, &moved)).unwrap();
    assert_eq!(tasks::tasks(&conn).unwrap().pop().unwrap(), before);
}

#[test]
fn undo_puts_back_only_the_field_a_change_touched() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let mut task = Task::new(home, "Call", 1);
    task.due = Some(day(2));
    let id = tasks::save(&conn, &task).unwrap();
    let before = tasks::tasks(&conn).unwrap().pop().unwrap();
    let mut moved = before.clone();
    moved.due = Some(day(3));
    tasks::set(&conn, id, &tasks::diff(&before, &moved)).unwrap();
    // A note typed after the move, and a tick that lands after it.
    tasks::set(&conn, id, &[tasks::Field::Notes("bring the card".into())]).unwrap();
    tasks::tick(&conn, id, 9, None).unwrap();
    tasks::set(&conn, id, &tasks::diff(&moved, &before)).unwrap();
    let now = tasks::tasks(&conn).unwrap().pop().unwrap();
    assert_eq!(
        (now.due, now.notes.as_str()),
        (Some(day(2)), "bring the card")
    );
    assert!(now.is_done(), "undoing a move must not open a done task");
}

#[test]
fn undoing_a_tick_keeps_a_next_copy_the_person_edited() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let mut task = Task::new(home, "Water", 1);
    task.due = Some(day(2));
    task.repeat = Some(Repeat::Weekly);
    let id = tasks::save(&conn, &task).unwrap();
    let ticked = tasks::tick(&conn, id, 10, Some((day(9), day(2)))).unwrap();
    let copy = ticked.next.clone().unwrap();
    tasks::set(&conn, copy.id, &[tasks::Field::Notes("edited".into())]).unwrap();
    tasks::untick(&conn, id, ticked.next.as_ref()).unwrap();
    assert_eq!(
        tasks::tasks(&conn).unwrap().len(),
        2,
        "the edited copy stays"
    );
}

#[test]
fn a_deleted_id_is_never_given_to_a_new_task() {
    let conn = mailrs_store::open_in_memory().unwrap();
    let home = list(&conn, "Home");
    let old = tasks::save(&conn, &Task::new(home, "old", 1)).unwrap();
    let removed = tasks::delete(&conn, old).unwrap();
    let newer = tasks::save(&conn, &Task::new(home, "newer", 2)).unwrap();
    assert_ne!(old, newer);
    tasks::restore(&conn, removed).unwrap();
    let titles: Vec<String> = tasks::tasks(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(titles.len(), 2);
    assert!(titles.contains(&"newer".to_string()) && titles.contains(&"old".to_string()));
}

#[test]
fn the_list_marks_only_conversations_with_an_open_task() {
    let (conn, account) = db();
    store(
        &conn,
        &[
            meta(account, "m1", "t1", 1, &["INBOX"]),
            meta(account, "m2", "t2", 2, &["INBOX"]),
        ],
    );
    let home = list(&conn, "Home");
    let made = |thread: &str, message: &str, title: &str| {
        let mut task = Task::new(home, title, 1);
        task.link = Some(Link {
            sent_at: None,
            outgoing: false,
            account_id: Some(account),
            thread_id: thread.into(),
            message_id: message.into(),
            from: Address {
                name: None,
                email: "a@example.org".into(),
            },
            subject: "s".into(),
            snippet: String::new(),
        });
        tasks::save(&conn, &task).unwrap()
    };
    let (first, _) = (made("t1", "m1", "one"), made("t2", "m2", "two"));
    tasks::save(&conn, &Task::new(home, "no message", 1)).unwrap();
    let mut open = tasks::open_threads(&conn).unwrap();
    open.sort();
    assert_eq!(
        open,
        vec![(account, "t1".to_string()), (account, "t2".to_string())]
    );
    tasks::tick(&conn, first, 9, None).unwrap();
    assert_eq!(
        tasks::open_threads(&conn).unwrap(),
        vec![(account, "t2".to_string())]
    );
}
