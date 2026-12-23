//! The task tools, and running rules over mail already stored.

use chrono::{Days, Local};
use mailrs_store::tasks;
use serde_json::{Value, json};

use super::super::fake::{Harness, ME, NOW, labelled, meta};
use super::harness;

/// Takes back the last change a tool told the window about, as its Undo
/// button does.
async fn undo_last(h: &Harness) {
    let (_, undo) = h.asked().tasks_changed.last().cloned().expect("a change");
    h.db.write(move |c| undo.into_iter().try_for_each(|step| step.run(c)))
        .await
        .expect("the undo runs");
}

async fn listed(h: &Harness, input: Value) -> Vec<Value> {
    h.ok("list_tasks", input).await["tasks"]
        .as_array()
        .expect("rows")
        .clone()
}

#[tokio::test]
async fn a_task_is_added_listed_and_taken_back() {
    let h = harness().await;
    let made = h
        .ok(
            "create_task",
            json!({
                "title": "Buy string",
                "list": "Kites",
                "due": "2030-05-17",
                "remind": "09:30",
                "repeat": "monthly",
                "notes": "The red one",
                "steps": [{"title": "Measure"}, {"title": "Pay", "done": true}],
            }),
        )
        .await;
    let id = made["created"]["id"].clone();
    assert_eq!(
        made["created"],
        json!({
            "id": id,
            "title": "Buy string",
            "list": "Kites",
            "due": "2030-05-17",
            "remind": "09:30",
            "repeat": "monthly",
            "done": false,
            "notes": "The red one",
            "steps": [{"title": "Measure", "done": false}, {"title": "Pay", "done": true}],
        })
    );
    assert!(h.asked().questions.is_empty());
    assert_eq!(h.asked().tasks_changed[0].0, "Added “Buy string”");

    // The same list again, whatever its case, and the day narrows the rows.
    h.ok("create_task", json!({"title": "Fly", "list": "kites"}))
        .await;
    let all = h.ok("list_tasks", json!({})).await;
    assert_eq!(all["lists"], json!(["Kites"]));
    assert_eq!(all["total"], 2);
    assert_eq!(all["tasks"][0]["title"], "Buy string", "a day comes first");
    assert_eq!(listed(&h, json!({"due_by": "2030-05-17"})).await.len(), 1);
    assert!(listed(&h, json!({"due_by": "2030-05-16"})).await.is_empty());
    assert!(h.run("list_tasks", json!({"list": "Boats"})).await.is_err());

    undo_last(&h).await;
    assert_eq!(listed(&h, json!({})).await.len(), 1);
}

#[tokio::test]
async fn a_task_from_a_message_links_to_it_and_borrows_its_subject() {
    let h = harness().await;
    let read = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "t1"}),
        )
        .await;
    let message = read["messages"][0].clone();
    let made = h
        .ok(
            "create_task",
            json!({
                "message": {"account": ME, "message_id": message["message_id"]},
                "done_on_reply": true,
            }),
        )
        .await;
    let task = &made["created"];
    assert_eq!(task["message"]["thread_id"], "t1");
    assert_eq!(task["message"]["account"], ME);
    assert_eq!(task["done_on_reply"], true);
    assert!(!task["title"].as_str().unwrap().is_empty());

    for (input, problem) in [
        (json!({}), "`title` is missing"),
        (
            json!({"title": "x", "done_on_reply": true}),
            "made from a message",
        ),
        (json!({"title": "x", "remind": "09:00"}), "needs a due day"),
        (json!({"title": "x", "due": "tomorrow"}), "YYYY-MM-DD"),
        (
            json!({"message": {"account": ME, "message_id": "nope"}}),
            "not on this computer",
        ),
    ] {
        let refused = h.run("create_task", input.clone()).await;
        assert!(
            refused.as_ref().is_err_and(|e| e.contains(problem)),
            "{input}: {refused:?}"
        );
    }
    assert_eq!(listed(&h, json!({})).await.len(), 1);
}

#[tokio::test]
async fn a_task_changes_only_what_is_given_and_ticks_with_its_next_copy() {
    let h = harness().await;
    let today = Local::now().date_naive();
    let made = h
        .ok(
            "create_task",
            json!({"title": "Water", "due": today.to_string(), "repeat": "daily", "notes": "Slowly"}),
        )
        .await;
    let id = made["created"]["id"].clone();
    let before = h.db.read(tasks::tasks).await.unwrap();

    let changed = h
        .ok(
            "update_task",
            json!({"id": id, "title": "Water the fern", "done": true}),
        )
        .await;
    assert_eq!(changed["changed"]["title"], "Water the fern");
    assert_eq!(changed["changed"]["notes"], "Slowly");
    assert_eq!(changed["changed"]["done"], true);
    let next = &changed["next"];
    assert_eq!(next["title"], "Water the fern");
    assert_eq!(next["due"], (today + Days::new(1)).to_string());
    assert_eq!(listed(&h, json!({"status": "done"})).await.len(), 1);
    assert_eq!(h.asked().tasks_changed[1].0, "Done: “Water the fern”");
    undo_last(&h).await;
    assert_eq!(h.db.read(tasks::tasks).await.unwrap(), before);

    // Clearing, and a call that changes nothing.
    let cleared = h
        .ok(
            "update_task",
            json!({"id": id, "due": "none", "repeat": "none", "notes": ""}),
        )
        .await;
    assert_eq!(cleared["changed"]["due"], Value::Null);
    assert_eq!(cleared["changed"]["repeat"], Value::Null);
    assert!(cleared["changed"].get("notes").is_none());
    let told = h.asked().tasks_changed.len();
    assert!(
        h.ok("update_task", json!({"id": id, "due": "none"}))
            .await
            .get("unchanged")
            .is_some()
    );
    assert_eq!(h.asked().tasks_changed.len(), told);

    // Opened again, and that taken back.
    h.ok("update_task", json!({"id": id, "done": true})).await;
    let done = h.db.read(tasks::tasks).await.unwrap();
    h.ok("update_task", json!({"id": id, "done": false})).await;
    assert_eq!(listed(&h, json!({})).await.len(), 1);
    undo_last(&h).await;
    assert_eq!(h.db.read(tasks::tasks).await.unwrap(), done);
    assert!(h.run("update_task", json!({"id": 999})).await.is_err());
}

#[tokio::test]
async fn deleting_a_task_asks_first_and_can_be_taken_back() {
    let h = harness().await;
    let id = h.ok("create_task", json!({"title": "Buy string"})).await["created"]["id"].clone();
    h.effects.asked.borrow_mut().approves = false;
    assert!(h.run("delete_task", json!({"id": id})).await.is_err());
    assert_eq!(listed(&h, json!({})).await.len(), 1);
    h.effects.asked.borrow_mut().approves = true;
    h.ok("delete_task", json!({"id": id})).await;
    assert_eq!(
        h.asked().questions.last().map(String::as_str),
        Some("Delete the task “Buy string”?")
    );
    assert!(listed(&h, json!({"status": "all"})).await.is_empty());
    undo_last(&h).await;
    assert_eq!(listed(&h, json!({})).await.len(), 1);
}

#[tokio::test]
async fn rules_run_on_stored_mail_after_a_question_that_counts_it() {
    let h = Harness::with(vec![
        labelled(
            meta("m1", "t1", "ann@example.com", "Kites", NOW),
            &["INBOX"],
        ),
        labelled(
            meta("m2", "t2", "ann@example.com", "Boats", NOW - 1000),
            &["INBOX"],
        ),
        labelled(
            meta("m3", "t3", "bo@example.com", "Trains", NOW - 2000),
            &["INBOX"],
        ),
    ])
    .await;
    let made = h
        .ok(
            "create_rule",
            json!({"account": ME, "from": "ann@example.com", "star": true}),
        )
        .await;
    let rule = made["created"].clone();
    let asked = h.asked().questions.len();

    let preview = h
        .ok("run_rules", json!({"account": ME, "preview": true}))
        .await;
    assert_eq!(preview["would_change"], 2);
    assert_eq!(preview["rules"], json!([{"id": rule, "messages": 2}]));
    assert_eq!(h.asked().questions.len(), asked, "a preview asks nothing");

    h.effects.asked.borrow_mut().approves = false;
    assert!(h.run("run_rules", json!({"account": ME})).await.is_err());
    let flagged = json!({"mailbox": "flagged"});
    assert_eq!(h.ok("list_mail", flagged.clone()).await["count"], 0);

    h.effects.asked.borrow_mut().approves = true;
    let ran = h
        .ok("run_rules", json!({"account": ME, "rules": [rule]}))
        .await;
    assert_eq!(ran["changed"], 2);
    let question = h.asked().questions.last().cloned().unwrap();
    assert!(
        question.starts_with(&format!("Run rules on Inbox in {ME}? 2 messages change:")),
        "{question}"
    );
    assert_eq!(h.ok("list_mail", flagged.clone()).await["count"], 2);
    for _ in 0..ran["undo_steps"].as_u64().unwrap() {
        h.ok("undo", json!({})).await;
    }
    assert_eq!(h.ok("list_mail", flagged).await["count"], 0);
    assert!(
        h.run("run_rules", json!({"account": ME, "rules": ["nope"]}))
            .await
            .is_err()
    );
}
