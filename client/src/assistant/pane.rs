//! The assistant pane's state, away from any widget: what the transcript
//! holds, which turn runs, which cards wait for an answer, what is attached,
//! whether the pane asks for set-up. A window gives it a [`Screen`] and
//! draws what [`Change`] says; every rule about what a question, a stop or
//! an answer does is here, so the Mac pane and a test read the same ones.
//!
//! The pane runs nothing itself. A question comes back as a [`Started`]
//! that holds the model's events and the future that asks it; the host
//! runs the future wherever its executor is and feeds the events and the
//! answer back with the turn's number. A number that is no longer the
//! running turn's, or any call after [`Pane::close`], changes nothing, so
//! a late answer never lands in a transcript that has moved on.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use mailrs_ai::{AgentEvent, BoxFuture};

use super::chat::{Chat, Question, Tools};
use super::markdown::{self, Block};
use super::sources::{ApprovalRequest, Verdict};
use super::turn::{self, Step, ToolState, Turn, Update};
use super::words;
use super::{Analysis, AnalysisContext, ToolRequest, offers_summary};
use crate::settings::{AiProvider, Settings};
use mailrs_domain::translate::gettext;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;

/// How a turn stands, for the mark on its "What it did" row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnMark {
    Working,
    Done,
    Failed,
}

/// A question to the person, with the buttons it offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: u64,
    pub question: String,
    /// Whether Always Allow is offered. The mail tools follow Ask Before
    /// Acting instead and offer only Allow and Don't Allow.
    pub always: bool,
    /// The words that replace the buttons once the person answered.
    pub answer: Option<String>,
    /// The lists a card about leaving mailing lists names, each with a box
    /// to tick. Empty for every other card.
    pub lines: Vec<Line>,
}

/// One mailing list on a card, and what leaving it will do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    /// What pressing the card's button does to this list, in a sentence.
    pub text: String,
    /// The mail a request line sends, shown whole beneath the sentence.
    pub request: Option<Request>,
    pub ticked: bool,
    /// False while the list's page is still being read: such a line cannot
    /// be ticked, and leaving it out of the answer is the safe thing.
    pub ready: bool,
}

/// The mail a [`Line`] sends, as it goes out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub to: String,
    pub subject: String,
    pub body: String,
}

// A list's name and the mail that leaves it come from the sender, who could
// hide in them what the person agrees to. What goes out is kept apart from
// these, so marking them changes only the card.

impl Line {
    fn marked(self) -> Line {
        Line {
            name: super::show_marks(&self.name),
            text: super::show_marks(&self.text),
            request: self.request.map(Request::marked),
            ..self
        }
    }
}

impl Request {
    fn marked(self) -> Request {
        Request {
            to: super::show_marks(&self.to),
            subject: super::show_marks(&self.subject),
            body: super::show_marks(&self.body),
        }
    }
}

/// One row under "What it did", in the order things happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Thinking {
        title: String,
        text: String,
        working: bool,
    },
    Tool {
        id: String,
        name: String,
        title: String,
        /// What the call asked for, in a few words, beside the title.
        summary: String,
        state: ToolState,
        state_word: String,
        input: String,
        output: String,
        /// The tool's own name and call id, for a person who needs them.
        identity: String,
    },
    Reply {
        text: String,
        blocks: Vec<Block>,
    },
    Card(Card),
}

/// What the assistant did under one question.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnItem {
    pub id: u64,
    pub rows: Vec<Row>,
    /// What the model is doing now, until the turn ends.
    pub status: Option<String>,
    /// The folded row's one line of what was done.
    pub summary: String,
    pub mark: TurnMark,
    /// Whether the details start open (Show Details Expanded).
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    You(String),
    Turn(TurnItem),
    /// A line from the app itself, such as an error.
    Note {
        text: String,
        problem: bool,
    },
    /// A question that no turn asked, such as a confirmation from a tool
    /// the window runs on its own.
    Card(Card),
}

/// A file attached to the next question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub name: String,
    pub path: PathBuf,
}

/// What a window is told, in the order it happens.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The transcript was emptied.
    Cleared,
    /// An item joined the end of the transcript.
    Added(Item),
    /// A row of a turn appeared (`added`) or changed.
    Row {
        turn: u64,
        index: usize,
        row: Row,
        added: bool,
    },
    /// A loose card was answered.
    Loose(Card),
    /// A turn's status line, folded summary and mark.
    Turn {
        turn: u64,
        status: Option<String>,
        summary: String,
        mark: TurnMark,
    },
    Running(bool),
    /// Set-up page or chat, and the model's name for the header.
    Mode {
        setup: bool,
        model: String,
    },
    /// Whether the starting suggestions show.
    Starters(bool),
    Chips(Vec<Chip>),
}

/// Where the pane's changes go.
pub trait Screen {
    fn changed(&self, change: Change);
    /// An Always Allow answer: save the key so the tool is not asked again.
    fn allow(&self, key: String);
}

/// Everything a window needs to draw the pane from nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub running: bool,
    pub setup: bool,
    pub model: String,
    pub starters: bool,
    pub chips: Vec<Chip>,
    pub mcp: bool,
    pub skills: bool,
}

/// A question on its way to the model.
pub struct Started {
    pub turn: u64,
    /// The model's events, to feed to [`Pane::event`] as they arrive.
    pub events: async_channel::Receiver<AgentEvent>,
    /// Asks the model. Its answer goes to [`Pane::answered`].
    pub answer: BoxFuture<anyhow::Result<String>>,
}

/// What a send did with the question box.
pub enum Submit {
    /// The question stays in the box: it was blank, or a turn still runs.
    Keep,
    /// The box empties. `None` when the model could not be asked; the
    /// transcript says why.
    Taken(Option<Started>),
}

struct Pending {
    card: u64,
    key: String,
    reply: async_channel::Sender<Verdict>,
}

enum Slot {
    Step(usize),
    Card(u64),
}

struct Live {
    id: u64,
    item: usize,
    turn: Turn,
    slots: Vec<Slot>,
    stop: Option<async_channel::Sender<()>>,
}

pub struct Pane {
    screen: Rc<dyn Screen>,
    chat: Chat,
    paths: Vec<PathBuf>,
    mcp: bool,
    skills: bool,
    known_model: Option<(AiProvider, String, String)>,
    items: Vec<Item>,
    live: Option<Live>,
    pending: Vec<Pending>,
    next_turn: u64,
    next_card: u64,
    /// The lines each answered list card left ticked, until taken.
    ticked: std::collections::HashMap<u64, Vec<usize>>,
    running: bool,
    closed: bool,
    setup: bool,
    model: String,
    starters: bool,
}

impl Pane {
    /// `requests` carries the model's tool calls to the window. The
    /// receiver gives the cards the tools and sources ask for, to hand to
    /// [`Pane::card`].
    pub fn new(
        screen: Rc<dyn Screen>,
        requests: async_channel::Sender<ToolRequest>,
    ) -> (Pane, async_channel::Receiver<ApprovalRequest>) {
        let (approvals, asked) = async_channel::unbounded();
        let pane = Pane {
            screen,
            chat: Chat::new(requests, approvals),
            paths: Vec::new(),
            mcp: true,
            skills: true,
            known_model: None,
            items: Vec::new(),
            live: None,
            pending: Vec::new(),
            next_turn: 1,
            next_card: 1,
            ticked: Default::default(),
            running: false,
            closed: false,
            setup: false,
            model: String::new(),
            starters: true,
        };
        (pane, asked)
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            items: self.items.clone(),
            running: self.running,
            setup: self.setup,
            model: self.model.clone(),
            starters: self.starters,
            chips: self.chips(),
            mcp: self.mcp,
            skills: self.skills,
        }
    }

    fn chips(&self) -> Vec<Chip> {
        self.paths
            .iter()
            .map(|path| Chip {
                name: path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                path: path.clone(),
            })
            .collect()
    }

    fn tell(&self, change: Change) {
        if !self.closed {
            self.screen.changed(change);
        }
    }

    /// Shows set-up or the chat, and the model in the header. It reads the
    /// connection and its model and nothing else.
    pub fn refresh(&mut self, settings: &Settings) {
        if self.closed {
            return;
        }
        let ai = &settings.ai;
        let model = ai.model_on(ai.provider);
        self.model = self
            .known_model
            .as_ref()
            .filter(|(provider, id, _)| {
                *provider == ai.provider && id == model && ai.provider != AiProvider::ClaudeCode
            })
            .map(|(_, _, name)| name.clone())
            .unwrap_or_else(|| words::model_label(ai.provider, model));
        self.setup = !offers_summary(ai);
        self.tell(Change::Mode {
            setup: self.setup,
            model: self.model.clone(),
        });
    }

    /// The name the model list gave a model, for the header.
    pub fn known_model(&mut self, provider: AiProvider, id: String, name: String) {
        self.known_model = Some((provider, id, name));
    }

    /// The Tools switches, which apply to the next question.
    pub fn set_tools(&mut self, mcp: bool, skills: bool) {
        self.mcp = mcp;
        self.skills = skills;
    }

    pub fn attach(&mut self, paths: Vec<PathBuf>) {
        if self.closed {
            return;
        }
        for path in paths {
            if !self.paths.contains(&path) {
                self.paths.push(path);
            }
        }
        self.tell(Change::Chips(self.chips()));
    }

    pub fn unattach(&mut self, index: usize) {
        if self.closed || index >= self.paths.len() {
            return;
        }
        self.paths.remove(index);
        self.tell(Change::Chips(self.chips()));
    }

    /// Sends what the question box holds, with the files attached.
    pub fn submit(&mut self, text: &str, settings: &Settings) -> Submit {
        if self.closed {
            return Submit::Keep;
        }
        let Some(question) = words::question_to_send(text, self.running) else {
            return Submit::Keep;
        };
        let paths = std::mem::take(&mut self.paths);
        self.tell(Change::Chips(Vec::new()));
        let attached = words::attach(&question, &paths);
        let asked = self.chat.ask(
            settings.clone(),
            Tools {
                mcp: self.mcp,
                skills: self.skills,
            },
            attached.sent,
            attached.grants,
        );
        Submit::Taken(self.begin(asked, &attached.shown, settings))
    }

    /// Asks something as if it were typed, with no files.
    pub fn ask(&mut self, text: String, settings: &Settings) -> Option<Started> {
        if self.closed || self.running {
            return None;
        }
        let asked = self.chat.ask(
            settings.clone(),
            Tools {
                mcp: self.mcp,
                skills: self.skills,
            },
            text.clone(),
            Default::default(),
        );
        self.begin(asked, &text, settings)
    }

    /// Starts a fresh chat about one conversation, with no tools unless the
    /// settings allow them.
    pub fn analyze(
        &mut self,
        settings: &Settings,
        action: Analysis,
        context: AnalysisContext,
    ) -> Option<Started> {
        if self.closed || self.running {
            return None;
        }
        self.reset();
        if context.truncated {
            self.note(words::truncated_note(), false);
        }
        if !settings.ai.analysis_tools {
            self.note(words::tools_off_note(), false);
        }
        let asked = self.chat.analyze(
            settings.clone(),
            Tools {
                mcp: self.mcp,
                skills: self.skills,
            },
            action,
            context.text,
        );
        self.begin(asked, &action.question(), settings)
    }

    fn begin(
        &mut self,
        asked: Result<Question, String>,
        shown: &str,
        settings: &Settings,
    ) -> Option<Started> {
        let question = match asked {
            Ok(question) => question,
            Err(problem) => {
                self.refresh(settings);
                self.note(problem, true);
                return None;
            }
        };
        self.starters = false;
        self.tell(Change::Starters(false));
        self.running = true;
        self.tell(Change::Running(true));
        self.add(Item::You(shown.to_string()));
        let id = self.next_turn;
        self.next_turn += 1;
        let item = TurnItem {
            id,
            rows: Vec::new(),
            status: None,
            summary: String::new(),
            mark: TurnMark::Working,
            expanded: settings.assistant_details_expanded,
        };
        self.add(Item::Turn(item));
        self.live = Some(Live {
            id,
            item: self.items.len() - 1,
            turn: Turn::new(Instant::now()),
            slots: Vec::new(),
            stop: Some(question.stop),
        });
        self.show_phase();
        Some(Started {
            turn: id,
            events: question.events,
            answer: question.answer,
        })
    }

    fn add(&mut self, item: Item) {
        self.items.push(item.clone());
        self.tell(Change::Added(item));
    }

    /// A line from the app itself, such as an error.
    pub fn note(&mut self, text: String, problem: bool) {
        if !self.closed {
            self.add(Item::Note { text, problem });
        }
    }

    /// Whether a turn runs now.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Starts over with an empty chat. A turn that runs finishes first.
    pub fn reset(&mut self) {
        if self.closed || self.running {
            return;
        }
        self.paths.clear();
        self.tell(Change::Chips(Vec::new()));
        self.chat.clear();
        self.items.clear();
        self.pending.clear();
        self.starters = true;
        self.tell(Change::Cleared);
        self.tell(Change::Starters(true));
    }

    /// Ends the turn that runs, keeping what it did. Answers every open
    /// card Don't Allow. `true` when a stop reached the turn.
    pub fn stop(&mut self) -> bool {
        if self.closed || !self.running {
            return false;
        }
        self.deny_all();
        let Some(stop) = self.live.as_mut().and_then(|live| live.stop.take()) else {
            return false;
        };
        stop.try_send(()).is_ok()
    }

    /// Whether Stop was pressed on the turn still running. Its questions
    /// are answered at once, before the model's side has heard of it.
    pub fn stopped(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.stop.is_none())
    }

    /// One event of the running turn's.
    pub fn event(&mut self, turn: u64, event: AgentEvent) {
        self.event_at(turn, event, Instant::now());
    }

    fn event_at(&mut self, turn: u64, event: AgentEvent, now: Instant) {
        if self.closed {
            return;
        }
        let Some(live) = self.live.as_mut().filter(|live| live.id == turn) else {
            return;
        };
        let updates = live.turn.apply(event, now);
        self.draw(&updates);
        self.show_phase();
    }

    /// Feeds what `events` still holds, as the host does once the answer
    /// lands: those events belong above the end of the turn.
    pub fn drain(&mut self, turn: u64, events: &async_channel::Receiver<AgentEvent>) {
        while let Ok(event) = events.try_recv() {
            self.event(turn, event);
        }
    }

    fn draw(&mut self, updates: &[Update]) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        for update in updates {
            let (Update::Added(step) | Update::Changed(step)) = *update;
            let row = row_of(&live.turn.steps()[step]);
            let (index, added) = match live
                .slots
                .iter()
                .position(|slot| matches!(slot, Slot::Step(s) if *s == step))
            {
                Some(index) => (index, false),
                None => {
                    live.slots.push(Slot::Step(step));
                    (live.slots.len() - 1, true)
                }
            };
            let turn = live.id;
            if let Some(Item::Turn(item)) = self.items.get_mut(live.item) {
                match item.rows.get_mut(index) {
                    Some(slot) => *slot = row.clone(),
                    None => item.rows.push(row.clone()),
                }
            }
            if !self.closed {
                self.screen.changed(Change::Row {
                    turn,
                    index,
                    row,
                    added,
                });
            }
        }
    }

    fn show_phase(&mut self) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let working = live.turn.steps().iter().any(|step| {
            matches!(
                step,
                Step::Tool {
                    state: ToolState::Running,
                    ..
                } | Step::Thinking { took: None, .. }
            )
        });
        let status = Some(live.turn.phase().label());
        let summary = turn::work_summary(live.turn.steps());
        let mark = if working {
            TurnMark::Working
        } else {
            TurnMark::Done
        };
        self.set_turn(status, summary, mark);
    }

    fn set_turn(&mut self, status: Option<String>, summary: String, mark: TurnMark) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let id = live.id;
        if let Some(Item::Turn(item)) = self.items.get_mut(live.item) {
            item.status = status.clone();
            item.summary = summary.clone();
            item.mark = mark;
        }
        self.tell(Change::Turn {
            turn: id,
            status,
            summary,
            mark,
        });
    }

    /// The model's final answer, or why there was none.
    pub fn answered(&mut self, turn: u64, result: Result<String, String>) {
        if self.closed || self.live.as_ref().is_none_or(|live| live.id != turn) {
            return;
        }
        if let Ok(reply) = &result {
            let wrote = self.live.as_ref().is_some_and(|live| {
                live.turn
                    .steps()
                    .iter()
                    .any(|step| matches!(step, Step::Reply(_)))
            });
            if !wrote && !reply.trim().is_empty() {
                self.event(turn, AgentEvent::Text(reply.clone()));
            }
        }
        let failed = result.is_err();
        self.end_turn(failed);
        if let Err(problem) = result {
            self.note(problem, true);
        }
        self.running = false;
        self.tell(Change::Running(false));
    }

    /// Settles the turn and takes its status line away.
    fn end_turn(&mut self, failed: bool) {
        self.deny_all();
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let updates = live.turn.finish(Instant::now());
        self.draw(&updates);
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let steps = live.turn.steps();
        let any_failed = steps.iter().any(|step| {
            matches!(
                step,
                Step::Tool {
                    state: ToolState::Failed,
                    ..
                }
            )
        });
        let mark = if failed || any_failed {
            TurnMark::Failed
        } else {
            TurnMark::Done
        };
        let summary = turn::work_summary(steps);
        self.set_turn(None, summary, mark);
        self.live = None;
    }

    /// A question from a tool or a source, to put to the person.
    pub fn card(&mut self, request: ApprovalRequest) {
        let always = !request.key.is_empty();
        self.open_card(
            request.question,
            always,
            request.key,
            request.reply,
            Vec::new(),
        );
    }

    /// A yes-or-no question with no Always Allow. The answer comes on the
    /// returned channel; a closed pane answers Don't Allow.
    pub fn confirm(&mut self, question: String) -> async_channel::Receiver<Verdict> {
        self.confirm_lines(question, Vec::new()).1
    }

    /// [`Pane::confirm`] over `lines`, the mailing lists to leave. Allow
    /// means every ticked line that is ready; [`Pane::take_ticked`] says
    /// which. The card's id comes first, for what updates its lines.
    pub fn confirm_lines(
        &mut self,
        question: String,
        lines: Vec<Line>,
    ) -> (u64, async_channel::Receiver<Verdict>) {
        let (reply, answer) = async_channel::bounded(1);
        if self.closed {
            let _ = reply.try_send(Verdict::Deny);
            return (0, answer);
        }
        let id = self.open_card(question, false, String::new(), reply, lines);
        (id, answer)
    }

    /// Changes one line of an open card, as its page is read.
    pub fn set_line(&mut self, card: u64, index: usize, text: String, request: Option<Request>) {
        if !self.pending.iter().any(|p| p.card == card) {
            return;
        }
        self.change_card(card, |card| {
            if let Some(line) = card.lines.get_mut(index) {
                line.text = super::show_marks(&text);
                line.request = request.map(Request::marked);
                // A line that has been read is offered ticked, as the
                // window's dialog does.
                line.ready = true;
                line.ticked = true;
            }
        });
    }

    /// The person ticked or unticked a line. A line still being read stays
    /// unticked.
    pub fn tick(&mut self, card: u64, index: usize, ticked: bool) {
        if !self.pending.iter().any(|p| p.card == card) {
            return;
        }
        self.change_card(card, |card| {
            if let Some(line) = card.lines.get_mut(index)
                && line.ready
            {
                line.ticked = ticked;
            }
        });
    }

    /// The lines that were ticked and ready when `card` was answered, in
    /// order. Empty when it was denied, and for a card nobody answered.
    pub fn take_ticked(&mut self, card: u64) -> Vec<usize> {
        self.ticked.remove(&card).unwrap_or_default()
    }

    fn open_card(
        &mut self,
        question: String,
        always: bool,
        key: String,
        reply: async_channel::Sender<Verdict>,
        lines: Vec<Line>,
    ) -> u64 {
        if self.closed {
            let _ = reply.try_send(Verdict::Deny);
            return 0;
        }
        let id = self.next_card;
        self.next_card += 1;
        let card = Card {
            id,
            question: super::show_marks(&question),
            always,
            answer: None,
            lines: lines.into_iter().map(Line::marked).collect(),
        };
        self.pending.push(Pending {
            card: id,
            key,
            reply,
        });
        // The card joins the turn, under the call that asked for it.
        match self.live.as_mut() {
            Some(live) => {
                live.slots.push(Slot::Card(id));
                let index = live.slots.len() - 1;
                let turn = live.id;
                live.turn.set_awaiting_approval(true);
                let row = Row::Card(card);
                if let Some(Item::Turn(item)) = self.items.get_mut(live.item) {
                    item.rows.push(row.clone());
                }
                self.tell(Change::Row {
                    turn,
                    index,
                    row,
                    added: true,
                });
                self.show_phase();
            }
            None => self.add(Item::Card(card)),
        }
        id
    }

    /// The person's answer to a card.
    pub fn decide(&mut self, card: u64, verdict: Verdict) {
        let Some(at) = self.pending.iter().position(|p| p.card == card) else {
            return;
        };
        let pending = self.pending.remove(at);
        if verdict != Verdict::Deny {
            self.collect_ticked(card);
        }
        if verdict == Verdict::Always && !pending.key.is_empty() && !self.closed {
            self.screen.allow(pending.key.clone());
        }
        let _ = pending.reply.try_send(verdict);
        self.answer_card(card, verdict);
        if self.pending.is_empty()
            && let Some(live) = self.live.as_mut()
        {
            live.turn.set_awaiting_approval(false);
        }
        self.show_phase();
    }

    fn deny_all(&mut self) {
        for pending in std::mem::take(&mut self.pending) {
            let _ = pending.reply.try_send(Verdict::Deny);
            self.answer_card(pending.card, Verdict::Deny);
        }
        if let Some(live) = self.live.as_mut() {
            live.turn.set_awaiting_approval(false);
        }
    }

    fn answer_card(&mut self, id: u64, verdict: Verdict) {
        let word = words::approval_answer(verdict);
        self.change_card(id, |card| card.answer = Some(word));
    }

    /// Changes card `id` wherever it is, in the turn that raised it or
    /// loose, and tells the window.
    fn change_card(&mut self, id: u64, change: impl FnOnce(&mut Card)) {
        if let Some(live) = self.live.as_ref()
            && let Some(index) = live
                .slots
                .iter()
                .position(|slot| matches!(slot, Slot::Card(c) if *c == id))
            && let Some(Item::Turn(item)) = self.items.get_mut(live.item)
            && let Some(Row::Card(card)) = item.rows.get_mut(index)
        {
            change(card);
            let (turn, row) = (live.id, Row::Card(card.clone()));
            self.tell(Change::Row {
                turn,
                index,
                row,
                added: false,
            });
            return;
        }
        for item in &mut self.items {
            if let Item::Card(card) = item
                && card.id == id
            {
                change(card);
                let card = card.clone();
                self.tell(Change::Loose(card));
                return;
            }
        }
    }

    /// Remembers which lines of `id` were ticked and ready, for
    /// [`Pane::take_ticked`].
    fn collect_ticked(&mut self, id: u64) {
        let mut ticked = Vec::new();
        self.change_card(id, |card| {
            ticked = card
                .lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.ticked && line.ready)
                .map(|(at, _)| at)
                .collect();
        });
        if !ticked.is_empty() {
            self.ticked.insert(id, ticked);
        }
    }

    /// The window is gone: no answer reaches it again. Open cards answer
    /// Don't Allow and a running turn is stopped.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.deny_all();
        if let Some(stop) = self.live.as_mut().and_then(|live| live.stop.take()) {
            let _ = stop.try_send(());
        }
        self.closed = true;
        self.live = None;
        self.running = false;
    }
}

/// A step as its row says it.
fn row_of(step: &Step) -> Row {
    match step {
        Step::Thinking { text, took } => Row::Thinking {
            title: turn::thinking_title(*took),
            text: text.clone(),
            working: took.is_none(),
        },
        Step::Tool {
            id,
            name,
            input,
            state,
            output,
        } => {
            let title = turn::tool_label(name);
            let summary = turn::work_summary(std::slice::from_ref(step));
            let summary = summary
                .strip_prefix(&format!("{title}: "))
                .unwrap_or("")
                .to_string();
            Row::Tool {
                id: id.clone(),
                name: name.clone(),
                title,
                summary,
                state: *state,
                state_word: match state {
                    ToolState::Running => gettext("Running"),
                    ToolState::Done => gettext("Done"),
                    ToolState::Failed => gettext("Failed"),
                },
                input: turn::readable_input(input),
                output: turn::readable(output),
                identity: format!("{name}\n{id}"),
            }
        }
        Step::Reply(text) => Row::Reply {
            text: text.clone(),
            blocks: markdown::blocks(text),
        },
    }
}
