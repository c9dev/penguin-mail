//! Calls from an outside MCP client: the same tools, run without asking.

use mailrs_store::address_book;
use serde_json::json;

use super::super::fake::ME;
use super::harness;

#[test]
fn no_outside_tool_says_that_someone_approves_or_names_a_tool_it_lacks() {
    let (requests, _kept) = async_channel::unbounded();
    let specs =
        crate::assistant::external::host(requests, std::sync::Arc::new(true.into())).specs();
    assert_eq!(specs.len(), crate::assistant::external::TOOLS.len());
    for spec in specs {
        let text = &spec.description;
        assert!(!text.contains("approve"), "{}: {text}", spec.name);
        assert!(!text.contains("undo takes"), "{}: {text}", spec.name);
    }
}

#[tokio::test]
async fn turning_tasks_off_takes_its_tools_from_a_client_that_listed_them() {
    let (requests, _kept) = async_channel::unbounded();
    let on = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let host = crate::assistant::external::host(requests, on.clone());
    let lists = |name: &str| host.specs().iter().any(|spec| spec.name == name);
    assert!(lists("create_task"));
    on.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(!lists("create_task") && lists("create_event"));

    let h = harness().await;
    h.desk.0.borrow_mut().settings.tasks_enabled = false;
    let refused = h.run("create_task", json!({"title": "Pay the bill"})).await;
    assert_eq!(refused, Err("There is no tool called create_task.".into()));
}

#[tokio::test]
async fn an_outside_call_sends_without_asking_even_when_asking_is_on() {
    let mut h = harness().await;
    h.effects.asked.borrow_mut().approves = false;
    h.tools.external = true;

    let sent = h
        .ok(
            "send_email",
            json!({"to": ["ann@example.com"], "subject": "Kites", "body": "Saturday?"}),
        )
        .await;

    assert_eq!(sent["sent"], true);
    assert!(h.asked().questions.is_empty(), "nobody was asked");
    assert_eq!(h.asked().sent.len(), 1);
}

#[tokio::test]
async fn an_outside_call_cannot_attach_a_file_from_this_computer() {
    let mut h = harness().await;
    h.tools.external = true;
    let file = h.desk.0.borrow().downloads.join("note.txt");
    std::fs::write(&file, "hello").expect("a file");

    let refused = h
        .run(
            "send_email",
            json!({"to": ["ann@example.com"], "subject": "Note", "body": "Here.",
                   "attachments": [{"path": file.display().to_string()}]}),
        )
        .await;

    assert!(refused.is_err_and(|e| e.contains("cannot be attached")));
    assert!(h.asked().sent.is_empty());
}

#[tokio::test]
async fn list_accounts_names_the_accounts_and_nothing_on_screen() {
    let h = harness().await;
    let answer = h.ok("list_accounts", json!({})).await;
    assert_eq!(answer["accounts"][0]["email"], ME);
    assert!(answer.get("open_conversation").is_none());
}

#[tokio::test]
async fn delete_contact_asks_and_then_removes_the_contact_everywhere() {
    let h = harness().await;
    h.desk.0.borrow_mut().settings.contact_accounts = vec![ME.into()];
    h.ok(
        "create_contact",
        json!({"name": "Priya Shah", "emails": ["priya@fernwood.example"]}),
    )
    .await;

    let gone = h
        .ok(
            "delete_contact",
            json!({"contact": "PRIYA@fernwood.example"}),
        )
        .await;

    assert_eq!(gone, json!({"deleted": "Priya Shah"}));
    assert_eq!(
        h.asked().questions[1],
        format!("Delete Priya Shah from the contacts of {ME}?")
    );
    assert!(h.gmail.with(|s| s.contacts.is_empty()));
    assert!(
        h.db.read(address_book::list)
            .await
            .expect("the book")
            .is_empty()
    );
    assert!(
        h.run("delete_contact", json!({"contact": "nobody@example.com"}))
            .await
            .is_err()
    );
}
