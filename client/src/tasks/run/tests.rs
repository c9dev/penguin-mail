use std::rc::Rc;

use mailrs_domain::Address;
use mailrs_store::tasks::{Link, List};

use super::*;

const TODAY: (i32, u32, u32) = (2026, 12, 2);

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
}

/// A store in memory, on a clock that stands still.
struct Memory(Connection);

impl Port for Memory {
    async fn read<T, F>(&self, query: F) -> anyhow::Result<T>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        Ok(query(&self.0)?)
    }

    async fn write<T, F>(&self, change: F) -> anyhow::Result<T>
    where
        F: FnOnce(&Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        Ok(change(&self.0)?)
    }

    fn now(&self) -> EpochMillis {
        1_796_200_000_000
    }

    fn today(&self) -> NaiveDate {
        NaiveDate::from_ymd_opt(TODAY.0, TODAY.1, TODAY.2).unwrap()
    }

    async fn free_time(&self, _today: NaiveDate) -> Option<String> {
        Some("free from 13:00 to 15:00".into())
    }
}

#[derive(Default)]
struct Drawn {
    titles: RefCell<Vec<String>>,
    lane: RefCell<Option<Lane>>,
    draws: Cell<usize>,
    changes: Cell<usize>,
}

impl Desk for Rc<Drawn> {
    fn page(&self, page: &Page) {
        self.draws.set(self.draws.get() + 1);
        *self.titles.borrow_mut() = page.rows().into_iter().map(|r| r.task.title).collect();
    }

    fn lane(&self, lane: Option<Lane>) {
        *self.lane.borrow_mut() = lane;
    }

    fn changed(&self) {
        self.changes.set(self.changes.get() + 1);
    }
}

type Run = TasksRun<Memory, Rc<Drawn>>;

/// Two lists, one task late, one today that repeats weekly and one later.
async fn run() -> (Run, Rc<Drawn>) {
    let conn = mailrs_store::open_in_memory().unwrap();
    for (name, position) in [("Work", 0), ("Home", 1)] {
        store::save_list(
            &conn,
            &List {
                id: 0,
                name: name.into(),
                color: "#7986cb".into(),
                position,
            },
        )
        .unwrap();
    }
    let lists = store::lists(&conn).unwrap();
    for (title, list, due, repeat) in [
        ("Late", 0, Some(day(1)), None),
        ("Now", 0, Some(day(2)), Some(Repeat::Weekly)),
        ("Soon", 1, Some(day(20)), None),
    ] {
        let mut task = Task::new(lists[list].id, title, 1);
        task.due = due;
        task.repeat = repeat;
        store::save(&conn, &task).unwrap();
    }
    let drawn = Rc::new(Drawn::default());
    let run = TasksRun::new(Memory(conn), Rc::clone(&drawn));
    run.reload().await;
    (run, drawn)
}

fn id_of(run: &Run, title: &str) -> i64 {
    run.with(|p| p.tasks.iter().find(|t| t.title == title).unwrap().id)
}

fn titles(drawn: &Drawn) -> Vec<String> {
    drawn.titles.borrow().clone()
}

fn words(drawn: &Drawn) -> String {
    drawn.lane.borrow().as_ref().unwrap().words.clone()
}

#[tokio::test]
async fn the_page_opens_on_today_with_what_is_late_first() {
    let (run, drawn) = run().await;
    assert_eq!(titles(&drawn), ["Late", "Now"]);
    assert_eq!(run.with(|p| p.due_count()), 2);
    assert!(run.with(|p| p.sub(2, false)).ends_with("free from 13:00 to 15:00"));
}

#[tokio::test]
async fn a_typed_task_lands_on_the_day_and_list_it_names_and_undo_takes_it_out() {
    let (run, drawn) = run().await;
    assert!(!run.add("   ").await, "nothing to make");
    assert!(run.add("Call the bank tomorrow 10:00 #home").await);
    let made = run.with(|p| p.tasks.iter().find(|t| t.title == "Call the bank").cloned());
    let made = made.expect("the task");
    assert_eq!(made.due, Some(day(3)));
    assert_eq!(made.remind, NaiveTime::from_hms_opt(10, 0, 0));
    assert_eq!(run.with(|p| p.list(made.list_id).unwrap().name.clone()), "Home");
    assert_eq!(words(&drawn), "Added “Call the bank”");
    run.undo().await;
    assert!(run.with(|p| p.task(made.id).is_none()));
    assert!(drawn.lane.borrow().is_none());
}

#[tokio::test]
async fn a_ticked_row_stays_until_it_has_faded_and_its_repeat_comes_back() {
    let (run, drawn) = run().await;
    let id = id_of(&run, "Now");
    run.tick(id).await;
    assert_eq!(titles(&drawn), ["Late", "Now"], "the row fades first");
    assert_eq!(words(&drawn), "Done: “Now”");
    run.gone(id);
    assert_eq!(titles(&drawn), ["Late"]);
    let next = run.with(|p| p.tasks.iter().find(|t| !t.is_done() && t.title == "Now").cloned());
    assert_eq!(next.unwrap().due, Some(day(9)), "next week's copy");
    run.undo().await;
    assert_eq!(titles(&drawn), ["Late", "Now"]);
    assert_eq!(run.with(|p| p.tasks.len()), 3, "the copy went with the Undo");
}

#[tokio::test]
async fn an_undo_while_the_row_fades_brings_it_back_whole() {
    let (run, _) = run().await;
    let id = id_of(&run, "Late");
    run.tick(id).await;
    run.undo().await;
    assert!(run.with(|p| p.leaving.is_empty() && !p.task(id).unwrap().is_done()));
}

#[tokio::test]
async fn move_to_today_takes_every_late_task_and_undo_puts_each_back() {
    let (run, drawn) = run().await;
    run.overdue_to_today().await;
    assert_eq!(words(&drawn), "Moved 1 task to today");
    let id = id_of(&run, "Late");
    assert_eq!(run.with(|p| p.task(id).unwrap().due), Some(day(2)));
    run.undo().await;
    assert_eq!(run.with(|p| p.task(id).unwrap().due), Some(day(1)));
}

#[tokio::test]
async fn an_undo_puts_back_only_the_field_it_moved() {
    let (run, _) = run().await;
    let id = id_of(&run, "Late");
    run.move_to(id, None).await;
    let text = Edit::Text {
        title: "Late  letter ".into(),
        notes: "typed since".into(),
    };
    run.edit(id, text).await;
    run.undo().await;
    let task = run.with(|p| p.task(id).unwrap().clone());
    assert_eq!(task.due, Some(day(1)));
    assert_eq!((task.title.as_str(), task.notes.as_str()), ("Late letter", "typed since"));
}

#[tokio::test]
async fn an_empty_name_keeps_the_old_one_and_steps_tick_and_go() {
    let (run, _) = run().await;
    let id = id_of(&run, "Late");
    run.edit(id, Edit::Text { title: "  ".into(), notes: String::new() }).await;
    for step in ["one", " ", "two"] {
        run.edit(id, Edit::AddStep(step.into())).await;
    }
    run.edit(id, Edit::TickStep(1)).await;
    run.edit(id, Edit::RemoveStep(0)).await;
    run.edit(id, Edit::RemoveStep(7)).await;
    let task = run.with(|p| p.task(id).unwrap().clone());
    assert_eq!(task.title, "Late");
    let steps: Vec<_> = task.steps.iter().map(|s| (s.title.as_str(), s.done)).collect();
    assert_eq!(steps, [("two", true)]);
}

#[tokio::test]
async fn a_deleted_list_takes_its_tasks_and_undo_brings_both_back() {
    let (run, drawn) = run().await;
    let work = run.with(|p| p.lists[0].id);
    let asked = run.with(|p| p.delete_question(work)).expect("it holds tasks");
    assert_eq!(asked.heading, "Delete “Work”?");
    assert!(asked.body.starts_with("The 2 tasks in this list"));
    run.show(Filter::List(work));
    run.delete_list(work).await;
    assert_eq!(run.with(|p| (p.filter, p.lists.len(), p.tasks.len())), (Filter::Today, 1, 1));
    assert_eq!(words(&drawn), "Deleted the list “Work”");
    run.undo().await;
    assert_eq!(run.with(|p| (p.lists.len(), p.tasks.len())), (2, 3));
}

#[tokio::test]
async fn a_new_list_opens_and_an_empty_one_goes_without_a_question() {
    let (run, drawn) = run().await;
    run.new_list("  Garden ").await;
    let Filter::List(id) = run.with(|p| p.filter) else {
        panic!("the list is not on screen")
    };
    assert_eq!(run.with(|p| p.title()), "Garden");
    assert!(titles(&drawn).is_empty());
    assert!(run.with(|p| p.delete_question(id)).is_none());
    run.add("Prune the roses").await;
    assert_eq!(titles(&drawn), ["Prune the roses"], "it goes on the list on screen");
}

#[tokio::test]
async fn the_message_of_a_task_is_found_or_said_to_be_gone() {
    let (run, drawn) = run().await;
    let mut task = Task::new(0, "Answer", 1);
    task.link = Some(Link {
        account_id: Some(1),
        thread_id: "t1".into(),
        message_id: "m1".into(),
        from: Address { name: None, email: "a@example.org".into() },
        subject: "Hi".into(),
        snippet: String::new(),
        sent_at: None,
        outgoing: false,
    });
    // The account has to be there for the link to name it.
    run.port
        .0
        .execute_batch("INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');")
        .unwrap();
    run.make(task).await;
    let id = id_of(&run, "Answer");
    assert_eq!(run.message_of(id).await, None);
    assert!(words(&drawn).starts_with("This message is gone."));
}

#[tokio::test]
async fn an_older_lane_running_out_leaves_the_newer_one() {
    let (run, drawn) = run().await;
    run.add("One").await;
    let first = drawn.lane.borrow().as_ref().unwrap().token;
    run.add("Two").await;
    run.lane_done(first);
    assert_eq!(words(&drawn), "Added “Two”");
    let second = drawn.lane.borrow().as_ref().unwrap().token;
    run.lane_done(second);
    assert!(drawn.lane.borrow().is_none());
    run.undo().await;
    assert!(run.with(|p| p.tasks.iter().any(|t| t.title == "Two")), "its Undo went with it");
}

#[tokio::test]
async fn a_closed_page_draws_nothing() {
    let (run, drawn) = run().await;
    let before = drawn.draws.get();
    run.close();
    run.reload().await;
    run.show(Filter::All);
    assert_eq!(drawn.draws.get(), before);
}

#[tokio::test]
async fn a_task_ticked_in_the_pane_during_a_search_opens_again_there() {
    let (run, _) = run().await;
    let id = id_of(&run, "Late");
    run.open(Some(id));
    run.search(Some("soon".into()));
    run.tick(id).await;
    assert!(run.with(|p| p.task(id).unwrap().is_done()));
    // Its row is not on screen, so nothing fades and calls `gone`.
    run.tick(id).await;
    assert!(!run.with(|p| p.task(id).unwrap().is_done()));
    // A row on screen still waits for its fade.
    run.search(None);
    run.tick(id).await;
    run.tick(id).await;
    assert!(run.with(|p| p.task(id).unwrap().is_done()));
}

#[tokio::test]
async fn undo_takes_back_only_the_lane_it_was_pressed_in() {
    let (run, drawn) = run().await;
    let (late, soon) = (id_of(&run, "Late"), id_of(&run, "Soon"));
    run.move_to(late, None).await;
    let pressed = drawn.lane.borrow().as_ref().unwrap().token;
    run.move_to(soon, None).await;
    run.undo_lane(pressed).await;
    let due = |id| run.with(|p| p.task(id).unwrap().due);
    assert_eq!((due(late), due(soon)), (None, None));
    let pressed = drawn.lane.borrow().as_ref().unwrap().token;
    run.undo_lane(pressed).await;
    assert_eq!((due(late), due(soon)), (None, Some(day(20))));
}
