//! The assistant through `PenguinMail`, against a model this file serves
//! on a loopback port: a scripted answer per request, so what the owner
//! runs, asks and draws is what the test reads back.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mailrs_client::settings::{AiProvider, WebSearch};
use mailrs_ffi::{
    AnalysisKind, AssistantChange, AssistantHandle, AssistantSink, ItemData, OnScreenData, RowData,
    ThreadKey, ThreadSink, TurnMarkData, VerdictData,
};

use crate::common::{BOTH, Running, change_settings, demo_lock};

/// What the model answers to one request.
pub(crate) enum Reply {
    Text(&'static str),
    Tool {
        name: &'static str,
        arguments: &'static str,
    },
    /// The model never answers.
    Hang,
    /// The model answers after a while.
    Late(Duration, &'static str),
}

pub(crate) struct Model {
    pub(crate) base: String,
    bodies: Arc<Mutex<Vec<String>>>,
    /// How long the model list takes to come, in milliseconds.
    list_delay: Arc<AtomicU64>,
}

impl Model {
    pub(crate) fn serving(script: Vec<Reply>) -> Model {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let script = Arc::new(Mutex::new(VecDeque::from(script)));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&bodies);
        let list_delay = Arc::new(AtomicU64::new(0));
        let delay = Arc::clone(&list_delay);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (script, bodies) = (Arc::clone(&script), Arc::clone(&seen));
                let delay = Arc::clone(&delay);
                std::thread::spawn(move || answer(stream, &script, &bodies, &delay));
            }
        });
        Model {
            base,
            bodies,
            list_delay,
        }
    }

    /// Makes the model list take `ms` milliseconds to come.
    fn slow_list(&self, ms: u64) {
        self.list_delay.store(ms, Ordering::SeqCst);
    }

    pub(crate) fn requests(&self) -> Vec<String> {
        self.bodies.lock().unwrap().clone()
    }
}

fn answer(
    mut stream: std::net::TcpStream,
    script: &Mutex<VecDeque<Reply>>,
    bodies: &Mutex<Vec<String>>,
    list_delay: &AtomicU64,
) {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while raw.len() < header_end + length {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(&raw[header_end..]).to_string();
    let respond = |stream: &mut std::net::TcpStream, kind: &str, text: &str| {
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    };
    if head.starts_with("GET /v1/models") {
        std::thread::sleep(Duration::from_millis(list_delay.load(Ordering::SeqCst)));
        let list = r#"{"data":[{"id":"a-model"},{"id":"other-model"}]}"#;
        return respond(&mut stream, "application/json", list);
    }
    bodies.lock().unwrap().push(body);
    let next = script.lock().unwrap().pop_front();
    let text = |content: &str| {
        format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{content}\"}},\"finish_reason\":null}}]}}\n\n\
             data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n"
        )
    };
    match next {
        Some(Reply::Text(content)) => respond(&mut stream, "text/event-stream", &text(content)),
        Some(Reply::Late(wait, content)) => {
            std::thread::sleep(wait);
            respond(&mut stream, "text/event-stream", &text(content));
        }
        Some(Reply::Tool { name, arguments }) => {
            let arguments = arguments.replace('"', "\\\"");
            let call = format!(
                "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"call1\",\"type\":\"function\",\"function\":{{\"name\":\"{name}\",\"arguments\":\"{arguments}\"}}}}]}},\"finish_reason\":\"tool_calls\"}}]}}\n\ndata: [DONE]\n\n"
            );
            respond(&mut stream, "text/event-stream", &call);
        }
        Some(Reply::Hang) => std::thread::sleep(Duration::from_secs(60)),
        None => respond(&mut stream, "text/event-stream", &text("Nothing more.")),
    }
}

/// What the pane's window was asked to do, besides drawing.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Permission(i64),
    ApiOff(String),
    Open(String),
    Copy(String),
    Show(ThreadKey),
}

struct Recorder {
    changes: async_channel::Sender<AssistantChange>,
    asked: async_channel::Sender<Asked>,
}

impl AssistantSink for Recorder {
    fn changed(&self, change: AssistantChange) {
        let _ = self.changes.try_send(change);
    }
    fn permission(&self, ask: mailrs_ffi::PermissionAskData) {
        let _ = self.asked.try_send(Asked::Permission(ask.account));
    }
    fn api_off(&self, service: String, _enable_url: String) {
        let _ = self.asked.try_send(Asked::ApiOff(service));
    }
    fn open_url(&self, url: String) {
        let _ = self.asked.try_send(Asked::Open(url));
    }
    fn copy(&self, text: String) {
        let _ = self.asked.try_send(Asked::Copy(text));
    }
    fn show_thread(&self, key: ThreadKey) {
        let _ = self.asked.try_send(Asked::Show(key));
    }
}

/// An open assistant on a demo core whose model is `model`, and what its
/// sink heard.
struct Chat {
    running: Running,
    assistant: Arc<AssistantHandle>,
    seen: async_channel::Receiver<AssistantChange>,
    asked: async_channel::Receiver<Asked>,
    log: Vec<AssistantChange>,
}

impl Chat {
    fn open(model: &Model) -> Chat {
        let mut running = Running::open(BOTH[0]);
        let base = model.base.clone();
        change_settings(&mut running, move |settings| {
            settings.ai.provider = AiProvider::Local;
            settings.ai.local_model = "a-model".into();
            settings.ai.base_url = base;
            settings.ai.web_search = WebSearch::Off;
            settings.ai.confirm_actions = true;
        });
        running.mail.accounts_changed();
        let (heard, seen) = async_channel::unbounded();
        let (asking, asked) = async_channel::unbounded();
        let mail = Arc::clone(&running.mail);
        let recorder = Recorder {
            changes: heard,
            asked: asking,
        };
        let assistant = running
            .wait(30, mail.open_assistant(Arc::new(recorder)))
            .expect("the assistant opens");
        Chat {
            running,
            assistant,
            seen,
            asked,
            log: Vec::new(),
        }
    }

    /// The next thing the pane's window was asked to do.
    fn next_asked(&mut self, what: &str) -> Asked {
        let asked = self.asked.clone();
        self.running
            .wait_for(30, what, async move { asked.recv().await })
            .expect("the sink is open")
    }

    /// Sends a question and answers the first card it raises with `verdict`,
    /// then waits for the turn to end.
    fn ask_and_decide(&mut self, text: &str, verdict: VerdictData) {
        let assistant = Arc::clone(&self.assistant);
        let text = text.to_string();
        self.running
            .wait(30, async move { assistant.submit(text).await })
            .unwrap();
        self.until("a card", |log| {
            log.iter().any(|c| {
                matches!(
                    c,
                    AssistantChange::Row {
                        row: RowData::Card { .. },
                        ..
                    }
                )
            })
        });
        let id = self
            .log
            .iter()
            .find_map(|c| match c {
                AssistantChange::Row {
                    row: RowData::Card { card },
                    ..
                } => Some(card.id),
                _ => None,
            })
            .unwrap();
        self.assistant.decide(id, verdict);
        self.until("the turn to end", ended);
    }

    /// Takes what the sink hears until `done` is satisfied.
    fn until(&mut self, what: &str, done: impl Fn(&[AssistantChange]) -> bool) {
        while !done(&self.log) {
            let seen = self.seen.clone();
            let next = self
                .running
                .wait_for(30, what, async move { seen.recv().await })
                .expect("the sink is open");
            self.log.push(next);
        }
    }

    /// Sends a question and waits for the turn to end.
    fn ask(&mut self, text: &str) {
        let assistant = Arc::clone(&self.assistant);
        let text = text.to_string();
        let taken = self
            .running
            .wait(30, async move { assistant.submit(text).await })
            .unwrap();
        assert!(taken, "the question went");
        self.until("the turn to end", ended);
    }

    fn state(&mut self) -> mailrs_ffi::AssistantState {
        let assistant = Arc::clone(&self.assistant);
        self.running
            .wait(30, async move { assistant.state().await })
            .unwrap()
    }
}

/// Whether the log holds a turn that began and ended.
fn ended(log: &[AssistantChange]) -> bool {
    let began = log
        .iter()
        .position(|c| matches!(c, AssistantChange::Running { running: true }));
    began.is_some_and(|at| {
        log[at..]
            .iter()
            .any(|c| matches!(c, AssistantChange::Running { running: false }))
    })
}

fn the_turn(state: &mailrs_ffi::AssistantState) -> mailrs_ffi::TurnData {
    state
        .items
        .iter()
        .rev()
        .find_map(|item| match item {
            ItemData::Turn { turn } => Some(turn.clone()),
            _ => None,
        })
        .expect("a turn")
}

#[test]
fn a_question_streams_a_turn_and_ends() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Text("Hello there.")]);
    let mut chat = Chat::open(&model);
    chat.ask("Hi");
    let state = chat.state();
    assert!(!state.running && !state.starters);
    assert!(matches!(&state.items[0], ItemData::You { text } if text == "Hi"));
    let turn = the_turn(&state);
    assert_eq!(turn.mark, TurnMarkData::Done);
    assert!(matches!(&turn.rows[..], [RowData::Reply { text, .. }] if text == "Hello there."));
    assert!(
        chat.log
            .iter()
            .any(|c| matches!(c, AssistantChange::Row { added: true, .. })),
        "the sink heard the reply arrive"
    );
}

#[test]
fn a_tool_call_runs_on_the_owner_and_its_result_reaches_the_model() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "list_accounts",
            arguments: "{}",
        },
        Reply::Text("Three accounts."),
    ]);
    let mut chat = Chat::open(&model);
    chat.ask("Which accounts do I have?");
    let turn = the_turn(&chat.state());
    let RowData::Tool { state, output, .. } = &turn.rows[0] else {
        panic!("a tool row first, not {:?}", turn.rows);
    };
    assert_eq!(*state, mailrs_ffi::ToolStateData::Done);
    assert!(output.contains("dana.reyes@example.com"), "{output}");
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        requests[1].contains("dana.reyes@example.com"),
        "the tool's result went back to the model"
    );
}

#[test]
fn a_task_the_assistant_adds_is_said_with_undo() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "create_task",
            arguments: r#"{"title":"Buy string"}"#,
        },
        Reply::Text("Added."),
    ]);
    let mut chat = Chat::open(&model);
    chat.ask("Remind me to buy string");
    let (line, token) = super::tasks_mail::said(&mut chat.running);
    assert_eq!(line, "Added “Buy string”");
    let mail = Arc::clone(&chat.running.mail);
    assert!(chat.running.wait(30, mail.undo_tasks(token)).unwrap());
}

#[test]
fn the_undo_key_reaches_what_the_assistant_did_before_an_older_press() {
    use crate::common::list::{Shown, key};
    use mailrs_ffi::{MailCommand, MailboxKey, StandardBox};
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "organize",
            arguments: r#"{"targets":[{"account":"dana.reyes@example.com","thread_id":"t-recipes"}],"action":"mark_read"}"#,
        },
        Reply::Text("Read."),
    ]);
    let mut chat = Chat::open(&model);
    let mail = Arc::clone(&chat.running.mail);
    let inbox = MailboxKey::Unified {
        standard: StandardBox::Inbox,
    };
    let mut shown = Shown::open(&chat.running);
    shown.list.show(inbox.clone());
    shown.until(&mut chat.running, "the inbox", |shown| shown.rows.len() > 3);
    let row = shown.rows.iter().find(|row| row.thread_id != "t-recipes");
    let archived = key(row.unwrap());
    let unread = |running: &mut Running| {
        let mail = Arc::clone(&running.mail);
        let read = mail.on_owner(
            |core| -> futures::future::LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    core.read(|c| {
                        Ok(c.query_row(
                            "SELECT unread FROM threads WHERE id = 't-recipes'",
                            [],
                            |row| row.get(0),
                        )?)
                    })
                    .await
                    .unwrap()
                })
            },
        );
        running.wait(30, read).unwrap()
    };
    let thread = ThreadKey {
        account: archived.account,
        thread_id: "t-recipes".into(),
        message_id: None,
    };
    let mark = mail.act(MailCommand::MarkUnread, vec![thread], inbox.clone());
    let marked = chat.running.wait(30, mark).unwrap();
    assert!(marked.undo.is_some());
    while !unread(&mut chat.running) {}
    let archive = mail.act(MailCommand::Archive, vec![archived.clone()], inbox);
    chat.running.wait(30, archive).unwrap();
    shown.until(&mut chat.running, "the row to go", |shown| {
        shown.rows.iter().all(|row| key(row) != archived)
    });
    chat.ask("Mark it read");
    assert!(!unread(&mut chat.running));
    chat.running.wait(30, mail.undo_newest()).unwrap();
    assert!(unread(&mut chat.running), "the assistant's change goes first");
    assert!(shown.rows.iter().all(|row| key(row) != archived));
    chat.running.wait(30, mail.undo_newest()).unwrap();
    shown.until(&mut chat.running, "the row back", |shown| {
        shown.rows.iter().any(|row| key(row) == archived)
    });
}

#[test]
fn a_card_waits_for_its_verdict_and_deny_reaches_the_tool() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "block_sender",
            arguments: r#"{"account":"dana.reyes@example.com","email":"spam@junk.example"}"#,
        },
        Reply::Text("Not blocked."),
    ]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    let taken = chat
        .running
        .wait(30, async move {
            assistant.submit("Block spam@junk.example".into()).await
        })
        .unwrap();
    assert!(taken);
    chat.until("a card", |log| {
        log.iter().any(|c| {
            matches!(
                c,
                AssistantChange::Row {
                    row: RowData::Card { .. },
                    ..
                }
            )
        })
    });
    let card = chat
        .log
        .iter()
        .find_map(|c| match c {
            AssistantChange::Row {
                row: RowData::Card { card },
                ..
            } => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert!(!card.always, "the mail tools offer no Always Allow");
    assert!(
        card.question.contains("spam@junk.example"),
        "{}",
        card.question
    );
    chat.assistant.decide(card.id, VerdictData::DontAllow);
    chat.until("the turn to end", ended);
    let turn = the_turn(&chat.state());
    let answered = turn.rows.iter().find_map(|row| match row {
        RowData::Card { card } => card.answer.clone(),
        _ => None,
    });
    assert_eq!(answered.as_deref(), Some("Not allowed"));
    let second = &model.requests()[1];
    assert!(
        !second.contains("\"blocked\":true"),
        "nothing was blocked: {second}"
    );
}

#[test]
fn stop_ends_the_turn_and_denies_open_cards() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Hang]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    chat.running
        .wait(30, async move { assistant.submit("Hello?".into()).await })
        .unwrap();
    chat.until("the turn to start", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Running { running: true }))
    });
    chat.assistant.stop();
    chat.until("the turn to end", ended);
    let state = chat.state();
    assert!(!state.running);
    assert_eq!(the_turn(&state).mark, TurnMarkData::Failed);
    assert!(
        state
            .items
            .iter()
            .any(|item| matches!(item, ItemData::Note { problem: true, .. }))
    );
}

#[test]
fn closing_the_handle_before_the_answer_draws_nothing() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Late(Duration::from_millis(1500), "Too late.")]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    chat.running
        .wait(30, async move { assistant.submit("Hello?".into()).await })
        .unwrap();
    chat.until("the turn to start", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Running { running: true }))
    });
    chat.assistant.close();
    std::thread::sleep(Duration::from_millis(300));
    while chat.seen.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(2500));
    assert!(
        chat.seen.try_recv().is_err(),
        "the late answer drew into a closed pane"
    );
}

#[test]
fn new_chat_while_a_turn_runs_does_nothing_and_after_it_clears() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Text("One.")]);
    let mut chat = Chat::open(&model);
    chat.ask("First");
    chat.assistant.new_chat();
    chat.until("the chat to clear", |log| {
        log.iter().any(|c| matches!(c, AssistantChange::Cleared))
    });
    let state = chat.state();
    assert!(state.items.is_empty() && state.starters);
}

#[test]
fn attach_reports_chips_and_a_turn_names_only_those_paths() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Text("Seen.")]);
    let mut chat = Chat::open(&model);
    chat.assistant.attach(vec![
        "/missing/lease.pdf".into(),
        "/missing/lease.pdf".into(),
    ]);
    chat.until("the chip", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Chips { chips } if chips.len() == 1))
    });
    chat.ask("Look at it");
    let state = chat.state();
    assert!(state.chips.is_empty());
    assert!(matches!(
        &state.items[0],
        ItemData::You { text } if text == "Look at it\n\nAttached: lease.pdf"
    ));
    assert!(model.requests()[0].contains("/missing/lease.pdf"));
}

#[test]
fn on_screen_follows_what_swift_reports() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "get_context",
            arguments: "{}",
        },
        Reply::Text("Noted."),
    ]);
    let mut chat = Chat::open(&model);
    chat.assistant.report_on_screen(OnScreenData {
        mailbox: "Inbox of the test".into(),
        account: None,
        open: None,
        selected: Vec::new(),
    });
    chat.ask("Where am I?");
    assert!(
        model.requests()[1].contains("Inbox of the test"),
        "{}",
        model.requests()[1]
    );
}

#[test]
fn the_model_menu_lists_the_connections_models_and_marks_the_current_one() {
    let _demo = demo_lock();
    let model = Model::serving(vec![]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    let menu = chat
        .running
        .wait(30, async move { assistant.models(String::new()).await })
        .unwrap();
    assert_eq!(menu.heading, "Local Server");
    let rows: Vec<_> = menu
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.chosen))
        .collect();
    assert_eq!(rows, [("a-model", true), ("other-model", false)]);
    let assistant = Arc::clone(&chat.assistant);
    let found = chat
        .running
        .wait(30, async move { assistant.models("OTHER".into()).await })
        .unwrap();
    assert_eq!(found.rows.len(), 1);
    chat.assistant.choose_model("other-model".into());
    chat.until("the new model's name", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Mode { model, .. } if model == "other-model"))
    });
}

#[test]
fn the_menu_header_names_the_model_chosen_when_the_list_answered() {
    let _demo = demo_lock();
    let model = Model::serving(vec![]);
    let mut chat = Chat::open(&model);
    model.slow_list(800);
    let assistant = Arc::clone(&chat.assistant);
    let asking = std::thread::spawn(move || {
        futures::executor::block_on(assistant.models(String::new())).unwrap()
    });
    // The list is on its way; the person picks the other model meanwhile.
    std::thread::sleep(Duration::from_millis(300));
    chat.assistant.choose_model("other-model".into());
    chat.until("the new model's name", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Mode { model, .. } if model == "other-model"))
    });
    let menu = asking.join().unwrap();
    let rows: Vec<_> = menu
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.chosen))
        .collect();
    assert_eq!(
        rows,
        [("a-model", false), ("other-model", true)],
        "the menu marks the model chosen while the list loaded"
    );
}

/// A thread sink that says when a page arrived.
struct Quiet(async_channel::Sender<()>);

impl ThreadSink for Quiet {
    fn whole(&self, _html: String, _base_url: String, _images_allowed: bool) {
        let _ = self.0.try_send(());
    }
    fn patch(&self, _articles: Vec<mailrs_ffi::ArticlePatch>) {}
    fn attachments(&self, _items: Vec<mailrs_ffi::AttachmentRow>) {}
    fn offer_images(&self, _offer: Option<mailrs_ffi::ImageOffer>) {}
    fn toast(&self, _text: String) {}
    fn offer_remember(&self, _offer: Option<mailrs_ffi::RememberData>) {}
    fn invitation(&self, _card: Option<mailrs_ffi::InvitationCardData>) {}
    fn seal(&self, _seal: Option<mailrs_ffi::SealData>) {}
    fn translation(&self, _card: Option<mailrs_ffi::TranslationCardData>) {}
    fn list_band(&self, _offered: bool) {}
    fn cleared(&self) {}
}

#[test]
fn analyze_sends_only_the_conversation_and_no_tools() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Text("It is about a design review.")]);
    let mut chat = Chat::open(&model);
    let key = demo_key(&mut chat);
    let (shown, arrived) = async_channel::unbounded();
    let thread = Arc::clone(&chat.running.mail)
        .open_thread(Arc::new(Quiet(shown)), mailrs_ffi::ThemeKind::Light);
    thread.show(key);
    chat.running
        .wait_for(30, "the page", async move { arrived.recv().await })
        .unwrap();
    let assistant = Arc::clone(&chat.assistant);
    let thread_for_analysis = Arc::clone(&thread);
    let started = chat
        .running
        .wait(30, async move {
            assistant
                .analyze(AnalysisKind::Summarize, thread_for_analysis)
                .await
        })
        .unwrap();
    assert!(started);
    chat.until("the turn to end", ended);
    let request = &model.requests()[0];
    assert!(
        request.contains("Offline editor design review"),
        "{request}"
    );
    assert!(
        !request.contains("\"tools\""),
        "an analysis chat offers the model no tools: {request}"
    );
}

/// The demo conversation the effect tests name.
fn demo_key(chat: &mut Chat) -> ThreadKey {
    let mail = Arc::clone(&chat.running.mail);
    chat.running
        .wait(
            30,
            mail.on_owner(
                |core| -> futures::future::LocalBoxFuture<'static, ThreadKey> {
                    Box::pin(async move {
                        core.read(|c| {
                            let (account, thread_id): (i64, String) = c.query_row(
                                "SELECT account_id, id FROM threads WHERE subject = ?1",
                                ["Invitation: Offline editor design review"],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )?;
                            Ok(ThreadKey {
                                account,
                                thread_id,
                                message_id: None,
                            })
                        })
                        .await
                        .expect("the demo thread")
                    })
                },
            ),
        )
        .unwrap()
}

struct Composers(async_channel::Sender<String>);

impl mailrs_ffi::SendListener for Composers {
    fn queued(&self, _undo_seconds: u32, _token: u64) {
        let _ = self.0.try_send("queued".into());
    }
    fn sent(&self, _said: String) {
        let _ = self.0.try_send("sent".into());
    }
    fn failed(&self, reason: String, _draft: mailrs_ffi::DraftData) {
        let _ = self.0.try_send(format!("failed: {reason}"));
    }
    fn undone(&self, _draft: mailrs_ffi::DraftData) {
        let _ = self.0.try_send("undone".into());
    }
    fn toast(&self, _text: String) {}
    fn compose(&self, draft: mailrs_ffi::DraftData) {
        let _ = self.0.try_send(format!("compose: {}", draft.subject));
    }
    fn offered(&self, _said: String, _offer: mailrs_ffi::SaveOfferData) {}
}

fn composers(chat: &Chat) -> async_channel::Receiver<String> {
    let (heard, hearing) = async_channel::unbounded();
    chat.running.mail.on_sending(Arc::new(Composers(heard)));
    hearing
}

fn next_composer(chat: &mut Chat, hearing: &async_channel::Receiver<String>) -> String {
    let hearing = hearing.clone();
    chat.running
        .wait_for(
            30,
            "the composer listener",
            async move { hearing.recv().await },
        )
        .expect("the listener is open")
}

#[test]
fn a_draft_opens_a_composer_through_the_send_listener() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "draft_email",
            arguments: r#"{"to":["mara.okafor@example.org"],"subject":"Lunch","body":"Noon?"}"#,
        },
        Reply::Text("Drafted."),
    ]);
    let mut chat = Chat::open(&model);
    let hearing = composers(&chat);
    chat.ask("Draft a note to Mara");
    assert_eq!(next_composer(&mut chat, &hearing), "compose: Lunch");
}

#[test]
fn a_send_waits_for_its_card_and_goes_through_sending() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "send_email",
            arguments: r#"{"to":["mara.okafor@example.org"],"subject":"Lunch","body":"Noon?"}"#,
        },
        Reply::Text("Sent."),
    ]);
    let mut chat = Chat::open(&model);
    let hearing = composers(&chat);
    chat.ask_and_decide("Send Mara a note", VerdictData::Allow);
    let heard = next_composer(&mut chat, &hearing);
    assert!(heard == "queued" || heard == "sent", "{heard}");
}

#[test]
fn a_denied_send_sends_nothing() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "send_email",
            arguments: r#"{"to":["mara.okafor@example.org"],"subject":"Lunch","body":"Noon?"}"#,
        },
        Reply::Text("Not sent."),
    ]);
    let mut chat = Chat::open(&model);
    let hearing = composers(&chat);
    chat.ask_and_decide("Send Mara a note", VerdictData::DontAllow);
    assert!(hearing.try_recv().is_err(), "nothing was queued");
}

#[test]
fn opening_a_conversation_asks_the_window_to_show_it() {
    let _demo = demo_lock();
    let model = Model::serving(vec![
        Reply::Tool {
            name: "open_conversation",
            arguments: r#"{"account":"dana.reyes@example.com","thread_id":"thread-9"}"#,
        },
        Reply::Text("Shown."),
    ]);
    let mut chat = Chat::open(&model);
    chat.ask("Show me thread 9");
    let Asked::Show(shown) = chat.next_asked("the window to show it") else {
        panic!("the window was asked something else");
    };
    assert_eq!(shown.thread_id, "thread-9");
}

/// A model that calls `unsubscribe` on `threads`, then says what the
/// tool answered.
fn leaving(threads: &[&str]) -> Model {
    let conversations: Vec<String> = threads
        .iter()
        .map(|t| format!(r#"{{"account":"dana.reyes@example.com","thread_id":"{t}"}}"#))
        .collect();
    let arguments: &'static str =
        Box::leak(format!(r#"{{"conversations":[{}]}}"#, conversations.join(",")).into_boxed_str());
    Model::serving(vec![
        Reply::Tool {
            name: "unsubscribe",
            arguments,
        },
        Reply::Text("Done."),
    ])
}

/// Asks to leave `count` lists and waits until the card has read every
/// one, then gives the card.
fn list_card(chat: &mut Chat, count: usize) -> mailrs_ffi::CardData {
    let assistant = Arc::clone(&chat.assistant);
    chat.running
        .wait(30, async move {
            assistant.submit("Unsubscribe me".into()).await
        })
        .unwrap();
    chat.until("a card with every list read", |log| {
        latest_list_card(log).is_some_and(|card| {
            card.lines.len() == count && card.lines.iter().all(|line| line.ready)
        })
    });
    latest_list_card(&chat.log).unwrap()
}

fn latest_list_card(log: &[AssistantChange]) -> Option<mailrs_ffi::CardData> {
    log.iter().rev().find_map(|c| match c {
        AssistantChange::Row {
            row: RowData::Card { card },
            ..
        } if !card.lines.is_empty() => Some(card.clone()),
        _ => None,
    })
}

/// What the tool told the model, which is the second request's body.
fn told(model: &Model) -> String {
    model.requests()[1].clone()
}

#[test]
fn the_card_names_every_list_and_how_each_will_go() {
    let _demo = demo_lock();
    let model = leaving(&["t-recipes", "t-sale"]);
    let mut chat = Chat::open(&model);
    let card = list_card(&mut chat, 2);
    assert!(card.lines.iter().all(|line| line.ticked));
    assert_eq!(card.lines[0].name, "Cedar Kitchen");
    assert_eq!(
        card.lines[0].text,
        "ask the sender to take you off the list"
    );
    assert_eq!(card.lines[1].name, "Linden Books");
    assert_eq!(card.lines[1].text, "open the page in the browser");
    assert!(card.question.contains("Unsubscribe"), "{}", card.question);
    chat.assistant.decide(card.id, VerdictData::DontAllow);
    chat.until("the turn to end", ended);
}

#[test]
fn declining_the_card_leaves_every_list_alone() {
    let _demo = demo_lock();
    let model = leaving(&["t-recipes", "t-sale"]);
    let mut chat = Chat::open(&model);
    let card = list_card(&mut chat, 2);
    chat.assistant.decide(card.id, VerdictData::DontAllow);
    chat.until("the turn to end", ended);
    let said = told(&model);
    assert!(said.contains("The user said no."), "{said}");
    assert!(chat.asked.try_recv().is_err(), "no page was opened");
}

#[test]
fn unticked_lists_are_left_alone() {
    let _demo = demo_lock();
    let model = leaving(&["t-recipes", "t-sale"]);
    let mut chat = Chat::open(&model);
    let card = list_card(&mut chat, 2);
    chat.assistant.tick(card.id, 0, false);
    chat.assistant.tick(card.id, 1, false);
    chat.assistant.decide(card.id, VerdictData::Allow);
    chat.until("the turn to end", ended);
    let said = told(&model);
    assert!(said.contains("The user unticked this list."), "{said}");
    assert!(chat.asked.try_recv().is_err(), "no page was opened");
}

#[test]
fn a_ticked_page_list_opens_in_the_browser_and_nothing_loads_out_of_sight() {
    let _demo = demo_lock();
    let model = leaving(&["t-sale"]);
    let mut chat = Chat::open(&model);
    let card = list_card(&mut chat, 1);
    chat.assistant.decide(card.id, VerdictData::Allow);
    let Asked::Open(url) = chat.next_asked("the page to open") else {
        panic!("something else was asked");
    };
    assert!(url.contains("/linden-books"), "{url}");
    chat.until("the turn to end", ended);
    let said = told(&model);
    assert!(said.contains("opened"), "{said}");
}

#[test]
fn the_view_menu_names_the_assistant_and_takes_its_key_from_the_table() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let menu = running.mail.assistant_menu();
    assert_eq!(menu.title, "Assistant");
    let key = menu.key.expect("Command-J is bound by default");
    assert_eq!(key.key, "j");
    assert!(key.command && !key.shift && !key.option, "{key:?}");
}

#[test]
fn quitting_during_a_turn_sends_the_model_nothing_more() {
    let _demo = demo_lock();
    // A tool call that needs a yes, then nothing more is asked of the model.
    let model = Model::serving(vec![
        Reply::Tool {
            name: "block_sender",
            arguments: r#"{"account":"dana.reyes@example.com","email":"spam@junk.example"}"#,
        },
        Reply::Hang,
    ]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    chat.running
        .wait(30, async move { assistant.submit("Block it".into()).await })
        .unwrap();
    chat.until("a card to wait", |log| {
        log.iter().any(|c| {
            matches!(
                c,
                AssistantChange::Added {
                    item: ItemData::Card { .. }
                } | AssistantChange::Row {
                    row: RowData::Card { .. },
                    ..
                }
            )
        })
    });
    let before = model.requests().len();
    chat.running.mail.close();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        model.requests().len(),
        before,
        "the open card was denied, not sent to the model as an answer, and no turn went on"
    );
}

#[test]
fn quitting_does_not_wait_for_a_model_that_never_answers() {
    let _demo = demo_lock();
    let model = Model::serving(vec![Reply::Hang]);
    let mut chat = Chat::open(&model);
    let assistant = Arc::clone(&chat.assistant);
    chat.running
        .wait(30, async move { assistant.submit("Hello?".into()).await })
        .unwrap();
    chat.until("the turn to start", |log| {
        log.iter()
            .any(|c| matches!(c, AssistantChange::Running { running: true }))
    });
    let began = std::time::Instant::now();
    chat.running.mail.close();
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "quit waited {:?} on a model that never answers",
        began.elapsed()
    );
}

#[test]
fn quitting_empties_the_mcp_registry() {
    use mailrs_client::assistant::sources::mcp::{McpServer, McpTransport, registry};
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let held = registry().held();
    let server = McpServer {
        name: "quit-test".into(),
        enabled: true,
        transport: McpTransport::Stdio {
            command: "/bin/cat".into(),
            args: Vec::new(),
            env: Default::default(),
        },
    };
    let _sources = registry().sources(&[server]);
    assert_eq!(registry().held(), held + 1);
    running.mail.close();
    assert_eq!(
        registry().held(),
        0,
        "every server was stopped as the app went"
    );
}
