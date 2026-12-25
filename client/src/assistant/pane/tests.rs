use std::path::PathBuf;
use std::rc::Rc;

use mailrs_ai::AgentEvent;
use serde_json::json;

use super::fake::FakeScreen;
use super::*;
use crate::assistant::AnalysisContext;
use crate::settings::{AiProvider, WebSearch};

fn settings() -> Settings {
    let mut settings = Settings::default();
    settings.ai.provider = AiProvider::Local;
    settings.ai.local_model = "a-model".into();
    settings.ai.base_url = "http://localhost:1/v1".into();
    settings.ai.web_search = WebSearch::Off;
    settings
}

fn pane() -> (
    Pane,
    Rc<FakeScreen>,
    async_channel::Receiver<ApprovalRequest>,
) {
    let screen = Rc::new(FakeScreen::default());
    let (requests, _) = async_channel::unbounded();
    let (pane, approvals) = Pane::new(Rc::clone(&screen) as Rc<dyn Screen>, requests);
    (pane, screen, approvals)
}

fn asked(pane: &mut Pane) -> Started {
    pane.ask("Hello".into(), &settings()).expect("it asks")
}

fn tool(id: &str, name: &str) -> AgentEvent {
    AgentEvent::ToolStarted {
        id: id.into(),
        name: name.into(),
        input: json!({"mailbox": "inbox"}),
    }
}

fn finished(id: &str, name: &str, ok: bool) -> AgentEvent {
    AgentEvent::ToolFinished {
        id: id.into(),
        name: name.into(),
        ok,
        preview: String::new(),
        output: "Two messages".into(),
    }
}

fn the_turn(pane: &Pane) -> TurnItem {
    pane.snapshot()
        .items
        .into_iter()
        .rev()
        .find_map(|item| match item {
            Item::Turn(turn) => Some(turn),
            _ => None,
        })
        .expect("a turn")
}

fn notes(pane: &Pane) -> Vec<(String, bool)> {
    pane.snapshot()
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::Note { text, problem } => Some((text, problem)),
            _ => None,
        })
        .collect()
}

fn card_request(question: &str, key: &str) -> (ApprovalRequest, async_channel::Receiver<Verdict>) {
    let (reply, answer) = async_channel::bounded(1);
    (
        ApprovalRequest {
            question: question.into(),
            key: key.into(),
            reply,
        },
        answer,
    )
}

#[test]
fn a_question_while_a_turn_runs_stays_unsent() {
    let (mut pane, _, _) = pane();
    let _running = asked(&mut pane);
    let before = pane.snapshot().items.len();
    assert!(matches!(
        pane.submit("Another one", &settings()),
        Submit::Keep
    ));
    assert_eq!(pane.snapshot().items.len(), before);
}

#[test]
fn a_blank_question_stays_in_the_box() {
    let (mut pane, _, _) = pane();
    assert!(matches!(pane.submit(" \n ", &settings()), Submit::Keep));
    assert!(pane.snapshot().items.is_empty());
}

#[test]
fn a_sent_question_shows_you_then_a_turn_and_hides_the_suggestions() {
    let (mut pane, screen, _) = pane();
    let Submit::Taken(Some(started)) = pane.submit("  Archive it \n", &settings()) else {
        panic!("a started turn");
    };
    let snapshot = pane.snapshot();
    assert!(matches!(&snapshot.items[0], Item::You(text) if text == "Archive it"));
    assert!(matches!(&snapshot.items[1], Item::Turn(turn) if turn.id == started.turn));
    assert!(snapshot.running);
    assert!(!snapshot.starters);
    assert!(
        screen
            .changes
            .borrow()
            .iter()
            .any(|c| matches!(c, Change::Running(true)))
    );
}

#[test]
fn stop_denies_every_open_card_and_sends_stop() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    let (request, answer) = card_request("Send it?", "mail/send");
    pane.card(request);
    assert!(pane.stop(), "the stop reached the turn");
    assert_eq!(answer.try_recv().unwrap(), Verdict::Deny);
    let card = match &the_turn(&pane).rows[0] {
        Row::Card(card) => card.clone(),
        other => panic!("a card, not {other:?}"),
    };
    assert_eq!(card.answer.as_deref(), Some("Not allowed"));
    drop(started);
}

#[test]
fn a_turn_ending_with_an_open_card_denies_it() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    let (request, answer) = card_request("Send it?", "mail/send");
    pane.card(request);
    pane.answered(started.turn, Ok(String::new()));
    assert_eq!(answer.try_recv().unwrap(), Verdict::Deny);
}

#[test]
fn a_reply_not_streamed_is_added_from_the_answer() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.answered(started.turn, Ok("All done.".into()));
    let turn = the_turn(&pane);
    assert!(matches!(&turn.rows[..], [Row::Reply { text, .. }] if text == "All done."));
    assert_eq!(turn.mark, TurnMark::Done);
    assert!(!pane.snapshot().running);
}

#[test]
fn a_streamed_reply_is_not_added_twice() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, AgentEvent::Text("All done.".into()));
    pane.answered(started.turn, Ok("All done.".into()));
    assert_eq!(the_turn(&pane).rows.len(), 1);
}

#[test]
fn the_reply_row_carries_markdown_blocks() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, AgentEvent::Text("**Two** mails".into()));
    let Row::Reply { blocks, .. } = &the_turn(&pane).rows[0] else {
        panic!("a reply");
    };
    assert!(
        matches!(&blocks[0], crate::assistant::markdown::Block::Paragraph(spans) if spans[0].bold)
    );
}

#[test]
fn a_failed_tool_marks_the_turn_failed() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, tool("c1", "list_mail"));
    pane.event(started.turn, finished("c1", "list_mail", false));
    pane.answered(started.turn, Ok("Could not.".into()));
    assert_eq!(the_turn(&pane).mark, TurnMark::Failed);
}

#[test]
fn an_error_after_the_turn_is_a_note() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.answered(started.turn, Err("The server said no.".into()));
    assert_eq!(the_turn(&pane).mark, TurnMark::Failed);
    assert_eq!(notes(&pane), [("The server said no.".to_string(), true)]);
    assert!(!pane.snapshot().running);
}

#[test]
fn new_chat_while_running_does_nothing() {
    let (mut pane, _, _) = pane();
    let _started = asked(&mut pane);
    pane.reset();
    assert_eq!(pane.snapshot().items.len(), 2);
    assert!(pane.snapshot().running);
}

#[test]
fn new_chat_clears_the_transcript_and_the_files_and_brings_the_suggestions_back() {
    let (mut pane, screen, _) = pane();
    pane.attach(vec![PathBuf::from("/missing/lease.pdf")]);
    let started = asked(&mut pane);
    pane.answered(started.turn, Ok("Hi".into()));
    pane.reset();
    let snapshot = pane.snapshot();
    assert!(snapshot.items.is_empty());
    assert!(snapshot.starters);
    assert!(snapshot.chips.is_empty());
    assert!(
        screen
            .changes
            .borrow()
            .iter()
            .any(|c| matches!(c, Change::Cleared))
    );
}

fn context(truncated: bool) -> AnalysisContext {
    AnalysisContext {
        text: "{\"messages\":[]}".into(),
        truncated,
    }
}

#[test]
fn analyze_resets_and_notes_what_was_left_out() {
    let (mut pane, _, _) = pane();
    let first = asked(&mut pane);
    pane.answered(first.turn, Ok("Hi".into()));
    let started = pane
        .analyze(
            &settings(),
            crate::assistant::Analysis::Summarize,
            context(true),
        )
        .expect("it starts");
    let items = pane.snapshot().items;
    assert!(
        matches!(&items[0], Item::Note { text, problem: false } if text == &words::truncated_note())
    );
    assert!(matches!(&items[1], Item::Note { text, .. } if text == &words::tools_off_note()));
    assert!(matches!(&items[2], Item::You(text) if text == "Summarize this conversation"));
    assert!(started.turn > first.turn);
}

#[test]
fn analyze_with_tools_allowed_says_nothing_about_tools() {
    let (mut pane, _, _) = pane();
    let mut settings = settings();
    settings.ai.analysis_tools = true;
    pane.analyze(
        &settings,
        crate::assistant::Analysis::Explain,
        context(false),
    )
    .expect("it starts");
    assert!(notes(&pane).is_empty());
}

#[test]
fn analyze_while_a_turn_runs_does_nothing() {
    let (mut pane, _, _) = pane();
    let _started = asked(&mut pane);
    assert!(
        pane.analyze(
            &settings(),
            crate::assistant::Analysis::Summarize,
            context(false)
        )
        .is_none()
    );
}

#[test]
fn no_model_shows_setup() {
    let (mut pane, screen, _) = pane();
    let mut settings = settings();
    settings.ai.provider = AiProvider::Off;
    pane.refresh(&settings);
    assert!(pane.snapshot().setup);
    assert!(matches!(
        screen.changes.borrow().last(),
        Some(Change::Mode { setup: true, .. })
    ));
    pane.refresh(&self::settings());
    let snapshot = pane.snapshot();
    assert!(!snapshot.setup);
    assert_eq!(snapshot.model, "a-model");
}

#[test]
fn a_model_error_before_the_turn_is_a_note_and_shows_setup() {
    let (mut pane, _, _) = pane();
    let mut settings = settings();
    settings.ai.provider = AiProvider::Off;
    assert!(matches!(
        pane.submit("Hello", &settings),
        Submit::Taken(None)
    ));
    assert_eq!(notes(&pane).len(), 1);
    assert!(notes(&pane)[0].1, "it is a problem");
    assert!(pane.snapshot().setup);
    assert!(!pane.snapshot().running);
}

#[test]
fn a_known_model_name_replaces_the_id_in_the_title() {
    let (mut pane, _, _) = pane();
    pane.known_model(AiProvider::Local, "a-model".into(), "A Model".into());
    pane.refresh(&settings());
    assert_eq!(pane.snapshot().model, "A Model");
}

#[test]
fn always_allow_reports_its_key() {
    let (mut pane, screen, _) = pane();
    let _started = asked(&mut pane);
    let (request, answer) = card_request("Run it?", "mcp:files/read_file");
    pane.card(request);
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    assert!(card.always);
    pane.decide(card.id, Verdict::Always);
    assert_eq!(*screen.allowed.borrow(), ["mcp:files/read_file"]);
    assert_eq!(answer.try_recv().unwrap(), Verdict::Always);
    let Row::Card(card) = &the_turn(&pane).rows[0] else {
        panic!("a card");
    };
    assert_eq!(card.answer.as_deref(), Some("Always allowed"));
}

#[test]
fn allow_once_reports_no_key() {
    let (mut pane, screen, _) = pane();
    let _started = asked(&mut pane);
    let (request, _answer) = card_request("Run it?", "k");
    pane.card(request);
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    pane.decide(card.id, Verdict::Once);
    assert!(screen.allowed.borrow().is_empty());
}

#[test]
fn a_confirmation_has_no_always_allow() {
    let (mut pane, _, _) = pane();
    let _started = asked(&mut pane);
    let answer = pane.confirm("Send this message?".into());
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    assert!(!card.always);
    pane.decide(card.id, Verdict::Once);
    assert_eq!(answer.try_recv().unwrap(), Verdict::Once);
}

#[test]
fn a_card_answered_twice_is_answered_once() {
    let (mut pane, screen, _) = pane();
    let _started = asked(&mut pane);
    let (request, answer) = card_request("Run it?", "k");
    pane.card(request);
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    pane.decide(card.id, Verdict::Deny);
    pane.decide(card.id, Verdict::Always);
    assert_eq!(answer.try_recv().unwrap(), Verdict::Deny);
    assert!(answer.try_recv().is_err());
    assert!(screen.allowed.borrow().is_empty());
}

#[test]
fn an_event_from_an_older_turn_is_dropped() {
    let (mut pane, _, _) = pane();
    let first = asked(&mut pane);
    pane.answered(first.turn, Ok("One".into()));
    let second = asked(&mut pane);
    pane.event(first.turn, AgentEvent::Text("late".into()));
    pane.answered(first.turn, Err("late".into()));
    assert!(pane.snapshot().running, "the newer turn still runs");
    assert!(the_turn(&pane).rows.is_empty());
    assert!(notes(&pane).is_empty());
    drop(second);
}

#[test]
fn closing_denies_cards_and_silences_the_screen() {
    let (mut pane, screen, _) = pane();
    let started = asked(&mut pane);
    let (request, answer) = card_request("Run it?", "k");
    pane.card(request);
    pane.close();
    assert_eq!(answer.try_recv().unwrap(), Verdict::Deny);
    let heard = screen.changes.borrow().len();
    pane.event(started.turn, AgentEvent::Text("late".into()));
    pane.answered(started.turn, Ok("late".into()));
    pane.attach(vec![PathBuf::from("/a")]);
    assert_eq!(
        screen.changes.borrow().len(),
        heard,
        "nothing drawn after close"
    );
    assert!(pane.ask("More".into(), &settings()).is_none());
}

#[test]
fn the_status_line_follows_the_phase() {
    let (mut pane, screen, _) = pane();
    let started = asked(&mut pane);
    let status = |screen: &FakeScreen| {
        screen.changes.borrow().iter().rev().find_map(|c| match c {
            Change::Turn { status, .. } => Some(status.clone()),
            _ => None,
        })
    };
    assert_eq!(status(&screen), Some(Some("Waiting for the model…".into())));
    pane.event(started.turn, AgentEvent::Thinking("hm".into()));
    assert_eq!(status(&screen), Some(Some("Thinking…".into())));
    pane.event(started.turn, tool("c1", "list_mail"));
    assert!(status(&screen).unwrap().unwrap().ends_with('…'));
    pane.event(started.turn, finished("c1", "list_mail", true));
    pane.event(started.turn, AgentEvent::Text("Done".into()));
    assert_eq!(status(&screen), Some(Some("Writing…".into())));
    pane.answered(started.turn, Ok("Done".into()));
    assert_eq!(
        status(&screen),
        Some(None),
        "the status line leaves with the turn"
    );
}

#[test]
fn a_card_joins_the_running_turn_and_the_phase_waits_for_it() {
    let (mut pane, screen, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, tool("c1", "send_email"));
    let (request, _answer) = card_request("Send it?", "k");
    pane.card(request);
    let turn = the_turn(&pane);
    assert!(matches!(&turn.rows[..], [Row::Tool { .. }, Row::Card(_)]));
    assert_eq!(turn.status.as_deref(), Some("Waiting for your answer…"));
    let Row::Card(card) = turn.rows[1].clone() else {
        panic!("a card");
    };
    pane.decide(card.id, Verdict::Once);
    assert_ne!(
        the_turn(&pane).status.as_deref(),
        Some("Waiting for your answer…")
    );
    drop(screen);
}

#[test]
fn a_card_with_no_turn_stands_in_the_transcript() {
    let (mut pane, _, _) = pane();
    let (request, answer) = card_request("Run it?", "k");
    pane.card(request);
    let Item::Card(card) = pane.snapshot().items[0].clone() else {
        panic!("a loose card");
    };
    pane.decide(card.id, Verdict::Once);
    assert_eq!(answer.try_recv().unwrap(), Verdict::Once);
}

#[test]
fn a_tool_row_carries_its_words() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, tool("c1", "list_mail"));
    let Row::Tool {
        title,
        state,
        state_word,
        input,
        ..
    } = the_turn(&pane).rows[0].clone()
    else {
        panic!("a tool");
    };
    assert_eq!(title, crate::assistant::turn::tool_label("list_mail"));
    assert_eq!(state, ToolState::Running);
    assert_eq!(state_word, "Running");
    assert!(input.contains("inbox"));
    pane.event(started.turn, finished("c1", "list_mail", true));
    let Row::Tool {
        state,
        state_word,
        output,
        identity,
        ..
    } = the_turn(&pane).rows[0].clone()
    else {
        panic!("a tool");
    };
    assert_eq!(
        (state, state_word.as_str(), output.as_str()),
        (ToolState::Done, "Done", "Two messages")
    );
    assert_eq!(identity, "list_mail\nc1");
}

#[test]
fn a_thinking_row_says_how_long_it_took_once_it_moves_on() {
    let (mut pane, _, _) = pane();
    let started = asked(&mut pane);
    pane.event(started.turn, AgentEvent::Thinking("hm".into()));
    assert!(matches!(
        &the_turn(&pane).rows[0],
        Row::Thinking { working: true, .. }
    ));
    pane.event(started.turn, AgentEvent::Text("ok".into()));
    let Row::Thinking { title, working, .. } = &the_turn(&pane).rows[0] else {
        panic!("thinking");
    };
    assert!(!working);
    assert!(title.starts_with("Thought for"));
}

#[test]
fn details_open_as_the_setting_says() {
    let (mut pane, _, _) = pane();
    let mut expanded = settings();
    expanded.assistant_details_expanded = true;
    let started = pane.ask("Hi".into(), &expanded).unwrap();
    assert!(the_turn(&pane).expanded);
    pane.answered(started.turn, Ok(String::new()));
    pane.ask("Hi".into(), &settings()).unwrap();
    assert!(!the_turn(&pane).expanded);
}

#[test]
fn attachments_become_chips_once_and_the_question_carries_them() {
    let (mut pane, _, _) = pane();
    let lease = PathBuf::from("/missing/lease.pdf");
    pane.attach(vec![
        lease.clone(),
        lease.clone(),
        PathBuf::from("/missing/map.png"),
    ]);
    let names: Vec<_> = pane
        .snapshot()
        .chips
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, ["lease.pdf", "map.png"]);
    pane.unattach(1);
    assert_eq!(pane.snapshot().chips.len(), 1);
    let Submit::Taken(Some(_)) = pane.submit("Send the lease", &settings()) else {
        panic!("started");
    };
    assert!(matches!(
        &pane.snapshot().items[0],
        Item::You(text) if text == "Send the lease\n\nAttached: lease.pdf"
    ));
    assert!(
        pane.snapshot().chips.is_empty(),
        "the chips leave with the question"
    );
}

#[test]
fn the_tools_switches_are_kept_for_the_next_question() {
    let (mut pane, _, _) = pane();
    assert_eq!((pane.snapshot().mcp, pane.snapshot().skills), (true, true));
    pane.set_tools(false, true);
    assert_eq!((pane.snapshot().mcp, pane.snapshot().skills), (false, true));
}

fn line(name: &str, ready: bool) -> Line {
    Line {
        name: name.into(),
        text: if ready {
            "ready".into()
        } else {
            "reading".into()
        },
        request: None,
        ticked: ready,
        ready,
    }
}

#[test]
fn a_list_card_answers_with_the_ticked_ready_lines_only() {
    let (mut pane, _, _) = pane();
    let (card, answer) = pane.confirm_lines(
        "Leave these lists?".into(),
        vec![line("One", true), line("Two", false), line("Three", true)],
    );
    pane.tick(card, 0, false);
    // A line still being read cannot be ticked.
    pane.tick(card, 1, true);
    pane.set_line(card, 1, "now ready".into(), None);
    pane.tick(card, 2, true);
    pane.decide(card, Verdict::Once);
    assert_eq!(answer.try_recv(), Ok(Verdict::Once));
    assert_eq!(pane.take_ticked(card), vec![1, 2]);
    assert!(pane.take_ticked(card).is_empty(), "taken once");
}

#[test]
fn an_unready_line_is_left_out_of_the_answer() {
    let (mut pane, _, _) = pane();
    let (card, _answer) = pane.confirm_lines("Leave?".into(), vec![line("One", false)]);
    pane.tick(card, 0, true);
    pane.decide(card, Verdict::Once);
    assert!(pane.take_ticked(card).is_empty());
}

#[test]
fn denying_a_list_card_ticks_nothing_and_a_closed_pane_denies_it() {
    let (mut pane, _, _) = pane();
    let (card, answer) = pane.confirm_lines("Leave?".into(), vec![line("One", true)]);
    pane.decide(card, Verdict::Deny);
    assert_eq!(answer.try_recv(), Ok(Verdict::Deny));
    assert!(pane.take_ticked(card).is_empty());
    let (_, open) = pane.confirm_lines("Leave?".into(), vec![line("One", true)]);
    pane.close();
    assert_eq!(open.try_recv(), Ok(Verdict::Deny));
    let (_, shut) = pane.confirm_lines("Leave?".into(), vec![line("One", true)]);
    assert_eq!(shut.try_recv(), Ok(Verdict::Deny));
}

#[test]
fn a_line_update_reaches_the_screen_and_a_late_one_is_dropped() {
    let (mut pane, screen, _) = pane();
    let (card, _answer) = pane.confirm_lines("Leave?".into(), vec![line("One", false)]);
    pane.set_line(card, 0, "open the page".into(), None);
    let card_now = pane
        .snapshot()
        .items
        .into_iter()
        .find_map(|item| match item {
            Item::Card(card) => Some(card),
            _ => None,
        })
        .expect("a loose card");
    assert_eq!(card_now.lines[0].text, "open the page");
    assert!(card_now.lines[0].ticked && card_now.lines[0].ready);
    pane.decide(card, Verdict::Deny);
    let heard = screen.changes.borrow().len();
    pane.set_line(card, 0, "too late".into(), None);
    assert_eq!(
        screen.changes.borrow().len(),
        heard,
        "nothing after the answer"
    );
}

#[test]
fn a_question_shows_its_hidden_characters() {
    let (mut pane, _, _) = pane();
    let _started = asked(&mut pane);
    let _answer = pane.confirm("Send to ann\u{202E}moc.example?".into());
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    assert_eq!(card.question, "Send to ann⟨U+202E⟩moc.example?");
}

#[test]
fn a_list_on_a_card_shows_what_the_sender_hid_in_it() {
    let (mut pane, _, _) = pane();
    let _started = asked(&mut pane);
    let hiding = Request {
        to: "leave\u{200B}@x.example".into(),
        subject: "bye\u{202E}".into(),
        body: "ok\u{2060}".into(),
    };
    let first = Line {
        request: Some(hiding.clone()),
        ..line("One\u{202E}", true)
    };
    let (card, _answer) = pane.confirm_lines("Leave?".into(), vec![first, line("Two", false)]);
    pane.set_line(card, 1, "goes\u{200B}".into(), Some(hiding));
    let Row::Card(card) = the_turn(&pane).rows[0].clone() else {
        panic!("a card");
    };
    assert_eq!(card.lines[0].name, "One⟨U+202E⟩");
    assert_eq!(card.lines[1].text, "goes⟨U+200B⟩");
    for line in &card.lines {
        let request = line.request.as_ref().unwrap();
        assert_eq!(request.to, "leave⟨U+200B⟩@x.example");
        assert_eq!(request.subject, "bye⟨U+202E⟩");
        assert_eq!(request.body, "ok⟨U+2060⟩");
    }
}

#[test]
fn a_turn_is_stopped_from_the_press_until_it_ends() {
    let (mut pane, _, _) = pane();
    assert!(!pane.stopped());
    let started = asked(&mut pane);
    assert!(!pane.stopped());
    assert!(pane.stop());
    assert!(pane.stopped());
    pane.answered(started.turn, Err("Stopped.".into()));
    assert!(!pane.stopped());
}
