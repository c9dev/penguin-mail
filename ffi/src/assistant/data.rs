//! What the assistant pane tells Swift, as plain records. Every field is
//! worded or decided in `mailrs_client::assistant`; these only carry it.

use mailrs_client::assistant::markdown::{Block, Span};
use mailrs_client::assistant::pane::{Card, Change, Chip, Item, Row, Snapshot, TurnItem, TurnMark};
use mailrs_client::assistant::turn::ToolState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ToolStateData {
    Running,
    Done,
    Failed,
}

impl From<ToolState> for ToolStateData {
    fn from(state: ToolState) -> Self {
        match state {
            ToolState::Running => ToolStateData::Running,
            ToolState::Done => ToolStateData::Done,
            ToolState::Failed => ToolStateData::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TurnMarkData {
    Working,
    Done,
    Failed,
}

impl From<TurnMark> for TurnMarkData {
    fn from(mark: TurnMark) -> Self {
        match mark {
            TurnMark::Working => TurnMarkData::Working,
            TurnMark::Done => TurnMarkData::Done,
            TurnMark::Failed => TurnMarkData::Failed,
        }
    }
}

/// A run of text in one style.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpanData {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// A web or mail address, never any other kind.
    pub link: Option<String>,
}

impl From<Span> for SpanData {
    fn from(span: Span) -> Self {
        SpanData {
            text: span.text,
            bold: span.bold,
            italic: span.italic,
            strike: span.strike,
            code: span.code,
            link: span.link,
        }
    }
}

fn spans(spans: Vec<Span>) -> Vec<SpanData> {
    spans.into_iter().map(SpanData::from).collect()
}

/// One block of a reply.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum BlockData {
    Heading {
        level: u8,
        spans: Vec<SpanData>,
    },
    Paragraph {
        spans: Vec<SpanData>,
    },
    /// A list entry; `number` is empty for a bullet.
    Item {
        depth: u8,
        number: Option<u64>,
        spans: Vec<SpanData>,
    },
    Quote {
        spans: Vec<SpanData>,
    },
    Code {
        text: String,
    },
    Rule,
}

impl From<Block> for BlockData {
    fn from(block: Block) -> Self {
        match block {
            Block::Heading { level, spans: s } => BlockData::Heading {
                level,
                spans: spans(s),
            },
            Block::Paragraph(s) => BlockData::Paragraph { spans: spans(s) },
            Block::Item {
                depth,
                number,
                spans: s,
            } => BlockData::Item {
                depth,
                number,
                spans: spans(s),
            },
            Block::Quote(s) => BlockData::Quote { spans: spans(s) },
            Block::Code(text) => BlockData::Code { text },
            Block::Rule => BlockData::Rule,
        }
    }
}

/// A question to the person.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardData {
    pub id: u64,
    pub question: String,
    /// Whether Always Allow is offered.
    pub always: bool,
    /// What replaces the buttons once the person answered.
    pub answer: Option<String>,
    /// The mailing lists a card about leaving them names, each with a box
    /// to tick. Empty for every other card.
    pub lines: Vec<CardLineData>,
}

/// One mailing list on a card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardLineData {
    pub name: String,
    pub text: String,
    /// The mail the line sends, to show whole beneath the sentence.
    pub request: Option<crate::thread::RequestData>,
    pub ticked: bool,
    /// False while the list's page is still being read.
    pub ready: bool,
}

impl From<Card> for CardData {
    fn from(card: Card) -> Self {
        CardData {
            id: card.id,
            question: card.question,
            always: card.always,
            answer: card.answer,
            lines: card
                .lines
                .into_iter()
                .map(|line| CardLineData {
                    name: line.name,
                    text: line.text,
                    request: line.request.map(|r| crate::thread::RequestData {
                        to: r.to,
                        subject: r.subject,
                        body: r.body,
                    }),
                    ticked: line.ticked,
                    ready: line.ready,
                })
                .collect(),
        }
    }
}

/// One row under "What it did".
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RowData {
    Thinking {
        title: String,
        text: String,
        working: bool,
    },
    Tool {
        id: String,
        name: String,
        title: String,
        summary: String,
        state: ToolStateData,
        state_word: String,
        input: String,
        output: String,
        identity: String,
    },
    Reply {
        text: String,
        blocks: Vec<BlockData>,
    },
    Card {
        card: CardData,
    },
}

impl From<Row> for RowData {
    fn from(row: Row) -> Self {
        match row {
            Row::Thinking {
                title,
                text,
                working,
            } => RowData::Thinking {
                title,
                text,
                working,
            },
            Row::Tool {
                id,
                name,
                title,
                summary,
                state,
                state_word,
                input,
                output,
                identity,
            } => RowData::Tool {
                id,
                name,
                title,
                summary,
                state: state.into(),
                state_word,
                input,
                output,
                identity,
            },
            Row::Reply { text, blocks } => RowData::Reply {
                text,
                blocks: blocks.into_iter().map(BlockData::from).collect(),
            },
            Row::Card(card) => RowData::Card { card: card.into() },
        }
    }
}

/// What the assistant did under one question.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TurnData {
    pub id: u64,
    pub rows: Vec<RowData>,
    /// What the model is doing now, until the turn ends.
    pub status: Option<String>,
    /// The folded row's line of what was done.
    pub summary: String,
    pub mark: TurnMarkData,
    /// Whether the details start open.
    pub expanded: bool,
}

impl From<TurnItem> for TurnData {
    fn from(turn: TurnItem) -> Self {
        TurnData {
            id: turn.id,
            rows: turn.rows.into_iter().map(RowData::from).collect(),
            status: turn.status,
            summary: turn.summary,
            mark: turn.mark.into(),
            expanded: turn.expanded,
        }
    }
}

/// One entry of the transcript.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ItemData {
    You { text: String },
    Turn { turn: TurnData },
    Note { text: String, problem: bool },
    Card { card: CardData },
}

impl From<Item> for ItemData {
    fn from(item: Item) -> Self {
        match item {
            Item::You(text) => ItemData::You { text },
            Item::Turn(turn) => ItemData::Turn { turn: turn.into() },
            Item::Note { text, problem } => ItemData::Note { text, problem },
            Item::Card(card) => ItemData::Card { card: card.into() },
        }
    }
}

/// A file attached to the next question.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentChipData {
    pub name: String,
    pub path: String,
}

impl From<Chip> for AttachmentChipData {
    fn from(chip: Chip) -> Self {
        AttachmentChipData {
            name: chip.name,
            path: chip.path.to_string_lossy().into_owned(),
        }
    }
}

pub(super) fn chips(chips: Vec<Chip>) -> Vec<AttachmentChipData> {
    chips.into_iter().map(AttachmentChipData::from).collect()
}

/// One change to what the pane shows, in the order they happen.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AssistantChange {
    /// The transcript was emptied.
    Cleared,
    /// An entry joined the end of the transcript.
    Added {
        item: ItemData,
    },
    /// A row of a turn appeared (`added`) or changed.
    Row {
        turn: u64,
        index: u32,
        row: RowData,
        added: bool,
    },
    /// A card that no turn asked was answered.
    Loose {
        card: CardData,
    },
    /// A turn's status line, folded summary and mark.
    Turn {
        turn: u64,
        status: Option<String>,
        summary: String,
        mark: TurnMarkData,
    },
    Running {
        running: bool,
    },
    /// The set-up page or the chat, and the model's name for the header.
    Mode {
        setup: bool,
        model: String,
    },
    /// Whether the starting suggestions show.
    Starters {
        show: bool,
    },
    Chips {
        chips: Vec<AttachmentChipData>,
    },
}

impl From<Change> for AssistantChange {
    fn from(change: Change) -> Self {
        match change {
            Change::Cleared => AssistantChange::Cleared,
            Change::Added(item) => AssistantChange::Added { item: item.into() },
            Change::Row {
                turn,
                index,
                row,
                added,
            } => AssistantChange::Row {
                turn,
                index: index as u32,
                row: row.into(),
                added,
            },
            Change::Loose(card) => AssistantChange::Loose { card: card.into() },
            Change::Turn {
                turn,
                status,
                summary,
                mark,
            } => AssistantChange::Turn {
                turn,
                status,
                summary,
                mark: mark.into(),
            },
            Change::Running(running) => AssistantChange::Running { running },
            Change::Mode { setup, model } => AssistantChange::Mode { setup, model },
            Change::Starters(show) => AssistantChange::Starters { show },
            Change::Chips(list) => AssistantChange::Chips { chips: chips(list) },
        }
    }
}

/// Everything a window needs to draw the pane from nothing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantState {
    pub items: Vec<ItemData>,
    pub running: bool,
    pub setup: bool,
    pub model: String,
    pub starters: bool,
    pub chips: Vec<AttachmentChipData>,
    pub mcp: bool,
    pub skills: bool,
}

impl From<Snapshot> for AssistantState {
    fn from(snapshot: Snapshot) -> Self {
        AssistantState {
            items: snapshot.items.into_iter().map(ItemData::from).collect(),
            running: snapshot.running,
            setup: snapshot.setup,
            model: snapshot.model,
            starters: snapshot.starters,
            chips: chips(snapshot.chips),
            mcp: snapshot.mcp,
            skills: snapshot.skills,
        }
    }
}

#[cfg(test)]
mod tests {
    use mailrs_client::assistant::pane::{Card, Line, Request};

    use super::CardData;

    #[test]
    fn a_request_line_reaches_swift_with_its_address_whole() {
        let card = Card {
            id: 4,
            question: "Leave?".into(),
            always: false,
            answer: None,
            lines: vec![Line {
                name: "Trail Notes".into(),
                text: "send this request".into(),
                request: Some(Request {
                    to: "leave@trailnotes.example".into(),
                    subject: "unsubscribe".into(),
                    body: "Please take me off.".into(),
                }),
                ticked: true,
                ready: true,
            }],
        };
        let data = CardData::from(card);
        let request = data.lines[0].request.as_ref().expect("the request");
        assert_eq!(request.to, "leave@trailnotes.example");
        assert_eq!(request.subject, "unsubscribe");
        assert!(data.lines[0].ticked && data.lines[0].ready);
    }
}
