//! Tasks through `PenguinMail`, against the demo core.

use std::sync::{Arc, Mutex};

use mailrs_ffi::{
    TaskEditData, TaskFilterKind, TasksHandle, TasksLaneData, TasksPageData, TasksSink,
};

use crate::common::{BOTH, Running, demo_lock};

#[derive(Default)]
pub(super) struct Drawn {
    page: Mutex<Option<TasksPageData>>,
    lane: Mutex<Option<TasksLaneData>>,
}

impl TasksSink for Drawn {
    fn page(&self, page: TasksPageData) {
        *self.page.lock().unwrap() = Some(page);
    }

    fn lane(&self, lane: Option<TasksLaneData>) {
        *self.lane.lock().unwrap() = lane;
    }
}

impl Drawn {
    pub(super) fn now(&self) -> TasksPageData {
        self.page.lock().unwrap().clone().expect("a page")
    }

    fn lane_token(&self) -> u64 {
        self.lane.lock().unwrap().as_ref().expect("a lane").token
    }

    fn words(&self) -> String {
        self.lane.lock().unwrap().clone().expect("a lane").words
    }
}

pub(super) fn opened(running: &mut Running) -> (Arc<TasksHandle>, Arc<Drawn>) {
    let drawn = Arc::new(Drawn::default());
    let mail = Arc::clone(&running.mail);
    let tasks = running
        .wait(30, mail.open_tasks(Arc::clone(&drawn) as Arc<dyn TasksSink>))
        .unwrap();
    (tasks, drawn)
}

#[test]
fn the_page_opens_on_today_with_its_rows_lists_and_counts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_tasks, drawn) = opened(&mut running);
        let page = drawn.now();
        assert_eq!(page.filter, TaskFilterKind::Today);
        assert_eq!(page.rows.len(), 5);
        let first = &page.rows[0];
        assert!(first.late && first.heading.as_ref().unwrap().overdue);
        assert_eq!(first.when, "Yesterday");
        assert_eq!(page.views[0].count, 5);
        assert_eq!(page.lists.len(), 5);
        assert!(page.lists.iter().all(|l| l.color.is_some()));
        assert!(page.empty.is_none() && page.takes_entry);
        running.mail.close();
    }
}

#[test]
fn a_typed_task_is_read_made_ticked_and_taken_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (tasks, drawn) = opened(&mut running);
        let text = "Call the bank tomorrow 10:00 #work".to_string();
        let chips = running.wait(30, tasks.chips(text.clone())).unwrap();
        let words: Vec<_> = chips.iter().map(|c| c.text.as_str()).collect();
        assert_eq!((words[0], words[2]), ("Tomorrow", "Work"));
        assert!(running.wait(30, tasks.add(text)).unwrap());
        assert_eq!(drawn.words(), "Added “Call the bank”");
        running
            .wait(30, tasks.show(TaskFilterKind::Upcoming))
            .unwrap();
        let row = |drawn: &Drawn| {
            let rows = drawn.now().rows;
            rows.into_iter().find(|r| r.title == "Call the bank")
        };
        let made = row(&drawn).expect("it waits for tomorrow");
        assert!(!made.can_wait, "it is due tomorrow already");
        running.wait(30, tasks.tick(made.id)).unwrap();
        assert!(row(&drawn).unwrap().leaving);
        running.wait(30, tasks.gone(made.id)).unwrap();
        assert!(row(&drawn).is_none());
        running.wait(30, tasks.undo(drawn.lane_token())).unwrap();
        assert!(!row(&drawn).unwrap().done);
        running.mail.close();
    }
}

#[test]
fn the_open_task_offers_its_menus_and_takes_their_values() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (tasks, drawn) = opened(&mut running);
        let rows = drawn.now().rows;
        let id = rows.iter().find(|r| r.title.starts_with("Send Priya")).unwrap().id;
        running.wait(30, tasks.open(Some(id))).unwrap();
        let pane = drawn.now().open.unwrap();
        assert_eq!(pane.steps.len(), 3);
        assert!(pane.message.is_some());
        assert_eq!(pane.due_choices.iter().filter(|c| c.asks).count(), 1);
        let weekly = pane.repeat_choices[1].value.clone();
        assert_eq!(weekly.as_deref(), Some("weekly"));
        for edit in [
            TaskEditData::Repeat { every: weekly },
            TaskEditData::Remind { at: Some("08:15".into()) },
            TaskEditData::Remind { at: Some("soon".into()) },
            TaskEditData::TickStep { at: 1 },
        ] {
            running.wait(30, tasks.edit(id, edit)).unwrap();
        }
        let pane = drawn.now().open.unwrap();
        assert!(pane.repeat_words.starts_with("Every "));
        assert_eq!(pane.remind.as_deref(), Some("08:15"), "a time nobody can read changes nothing");
        assert!(pane.remind_choices.iter().any(|c| c.checked && c.value == pane.remind));
        assert!(pane.steps[1].done);
        let thread = running.wait(30, tasks.message_of(id)).unwrap();
        assert!(thread.is_some(), "the demo holds the message");
        running.mail.close();
    }
}

#[test]
fn a_list_asks_before_it_takes_its_tasks() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (tasks, drawn) = opened(&mut running);
        let work = drawn.now().lists.into_iter().find(|l| l.label == "Work").unwrap();
        let TaskFilterKind::List { id } = work.filter else {
            panic!("a list")
        };
        let asked = running.wait(30, tasks.delete_list_question(id)).unwrap();
        assert_eq!(asked.unwrap().heading, "Delete “Work”?");
        running.wait(30, tasks.delete_list(id)).unwrap();
        assert_eq!(drawn.now().lists.len(), 4);
        running.wait(30, tasks.undo(drawn.lane_token())).unwrap();
        assert_eq!(drawn.now().lists.len(), 5);
        running.mail.close();
    }
}
