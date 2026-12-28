//! The rich body: what the composer holds while you write, and what it
//! turns into on the way out.
//!
//! A rich body is a list of blocks, each a line with a kind (paragraph,
//! heading, list item, quote, code) and the styled runs of text on it.
//! Nothing here touches GTK: the composer maps the text buffer's tags onto
//! these blocks and back, so the HTML the reader gets, the plain text part
//! beside it, and the Markdown a writer can switch to all come from one
//! place and are covered by unit tests.

use std::borrow::Cow;

use mailrs_mime::html::{self, Piece, Tag as HtmlTag};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

pub mod choices;

/// What a line is: a paragraph unless the writer made it something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BlockKind {
    #[default]
    Paragraph,
    /// A heading, level 1 to 3.
    Heading(u8),
    Bullet,
    Numbered,
    /// A line of a code block.
    Code,
    /// One row of a table, its cells kept apart by bars in the line.
    TableRow,
}

/// How a line's text sits across the width. Left is the default, so a
/// body that never aligned anything reads and writes as it always did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    /// The CSS `text-align` value, for the HTML the body becomes.
    pub fn css(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
        }
    }
}

/// What a table row knows beside its text: whether it is the header, and
/// how each column aligns. The row's cells live in the line's spans, set
/// apart by bars, so editing the line never leaves a copy of them stale.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableRow {
    pub header: bool,
    pub alignments: Vec<Align>,
    /// How many bytes of text each cell holds in the line, separators
    /// aside. This is a checksum of the row's shape rather than a second
    /// copy of its text; a row edit that no longer matches falls back to
    /// the bars.
    pub cell_lengths: Vec<usize>,
}

/// The character styles a run of text can carry at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    /// The text's color as red, green and blue, when one is set.
    pub color: Option<[u8; 3]>,
    /// The color the text sits highlighted on, when one is set.
    pub highlight: Option<[u8; 3]>,
    /// The font family, when one is set. None is the mail's own sans.
    pub font: Option<Font>,
    /// The size in points, when one is set.
    pub size: Option<u8>,
}

/// The font families the composer offers: ones every recipient's computer
/// has, each with the fallbacks that stand in when it does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Font {
    Arial,
    Georgia,
    Times,
    Verdana,
    Courier,
}

/// The sizes, in points, the composer offers.
pub const SIZES: [u8; 8] = [9, 10, 11, 12, 14, 16, 18, 24];

impl Font {
    pub const ALL: [Font; 5] = [
        Font::Arial,
        Font::Georgia,
        Font::Times,
        Font::Verdana,
        Font::Courier,
    ];

    /// The family's name, which is not translated.
    pub fn name(self) -> &'static str {
        match self {
            Font::Arial => "Arial",
            Font::Georgia => "Georgia",
            Font::Times => "Times New Roman",
            Font::Verdana => "Verdana",
            Font::Courier => "Courier New",
        }
    }

    /// The `font-family` value: the family, then web-safe stand-ins. Single
    /// quotes, since the value sits in a double-quoted attribute.
    pub fn css(self) -> &'static str {
        match self {
            Font::Arial => "Arial,Helvetica,sans-serif",
            Font::Georgia => "Georgia,'Times New Roman',serif",
            Font::Times => "'Times New Roman',Times,serif",
            Font::Verdana => "Verdana,Geneva,sans-serif",
            Font::Courier => "'Courier New',Courier,monospace",
        }
    }

    /// The listed family a `font-family` value starts with, if any.
    fn from_css(value: &str) -> Option<Font> {
        let first = value.split(',').next()?;
        let first = first.trim().trim_matches(['\'', '"']).to_ascii_lowercase();
        Some(match first.as_str() {
            "arial" | "helvetica" => Font::Arial,
            "georgia" => Font::Georgia,
            "times new roman" | "times" => Font::Times,
            "verdana" => Font::Verdana,
            "courier new" | "courier" => Font::Courier,
            _ => return None,
        })
    }
}

/// What new text is written in when the writer has chosen no style for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypeDefaults {
    pub font: Option<Font>,
    pub size: Option<u8>,
    pub color: Option<[u8; 3]>,
}

/// A run of text that shares one style, one link, or one image.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub text: String,
    pub style: Style,
    /// Where the run links to.
    pub link: Option<String>,
    /// An image's source, such as `cid:…`. Its `text` is the alt text.
    pub image: Option<String>,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            style: Style::default(),
            link: None,
            image: None,
        }
    }

    pub fn image(alt: impl Into<String>, src: impl Into<String>) -> Span {
        Span {
            image: Some(src.into()),
            ..Span::plain(alt)
        }
    }
}

/// Adds text to a table cell, keeping the run's style and link and
/// joining it to the run before it when they match.
fn push_cell_text(cell: &mut Vec<Span>, span: &Span, text: &str) {
    if text.is_empty() {
        return;
    }
    match cell.last_mut() {
        Some(last)
            if last.style == span.style && last.link == span.link && last.image.is_none() =>
        {
            last.text.push_str(text)
        }
        _ => cell.push(Span {
            text: text.to_string(),
            style: span.style,
            link: span.link.clone(),
            image: None,
        }),
    }
}

/// Adds a piece of `span` to the open table cell, keeping the piece's
/// style and link and joining it to the piece before it when they match.
fn push_span_piece(cells: &mut [Vec<Span>], span: &Span, text: &str) {
    let cell = cells.last_mut().expect("one cell is always open");
    push_cell_text(cell, span, text);
}

/// One line of the body.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "StoredBlock")]
pub struct Block {
    pub kind: BlockKind,
    /// How many quotes deep the line sits: 0 for the writer's own words,
    /// 1 for what a reply quotes, 2 for what that message quoted in turn.
    /// A quoted line is still a paragraph, a bullet or a heading, so the
    /// depth lives beside the kind and not in it.
    pub quote: u8,
    /// How the line's text sits across the width. Beside the kind for the
    /// same reason as the quote depth: a centered bullet is still a bullet.
    pub align: Align,
    pub spans: Vec<Span>,
    /// The row's table shape when the line is one, left out of older
    /// drafts and of every line that is not a table row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableRow>,
}

/// A line as drafts saved before quote depth stored it: a `Quote` kind
/// and a `quoted` flag in place of `quote`. Queued and scheduled mail
/// holds such JSON and must still open.
#[derive(Default, Deserialize)]
#[serde(default)]
struct StoredBlock {
    kind: StoredKind,
    quote: u8,
    quoted: bool,
    align: Align,
    spans: Vec<Span>,
    table: Option<TableRow>,
}

#[derive(Default, Deserialize)]
enum StoredKind {
    #[default]
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered,
    Quote,
    Code,
    TableRow,
}

impl From<StoredBlock> for Block {
    fn from(old: StoredBlock) -> Block {
        let (kind, mut quote) = match old.kind {
            StoredKind::Paragraph => (BlockKind::Paragraph, 0),
            StoredKind::Heading(level) => (BlockKind::Heading(level), 0),
            StoredKind::Bullet => (BlockKind::Bullet, 0),
            StoredKind::Numbered => (BlockKind::Numbered, 0),
            StoredKind::Quote => (BlockKind::Paragraph, 1),
            StoredKind::Code => (BlockKind::Code, 0),
            StoredKind::TableRow => (BlockKind::TableRow, 0),
        };
        quote = quote.max(old.quote).max(u8::from(old.quoted));
        Block {
            kind,
            quote,
            align: old.align,
            spans: old.spans,
            table: old.table,
        }
    }
}

impl Block {
    pub fn new(kind: BlockKind, spans: Vec<Span>) -> Block {
        Block {
            kind,
            quote: 0,
            align: Align::Left,
            spans,
            table: None,
        }
    }

    /// One table row, shown as its cells with bars between them while the
    /// row itself keeps whether it is the header and how its columns align.
    pub(crate) fn table_row(cells: &[Vec<Span>], header: bool, alignments: Vec<Align>) -> Block {
        let mut spans = Vec::new();
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                spans.push(Span::plain(" | "));
            }
            spans.extend(cell.iter().cloned());
        }
        Block {
            kind: BlockKind::TableRow,
            quote: 0,
            align: Align::Left,
            spans,
            table: Some(TableRow {
                header,
                alignments,
                cell_lengths: cells
                    .iter()
                    .map(|cell| cell.iter().map(|span| span.text.len()).sum())
                    .collect(),
            }),
        }
    }

    /// The row's cells from the shape the table reader measured, when the
    /// line still has exactly that shape. The check looks at the separator
    /// characters too, so a hand-edited row falls back to the visible bars.
    fn measured_cells(&self, lengths: &[usize]) -> Option<Vec<Vec<Span>>> {
        if lengths.is_empty() {
            return None;
        }
        let flat: String = self.spans.iter().map(|span| span.text.as_str()).collect();
        let separators = 3_usize.checked_mul(lengths.len() - 1)?;
        let expected = lengths
            .iter()
            .try_fold(separators, |total, length| total.checked_add(*length))?;
        if flat.len() != expected {
            return None;
        }
        let mut ranges = Vec::with_capacity(lengths.len());
        let mut start: usize = 0;
        for (index, length) in lengths.iter().enumerate() {
            let end = start.checked_add(*length)?;
            if !flat.is_char_boundary(start) || !flat.is_char_boundary(end) {
                return None;
            }
            ranges.push((start, end));
            start = end;
            if index + 1 < lengths.len() {
                let separator_end = end.checked_add(3)?;
                if flat.get(end..separator_end) != Some(" | ") {
                    return None;
                }
                start = separator_end;
            }
        }
        if start != flat.len() {
            return None;
        }

        // One pass over the spans, with the ranges walked beside them in
        // order: a table many columns wide would otherwise measure in
        // cells times spans. The separator bytes between two ranges belong
        // to no cell; a zero-length cell collects nothing but a picture
        // placed at its position.
        let mut cells: Vec<Vec<Span>> = ranges.iter().map(|_| Vec::new()).collect();
        let mut range = 0;
        let mut at: usize = 0;
        for span in &self.spans {
            let span_end = at + span.text.len();
            if span.image.is_some() && span.text.is_empty() {
                // An empty-alt picture has no bytes to overlap a range;
                // the cell its position falls in is its cell.
                while range < ranges.len() && at > ranges[range].1 {
                    range += 1;
                }
                if range < ranges.len() && at >= ranges[range].0 {
                    cells[range].push(span.clone());
                }
                continue;
            }
            let mut pos = at;
            while pos < span_end {
                while range < ranges.len() && pos >= ranges[range].1 {
                    range += 1;
                }
                let &(start, end) = ranges.get(range)?;
                if pos < start {
                    pos = start;
                    continue;
                }
                let piece_end = end.min(span_end);
                if pos < piece_end {
                    let (from, to) = (pos - at, piece_end - at);
                    let text = span.text.get(from..to)?;
                    if span.image.is_some() {
                        if from != 0 || to != span.text.len() {
                            return None;
                        }
                        cells[range].push(span.clone());
                    } else {
                        push_cell_text(&mut cells[range], span, text);
                    }
                }
                pos = piece_end;
            }
            at = span_end;
        }
        Some(cells)
    }

    /// The row's cells, measured when the row is untouched and otherwise
    /// split at the bars that set them apart in the line. Empty cells stay
    /// empty, so an uneven row keeps its width.
    pub(crate) fn table_cells(&self) -> Vec<Vec<Span>> {
        if let Some(row) = &self.table
            && let Some(cells) = self.measured_cells(&row.cell_lengths)
        {
            return cells;
        }
        let mut cells = vec![Vec::new()];
        for span in &self.spans {
            if span.image.is_some() {
                cells
                    .last_mut()
                    .expect("one cell is always open")
                    .push(span.clone());
                continue;
            }
            let mut rest = span.text.as_str();
            while let Some(at) = rest.find(" | ") {
                push_span_piece(&mut cells, span, &rest[..at]);
                cells.push(Vec::new());
                rest = &rest[at + 3..];
            }
            push_span_piece(&mut cells, span, rest);
        }
        cells
    }

    /// Changes the row's cells with `change` and measures the row again,
    /// so the shape never keeps counting the form the cells had before it.
    pub fn map_table_cells(&mut self, mut change: impl FnMut(&mut Vec<Span>)) {
        if self.kind != BlockKind::TableRow {
            return;
        }
        let row = self.table.clone().unwrap_or_default();
        let mut cells = self.table_cells();
        for cell in &mut cells {
            change(cell);
        }
        let (quote, align) = (self.quote, self.align);
        let mut rebuilt = Block::table_row(&cells, row.header, row.alignments);
        rebuilt.quote = quote;
        rebuilt.align = align;
        *self = rebuilt;
    }

    /// The alignment of one table cell, left when the row does not say.
    fn table_align(&self, index: usize) -> Align {
        self.table
            .as_ref()
            .and_then(|row| row.alignments.get(index))
            .copied()
            .unwrap_or_default()
    }

    /// Whether the row is the table's header.
    fn table_header(&self) -> bool {
        self.table.as_ref().is_some_and(|row| row.header)
    }

    /// The same line, aligned `align` across the width.
    pub fn aligned(mut self, align: Align) -> Block {
        self.align = align;
        self
    }

    /// The same line, `depth` quotes deep.
    pub fn quoted(mut self, depth: u8) -> Block {
        self.quote = depth;
        self
    }

    /// Whether the line is somebody else's quoted words, list and heading
    /// included.
    pub fn is_quote(&self) -> bool {
        self.quote > 0
    }

    /// The line's text with every style dropped.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    pub fn is_blank(&self) -> bool {
        self.spans
            .iter()
            .all(|s| s.image.is_none() && s.text.trim().is_empty())
    }
}

/// The composer's formatted text: its lines, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RichBody {
    pub blocks: Vec<Block>,
}

/// The inline styles the HTML carries. Many mail clients drop a `<style>`
/// block, so every rule sits on its element.
const FONT: &str = "font-family:-apple-system,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;font-size:14px;line-height:1.5";
pub const PARAGRAPH: &str = "margin:0 0 1em";
pub const QUOTE: &str = "margin:0 0 0 0.8ex;border-left:2px solid #ccc;padding-left:1ex";
pub const PRE: &str = "background:#f6f6f8;padding:10px;border-radius:6px;overflow:auto";
pub const IMAGE: &str = "max-width:100%;height:auto";
pub const TABLE: &str = "border-collapse:collapse;margin:0 0 1em";
pub const CELL: &str = "border:1px solid #d4d4d4;padding:4px 8px";
const CODE: &str = "font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;background:#f6f6f8;padding:1px 3px;border-radius:4px";

/// Wraps a message body in the font every part of the app sends.
pub fn document(body: &str) -> String {
    format!("<div style=\"{FONT}\">{body}</div>")
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A run as plain text: no markers around the words, and a link's target
/// spelled out when the words do not already name it.
fn span_to_plain(span: &Span) -> String {
    match (&span.image, &span.link) {
        (Some(_), _) => format!("[{}]", span.text),
        (None, Some(url)) if url != &span.text && !url.starts_with("mailto:") => {
            format!("{} <{url}>", span.text)
        }
        _ => span.text.clone(),
    }
}

impl RichBody {
    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(Block::is_blank)
    }

    /// The body with `defaults` written into every unquoted word that has no
    /// font, size or color of its own. Quoted lines keep the look they
    /// arrived with, and a heading keeps its size.
    pub fn with_defaults(mut self, defaults: &TypeDefaults) -> RichBody {
        for block in self.blocks.iter_mut().filter(|b| b.quote == 0) {
            let heading = matches!(block.kind, BlockKind::Heading(_));
            for span in block.spans.iter_mut().filter(|s| s.image.is_none()) {
                let style = &mut span.style;
                if style.code {
                    continue;
                }
                style.font = style.font.or(defaults.font);
                style.color = style.color.or(defaults.color);
                if !heading {
                    style.size = style.size.or(defaults.size);
                }
            }
        }
        self
    }

    /// The body as email HTML.
    pub fn to_html(&self) -> String {
        document(&blocks_to_html(&self.blocks, 0))
    }

    /// How deep each line is quoted, for the text forms. A blank line
    /// between two quoted lines is part of the quote, even though the
    /// editor cannot mark an empty line and reads it back as unquoted.
    fn quote_depths(&self) -> Vec<u8> {
        let mut depths: Vec<u8> = Vec::with_capacity(self.blocks.len());
        for (index, block) in self.blocks.iter().enumerate() {
            let mut depth = block.quote;
            if block.is_blank() && block.kind == BlockKind::Paragraph {
                let before = depths.last().copied().unwrap_or(0);
                let after = self.blocks[index + 1..]
                    .iter()
                    .find(|b| !b.is_blank())
                    .map_or(0, |b| b.quote);
                depth = depth.max(before.min(after));
            }
            depths.push(depth);
        }
        depths
    }

    /// The depth of the blank line a table needs above it, when the line at
    /// `index` starts one right under other text: without it the row reads
    /// as more of a list item or a deeper quote. A table above closes itself.
    fn table_needs_blank(&self, index: usize, depths: &[u8]) -> Option<u8> {
        let above = index.checked_sub(1)?;
        let starts = self.blocks[index].kind == BlockKind::TableRow
            && self.blocks[above].kind != BlockKind::TableRow
            && !self.blocks[above].is_blank();
        starts.then(|| depths[index].min(depths[above]))
    }

    /// The body as plain text, for the part beside the HTML: no markers
    /// around the words, and every link's target spelled out.
    pub fn to_plain(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut number = 0;
        let mut before = 0;
        let depths = self.quote_depths();
        let widths = table_widths(&self.blocks);
        // The same closing blank the Markdown form needs: the plain part
        // is what a reply reads back, and a line written right after the
        // rows would parse back into one of them.
        let mut open_table: Option<u8> = None;
        for (index, (block, &depth)) in self.blocks.iter().zip(&depths).enumerate() {
            // A list in another quote starts over at 1.
            if block.kind == BlockKind::Numbered && depth == before {
                number += 1;
            } else {
                number = u32::from(block.kind == BlockKind::Numbered);
            }
            before = depth;
            let in_table = block.kind == BlockKind::TableRow && open_table == Some(depth);
            if let Some(d) = open_table.take().filter(|_| !in_table && !block.is_blank()) {
                out.push(marked(d, String::new()));
            }
            if let Some(at) = self.table_needs_blank(index, &depths) {
                out.push(marked(at, String::new()));
            }
            if block.kind == BlockKind::TableRow {
                open_table = Some(depth);
            }
            if block.kind == BlockKind::TableRow {
                let first = index == 0
                    || self.blocks[index - 1].kind != BlockKind::TableRow
                    || self.blocks[index - 1].quote != block.quote;
                let columns = widths[index].max(1);
                out.push(marked(depth, table_row_text(block, columns, false)));
                if first {
                    out.push(marked(depth, table_separator(&self.blocks, index, columns)));
                }
                continue;
            }
            let line: String = block.spans.iter().map(span_to_plain).collect();
            let line = match block.kind {
                BlockKind::Bullet => format!("- {line}"),
                BlockKind::Numbered => format!("{number}. {line}"),
                _ => line,
            };
            out.push(marked(depth, line));
        }
        out.join("\n").trim_end().to_string()
    }

    /// The body as Markdown, for a writer who switches to it and for the
    /// draft Gmail keeps.
    pub fn to_markdown(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut number = 0;
        let mut before = 0;
        // The depth of the code fence that is open, if one is.
        let mut fenced: Option<u8> = None;
        // The depth of an aligned line just written, which still needs the
        // blank line that ends its HTML block.
        let mut html_block: Option<u8> = None;
        let depths = self.quote_depths();
        let widths = table_widths(&self.blocks);
        // The depth of the table run just written, while it is open. A
        // non-blank line written right after a row reads back as one more
        // row of the table, whatever its depth, so the table is closed
        // with a blank line first.
        let mut open_table: Option<u8> = None;
        for (index, (block, &quote)) in self.blocks.iter().zip(&depths).enumerate() {
            let code = block.kind == BlockKind::Code;
            let in_table = block.kind == BlockKind::TableRow && open_table == Some(quote);
            if let Some(depth) = open_table.take().filter(|_| !in_table && !block.is_blank()) {
                out.push(marked(depth, String::new()));
            }
            if block.kind == BlockKind::TableRow {
                open_table = Some(quote);
            }
            // The blank that ends an HTML block serves a table too.
            let blanked = html_block.is_some();
            if let Some(depth) = html_block.take() {
                out.push(marked(depth, String::new()));
            }
            if fenced.is_some_and(|depth| !code || depth != quote) {
                out.push(marked(fenced.take().unwrap_or(0), "```".into()));
            }
            if let Some(at) = self.table_needs_blank(index, &depths).filter(|_| !blanked) {
                out.push(marked(at, String::new()));
            }
            if code && fenced.is_none() {
                out.push(marked(quote, "```".into()));
                fenced = Some(quote);
            }
            if block.kind == BlockKind::Numbered && quote == before {
                number += 1;
            } else {
                number = u32::from(block.kind == BlockKind::Numbered);
            }
            before = quote;
            if block.kind == BlockKind::TableRow {
                let first = index == 0
                    || self.blocks[index - 1].kind != BlockKind::TableRow
                    || self.blocks[index - 1].quote != block.quote;
                let columns = widths[index].max(1);
                out.push(marked(quote, table_row_text(block, columns, true)));
                if first {
                    out.push(marked(quote, table_separator(&self.blocks, index, columns)));
                }
                continue;
            }
            if code {
                out.push(marked(quote, block.text()));
                continue;
            }
            if block.align != Align::Left {
                // Markdown has no alignment mark, so the line goes as the
                // block HTML the HTML form writes, read back as such.
                out.push(marked(quote, aligned_to_markdown(block)));
                html_block = Some(quote);
                continue;
            }
            let body: String = block
                .spans
                .iter()
                .map(|span| match quote > 0 {
                    true => quoted_span_to_markdown(span),
                    false => span_to_markdown(span),
                })
                .collect();
            let line = match block.kind {
                BlockKind::Heading(level) => {
                    format!("{} {body}", "#".repeat(level.clamp(1, 3) as usize))
                }
                BlockKind::Bullet => format!("- {body}"),
                BlockKind::Numbered => format!("{number}. {body}"),
                BlockKind::Paragraph | BlockKind::Code | BlockKind::TableRow => body,
            };
            out.push(marked(quote, line));
        }
        if let Some(depth) = fenced {
            out.push(marked(depth, "```".into()));
        }
        out.join("\n")
    }

    /// Reads Markdown into blocks, which is what the Format Markdown
    /// command and every draft written as Markdown come in through.
    /// Nested lists flatten to one level.
    pub fn from_markdown(markdown: &str) -> RichBody {
        let markdown = &*widen_tables(markdown);
        let mut builder = Builder::default();
        let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
        for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
            if matches!(event, Event::Html(_)) {
                builder.blanks = blank_lines(&markdown[range.end..]);
            }
            builder.take(event);
        }
        builder.finish()
    }

    /// Reads email HTML back into blocks, which is how a draft saved in
    /// Gmail comes back as the writer left it.
    ///
    /// It knows the shape [`RichBody::to_html`] writes. Mail written
    /// anywhere else, such as Gmail's own composer, keeps its words and
    /// whatever styling it spells the same way, and markup this does not
    /// know becomes plain text rather than disappearing.
    pub fn from_html(html: &str) -> RichBody {
        let mut builder = HtmlBuilder::for_document(html);
        html::walk(html, |piece| match piece {
            Piece::Text(text) => builder.text(text),
            Piece::Tag(tag) => builder.tag(&tag),
        });
        builder.finish()
    }
}

/// A span inside a quote as Markdown. Text with no style, link or image
/// of its own is the sender's literal words rather than the writer's
/// markup, so what Markdown would read as syntax is escaped; the words a
/// sender wrote stay literal even when they spell markup or a table.
pub(crate) fn quoted_span_to_markdown(span: &Span) -> String {
    if span.style == Style::default() && span.link.is_none() && span.image.is_none() {
        let mut escaped = String::new();
        crate::compose::escape_words(&span.text, &mut escaped);
        return escaped;
    }
    span_to_markdown(span)
}

pub(crate) fn span_to_markdown(span: &Span) -> String {
    if let Some(src) = &span.image {
        return format!("![{}]({src})", span.text);
    }
    let mut text = span.text.clone();
    if text.is_empty() {
        return text;
    }
    // Markers sit inside the run, so leading and trailing spaces stay out.
    let head: String = text.chars().take_while(|c| c.is_whitespace()).collect();
    let tail: String = text
        .chars()
        .rev()
        .take_while(|c| c.is_whitespace())
        .collect();
    if head.len() + tail.len() >= text.len() {
        return text;
    }
    text = text[head.len()..text.len() - tail.len()].to_string();
    if span.style.code {
        text = format!("`{text}`");
    }
    if span.style.bold {
        text = format!("**{text}**");
    }
    if span.style.italic {
        text = format!("*{text}*");
    }
    if span.style.strike {
        text = format!("~~{text}~~");
    }
    // Markdown has no underline mark; inline HTML is the convention and
    // passes through to the HTML mail untouched.
    if span.style.underline {
        text = format!("<u>{text}</u>");
    }
    if let Some(css) = color_css(&span.style) {
        text = format!("<span style=\"{css}\">{text}</span>");
    }
    if let Some(url) = &span.link {
        text = format!("[{text}]({url})");
    }
    format!("{head}{text}{tail}")
}

/// The width of every table row's whole table, counting backward as well
/// as forward so a short row in the middle does not shrink the rows after
/// it. Rows are widest at their longest row, and missing end cells are
/// empty rather than gone.
fn table_widths(blocks: &[Block]) -> Vec<usize> {
    let mut widths = vec![0; blocks.len()];
    let mut index = blocks.len();
    while index > 0 {
        index -= 1;
        if blocks[index].kind != BlockKind::TableRow {
            continue;
        }
        let quote = blocks[index].quote;
        let mut start = index;
        while start > 0
            && blocks[start - 1].kind == BlockKind::TableRow
            && blocks[start - 1].quote == quote
        {
            start -= 1;
        }
        let width = blocks[start..=index]
            .iter()
            .map(|block| block.table_cells().len())
            .max()
            .unwrap_or(1)
            .max(1);
        widths[start..=index].fill(width);
        index = start;
    }
    widths
}

/// A cell's text for the pipe form. A pipe inside the text is escaped, or
/// it would look like the edge of the cell rather than part of it. Inside
/// a quote, plain text keeps every Markdown mark escaped: the writer cannot
/// mean marks there, but a sender can have written them.
fn table_cell_text(cell: &[Span], markdown: bool, quoted: bool) -> String {
    if markdown && quoted {
        return cell
            .iter()
            .map(|span| {
                if span.style == Style::default() && span.link.is_none() && span.image.is_none() {
                    // escape_words already escapes the pipes.
                    quoted_span_to_markdown(span)
                } else {
                    span_to_markdown(span).replace('|', "\\|")
                }
            })
            .collect();
    }
    let text: String = if markdown {
        cell.iter().map(span_to_markdown).collect()
    } else {
        cell.iter().map(span_to_plain).collect()
    };
    text.replace('|', "\\|")
}

/// One table row in pipe form, padded to the width of its table.
fn table_row_text(block: &Block, columns: usize, markdown: bool) -> String {
    let cells = block.table_cells();
    let text: Vec<String> = (0..columns)
        .map(|index| {
            cells.get(index).map_or_else(String::new, |cell| {
                table_cell_text(cell, markdown, block.quote > 0)
            })
        })
        .collect();
    format!("| {} |", text.join(" | "))
}

/// The separator line a Markdown table needs under its header, carrying
/// the column alignments the pipe form can spell. HTML can align one row
/// without the next, so the first alignment a column uses beyond the
/// default stands for the column here.
fn table_separator(blocks: &[Block], start: usize, columns: usize) -> String {
    let quote = blocks[start].quote;
    let mut alignments = vec![Align::Left; columns];
    for row in blocks[start..]
        .iter()
        .take_while(|block| block.kind == BlockKind::TableRow && block.quote == quote)
    {
        let Some(table) = &row.table else {
            continue;
        };
        for (index, align) in table.alignments.iter().enumerate().take(columns) {
            if alignments[index] == Align::Left && *align != Align::Left {
                alignments[index] = *align;
            }
        }
    }
    let marks: Vec<&str> = alignments
        .iter()
        .map(|align| match align {
            Align::Center => ":---:",
            Align::Right => "---:",
            Align::Left | Align::Justify => "---",
        })
        .collect();
    format!("| {} |", marks.join(" | "))
}

/// `markdown` with each table's header as wide as its widest row. The
/// parser drops the cells past the header, words the writer typed.
///
/// The parser says where each header and row lies, so one pass does it and
/// a line may end however the parser lets it. Widening adds empty cells to
/// every other row, and a sender's text can be quoted into a reply, so the
/// cells added to a message stay within half its length in bytes, about
/// what a table of that size could hold.
///
/// shortcut: a table past that budget keeps the parser's cut; show it as
/// text if someone ever writes one.
pub(crate) fn widen_tables(markdown: &str) -> Cow<'_, str> {
    let mut budget = markdown.len() / 2;
    let mut additions: Vec<(usize, String)> = Vec::new();
    let mut head = 0..0;
    let mut cells = Vec::new();
    let mut columns = 0;
    for (event, range) in Parser::new_ext(markdown, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(alignments)) => {
                columns = alignments.len();
                cells.clear();
            }
            Event::Start(tag @ (Tag::TableHead | Tag::TableRow)) => {
                let row = markdown[range.clone()].trim_end();
                cells.push(crate::compose::cells_in(row).unwrap_or(0));
                if tag == Tag::TableHead {
                    head = range;
                }
            }
            Event::End(TagEnd::Table) => {
                let widest = cells.iter().copied().max().unwrap_or(0);
                if widest <= columns {
                    continue;
                }
                let added = cells
                    .iter()
                    .fold(0, |sum: usize, row| sum.saturating_add(widest - row));
                let Some(left) = budget.checked_sub(added) else {
                    continue;
                };
                budget = left;
                // The delimiter is the line after the header's.
                let delimiter = markdown[head.end..]
                    .find(['\r', '\n'])
                    .map_or(markdown.len(), |at| head.end + at);
                for (start, end, cell) in [
                    (head.start, head.end, "  |"),
                    (head.end, delimiter, " --- |"),
                ] {
                    let row = markdown[start..end].trim_end();
                    let mut padding = String::new();
                    if !ends_with_pipe(row) {
                        padding.push_str(" |");
                    }
                    padding.push_str(&cell.repeat(widest - columns));
                    additions.push((start + row.len(), padding));
                }
            }
            _ => {}
        }
    }
    if additions.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let mut widened = String::new();
    let mut copied = 0;
    for (at, padding) in additions {
        widened.push_str(&markdown[copied..at]);
        widened.push_str(&padding);
        copied = at;
    }
    widened.push_str(&markdown[copied..]);
    Cow::Owned(widened)
}

/// Whether `row` ends with a pipe that closes a cell, not an escaped one.
fn ends_with_pipe(row: &str) -> bool {
    row.strip_suffix('|')
        .is_some_and(|rest| rest.chars().rev().take_while(|c| *c == '\\').count() % 2 == 0)
}

/// The CSS a run's font, size, color and highlight write, when it has any.
fn color_css(style: &Style) -> Option<String> {
    let rules: Vec<String> = [
        style.font.map(|f| format!("font-family:{}", f.css())),
        style.size.map(|pt| format!("font-size:{pt}pt")),
        style.color.map(|c| format!("color:{}", hex_color(c))),
        style
            .highlight
            .map(|c| format!("background-color:{}", hex_color(c))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!rules.is_empty()).then(|| rules.join(";"))
}

fn spans_to_html(spans: &[Span]) -> String {
    let mut out = String::new();
    for span in spans {
        if let Some(src) = &span.image {
            out.push_str(&format!(
                "<img style=\"{IMAGE}\" src=\"{}\" alt=\"{}\" />",
                escape(src),
                escape(&span.text)
            ));
            continue;
        }
        let mut text = escape(&span.text);
        if span.style.code {
            text = format!("<code style=\"{CODE}\">{text}</code>");
        }
        if span.style.bold {
            text = format!("<strong>{text}</strong>");
        }
        if span.style.italic {
            text = format!("<em>{text}</em>");
        }
        if span.style.strike {
            text = format!("<del>{text}</del>");
        }
        if span.style.underline {
            text = format!("<u>{text}</u>");
        }
        if let Some(css) = color_css(&span.style) {
            text = format!("<span style=\"{css}\">{text}</span>");
        }
        if let Some(url) = &span.link {
            text = format!("<a href=\"{}\">{text}</a>", escape(url));
        }
        out.push_str(&text);
    }
    out
}

/// Several lines inside one HTML block, separated by breaks.
fn lines_to_html(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|b| spans_to_html(&b.spans))
        .collect::<Vec<_>>()
        .join("<br />")
}

/// The depth a line gets, held at the most a block can store.
fn depth(quote: usize) -> u8 {
    u8::try_from(quote).unwrap_or(u8::MAX)
}

/// The quote marks that start a line `depth` quotes deep.
pub fn quote_marks(depth: u8) -> String {
    "> ".repeat(depth as usize)
}

/// `line` behind the marks of a quote `depth` deep, with no trailing space
/// left by an empty line.
fn marked(depth: u8, line: String) -> String {
    match depth {
        0 => line,
        depth => format!("{}{line}", quote_marks(depth))
            .trim_end()
            .to_string(),
    }
}

/// How many of `blocks`, which start with a line deeper than `depth`,
/// belong to that quote. A blank line between quoted paragraphs may sit
/// at a shallower depth, since the editor does not mark it, but it stays
/// inside the quote while quoted lines follow it, so a reply sends one
/// blockquote rather than one per paragraph.
fn quote_run(blocks: &[Block], depth: u8) -> usize {
    let mut end = 0;
    for (index, block) in blocks.iter().enumerate() {
        if block.quote > depth {
            end = index + 1;
        } else if !block.is_blank() {
            break;
        }
    }
    end
}

/// The HTML for `blocks`, whose lines are at least `depth` quotes deep:
/// the lines at that depth as their own blocks, and each deeper run
/// inside a blockquote of its own.
fn blocks_to_html(blocks: &[Block], depth: u8) -> String {
    let mut out = String::new();
    let mut rest = blocks;
    while let Some(first) = rest.first() {
        if first.quote > depth {
            let (inner, tail) = rest.split_at(quote_run(rest, depth));
            rest = tail;
            out.push_str(&format!("<blockquote dir=\"auto\" style=\"{QUOTE}\">"));
            out.push_str(&blocks_to_html(inner, depth + 1));
            out.push_str("</blockquote>");
            continue;
        }
        let kind = first.kind;
        let run = rest
            .iter()
            .take_while(|b| b.quote <= depth && b.kind == kind)
            .count();
        let (group, tail) = rest.split_at(run);
        rest = tail;
        match kind {
            BlockKind::Heading(level) => {
                for block in group {
                    let level = level.clamp(1, 3);
                    out.push_str(&format!(
                        "<h{level} dir=\"auto\" style=\"margin:0 0 0.5em{}\">{}</h{level}>",
                        align_style(block.align),
                        spans_to_html(&block.spans)
                    ));
                }
            }
            BlockKind::Bullet | BlockKind::Numbered => {
                let list = if kind == BlockKind::Bullet {
                    "ul"
                } else {
                    "ol"
                };
                out.push_str(&format!(
                    "<{list} style=\"margin:0 0 1em;padding-left:1.4em\">"
                ));
                for block in group {
                    match block.align {
                        Align::Left => out.push_str(&format!(
                            "<li dir=\"auto\">{}</li>",
                            spans_to_html(&block.spans)
                        )),
                        align => out.push_str(&format!(
                            "<li dir=\"auto\" style=\"text-align:{}\">{}</li>",
                            align.css(),
                            spans_to_html(&block.spans)
                        )),
                    }
                }
                out.push_str(&format!("</{list}>"));
            }
            BlockKind::Code => {
                // The words go in bare, and a picture as a picture.
                let line = |block: &Block| -> String {
                    let piece = |span: &Span| match span.image {
                        Some(_) => spans_to_html(std::slice::from_ref(span)),
                        None => escape(&span.text),
                    };
                    block.spans.iter().map(piece).collect()
                };
                let text: Vec<String> = group.iter().map(line).collect();
                out.push_str(&format!(
                    "<pre style=\"{PRE}\"><code>{}</code></pre>",
                    text.join("\n")
                ));
            }
            BlockKind::TableRow => {
                out.push_str(&format!("<table style=\"{TABLE}\">"));
                let columns = group
                    .iter()
                    .map(|block| block.table_cells().len())
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for block in group {
                    let cell_tag = if block.table_header() { "th" } else { "td" };
                    let cells = block.table_cells();
                    out.push_str("<tr>");
                    for index in 0..columns {
                        let empty: &[Span] = &[];
                        let cell = cells.get(index).map_or(empty, Vec::as_slice);
                        let align = block.table_align(index);
                        // Browsers centre th text; mail reads flush left
                        // unless the column says otherwise.
                        let css = match (cell_tag, align) {
                            ("th", Align::Left) => ";text-align:left".to_string(),
                            _ => align_style(align),
                        };
                        out.push_str(&format!(
                            "<{cell_tag} style=\"{CELL}{css}\">{}</{cell_tag}>",
                            spans_to_html(cell)
                        ));
                    }
                    out.push_str("</tr>");
                }
                out.push_str("</table>");
            }
            BlockKind::Paragraph => {
                // Blank lines end a paragraph; the rest join with breaks,
                // the way a single newline reads in any mail client. Lines
                // aligned differently share the paragraph's spacing, each
                // alignment in a div of its own.
                for run in split_on_blanks(group) {
                    if run.iter().all(|b| b.align == run[0].align) {
                        out.push_str(&format!(
                            "<p dir=\"auto\" style=\"{PARAGRAPH}{}\">{}</p>",
                            align_style(run[0].align),
                            lines_to_html(run)
                        ));
                        continue;
                    }
                    out.push_str(&format!("<div dir=\"auto\" style=\"{PARAGRAPH}\">"));
                    let mut rest = run;
                    while let Some(first) = rest.first() {
                        let same = rest.iter().take_while(|b| b.align == first.align).count();
                        let (part, tail) = rest.split_at(same);
                        rest = tail;
                        out.push_str(&format!(
                            "<div dir=\"auto\"{}>{}</div>",
                            match first.align {
                                Align::Left => String::new(),
                                align => format!(" style=\"text-align:{}\"", align.css()),
                            },
                            lines_to_html(part)
                        ));
                    }
                    out.push_str("</div>");
                }
            }
        }
    }
    out
}

/// Groups of lines with the blank ones between them dropped.
fn split_on_blanks(blocks: &[Block]) -> Vec<&[Block]> {
    blocks
        .split(|b| b.is_blank())
        .filter(|run| !run.is_empty())
        .collect()
}

/// An aligned line as one piece of block HTML, since Markdown has no
/// alignment mark of its own, the way it has no underline: read back as
/// HTML rather than printed literally.
fn aligned_to_markdown(block: &Block) -> String {
    let inner = spans_to_html(&block.spans);
    let css = block.align.css();
    match block.kind {
        BlockKind::Heading(level) => {
            let level = level.clamp(1, 3);
            format!("<h{level} dir=\"auto\" style=\"text-align:{css}\">{inner}</h{level}>")
        }
        BlockKind::Bullet => {
            format!("<ul><li dir=\"auto\" style=\"text-align:{css}\">{inner}</li></ul>")
        }
        BlockKind::Numbered => {
            format!("<ol><li dir=\"auto\" style=\"text-align:{css}\">{inner}</li></ol>")
        }
        _ => format!("<p dir=\"auto\" style=\"text-align:{css}\">{inner}</p>"),
    }
}

/// The CSS a line's alignment adds to its block's style: nothing for the
/// default left, so a body that never aligned anything writes exactly the
/// HTML it always did.
fn align_style(align: Align) -> String {
    match align {
        Align::Left => String::new(),
        align => format!(";text-align:{}", align.css()),
    }
}

/// How many lines at the start of `rest` are empty, quote marks aside.
fn blank_lines(rest: &str) -> usize {
    rest.lines()
        .take_while(|line| line.trim_start_matches(['>', ' ']).is_empty())
        .count()
}

/// Builds blocks from Markdown events.
#[derive(Default)]
struct Builder {
    body: RichBody,
    spans: Vec<Span>,
    style: Style,
    link: Option<String>,
    /// The inline look each open inline `<span>` set aside, outermost
    /// first, so a close gives the outer one back.
    colors: Vec<Inline>,
    /// The list kinds we are inside, innermost last.
    lists: Vec<BlockKind>,
    /// How many blockquotes we are inside. Wide because a sender controls
    /// the nesting and a counter that saturates would fail open: back at
    /// zero inside live quotes, an image there would be fetched.
    quote: usize,
    /// The heading level or code block we are inside.
    block: Option<BlockKind>,
    open: bool,
    /// The blank lines that follow the HTML block being read.
    blanks: usize,
    /// The column alignments of the table being read.
    table_alignments: Vec<Align>,
    /// The cells of the table row being read so far.
    row_cells: Vec<Vec<Span>>,
    /// Whether the table row being read is the header.
    row_header: bool,
    /// Whether a table cell is open.
    in_cell: bool,
}

impl Builder {
    fn depth(&self) -> u8 {
        depth(self.quote)
    }

    fn kind(&self) -> BlockKind {
        if let Some(kind) = self.block {
            return kind;
        }
        if let Some(list) = self.lists.last() {
            return *list;
        }
        BlockKind::Paragraph
    }

    fn push(&mut self, text: &str) {
        let span = Span {
            text: text.to_string(),
            style: self.style,
            link: self.link.clone(),
            image: None,
        };
        match self.spans.last_mut() {
            Some(last)
                if last.style == span.style && last.link == span.link && last.image.is_none() =>
            {
                last.text.push_str(text)
            }
            _ => self.spans.push(span),
        }
    }

    /// Ends the line being built.
    fn line(&mut self) {
        let kind = self.kind();
        let spans = std::mem::take(&mut self.spans);
        if spans.is_empty() && !self.open {
            return;
        }
        self.body.blocks.push(Block {
            kind,
            quote: self.depth(),
            align: Align::Left,
            spans,
            table: None,
        });
    }

    /// A blank line between blocks, unless one is already there. A blank
    /// line is never quoted itself: the editor cannot mark an empty line,
    /// and the writers put it inside the quote when quoted lines sit on
    /// both sides of it.
    fn gap(&mut self) {
        if self
            .body
            .blocks
            .last()
            .is_some_and(|b| b.kind == BlockKind::Paragraph && b.is_blank())
        {
            return;
        }
        if !self.body.blocks.is_empty() {
            self.body.blocks.push(Block::default());
        }
    }

    /// Starts a table row, empty until its cells close.
    fn start_row(&mut self, header: bool) {
        self.row_cells.clear();
        self.row_header = header;
    }

    /// Starts one table cell. Text outside cells inside table markup is
    /// only whitespace in well-formed Markdown, so what is already here
    /// does not belong to the row.
    fn start_cell(&mut self) {
        self.spans.clear();
        self.in_cell = true;
    }

    /// Ends the open table cell, keeping its column's alignment beside
    /// the row rather than copying it into the text.
    fn end_cell(&mut self) {
        if !self.in_cell {
            return;
        }
        self.row_cells.push(std::mem::take(&mut self.spans));
        self.in_cell = false;
    }

    /// Ends the open table row, empty rows included when they carry cells.
    fn end_row(&mut self) {
        self.end_cell();
        if self.row_cells.is_empty() {
            return;
        }
        let row = Block::table_row(
            &self.row_cells,
            self.row_header,
            self.table_alignments.clone(),
        )
        .quoted(self.depth());
        self.body.blocks.push(row);
        self.row_cells.clear();
    }

    fn take(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::Paragraph) | Event::Start(Tag::Item) => self.open = true,
            Event::End(TagEnd::Paragraph) => {
                self.line();
                self.open = false;
                if self.lists.is_empty() {
                    self.gap();
                }
            }
            Event::End(TagEnd::Item) => {
                if !self.spans.is_empty() || self.open {
                    self.line();
                }
                self.open = false;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                self.block = Some(BlockKind::Heading(match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                }));
                self.open = true;
            }
            Event::End(TagEnd::Heading(_)) => {
                self.line();
                self.open = false;
                self.block = None;
                self.gap();
            }
            Event::Start(Tag::List(start)) => {
                self.lists.push(match start {
                    Some(_) => BlockKind::Numbered,
                    None => BlockKind::Bullet,
                });
            }
            Event::End(TagEnd::List(_)) => {
                self.lists.pop();
                if self.lists.is_empty() {
                    self.gap();
                }
            }
            Event::Start(Tag::BlockQuote(_)) => self.quote = self.quote.saturating_add(1),
            Event::End(TagEnd::BlockQuote(_)) => {
                self.quote = self.quote.saturating_sub(1);
                self.gap();
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_) | CodeBlockKind::Indented)) => {
                self.block = Some(BlockKind::Code);
                self.open = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                if !self.spans.is_empty() || self.open {
                    self.line();
                }
                self.open = false;
                self.block = None;
                self.gap();
            }
            Event::Start(Tag::Strong) => self.style.bold = true,
            Event::End(TagEnd::Strong) => self.style.bold = false,
            Event::Start(Tag::Emphasis) => self.style.italic = true,
            Event::End(TagEnd::Emphasis) => self.style.italic = false,
            Event::Start(Tag::Strikethrough) => self.style.strike = true,
            Event::End(TagEnd::Strikethrough) => self.style.strike = false,
            Event::Start(Tag::Link { dest_url, .. }) => self.link = Some(dest_url.to_string()),
            Event::End(TagEnd::Link) => self.link = None,
            Event::Start(Tag::Image { dest_url, .. }) => {
                self.spans.push(Span::image("", dest_url.to_string()));
            }
            Event::End(TagEnd::Image) => {}
            Event::Text(text) => {
                // Inside an image, the text is its alt text.
                if let Some(last) = self.spans.last_mut()
                    && last.image.is_some()
                    && last.text.is_empty()
                {
                    last.text = text.to_string();
                    return;
                }
                // A fenced block's text ends in a newline that closes it,
                // not a line of its own.
                let text = match self.block {
                    Some(BlockKind::Code) => text.strip_suffix('\n').unwrap_or(&text).to_string(),
                    _ => text.to_string(),
                };
                let mut lines = text.split('\n').peekable();
                while let Some(line) = lines.next() {
                    self.push(line);
                    if lines.peek().is_some() {
                        self.line();
                    }
                }
            }
            Event::Code(text) => {
                let was = self.style.code;
                self.style.code = true;
                self.push(&text);
                self.style.code = was;
            }
            Event::SoftBreak | Event::HardBreak => self.line(),
            Event::Rule => {
                self.line();
                self.body
                    .blocks
                    .push(Block::new(BlockKind::Paragraph, vec![Span::plain("———")]));
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                // Markdown has no underline mark, so the writer uses inline
                // HTML for it; read the tag back instead of printing it.
                let tag = text.trim();
                if tag.eq_ignore_ascii_case("<u>") {
                    self.style.underline = true;
                } else if tag.eq_ignore_ascii_case("</u>") {
                    self.style.underline = false;
                } else if tag.eq_ignore_ascii_case("</span>") {
                    if let Some(before) = self.colors.pop() {
                        self.style.color = before.color;
                        self.style.highlight = before.highlight;
                        self.style.font = before.font;
                        self.style.size = before.size;
                    }
                } else if let Some(inner) = tag
                    .strip_prefix("<span style=\"")
                    .and_then(|rest| rest.strip_suffix("\">"))
                {
                    // Markdown has no color mark either; the writer uses
                    // inline HTML for it, read back rather than printed.
                    let style = &mut self.style;
                    self.colors.push(Inline {
                        color: style.color,
                        highlight: style.highlight,
                        font: style.font,
                        size: style.size,
                    });
                    let set = css_inline(inner);
                    style.color = set.color.or(style.color);
                    style.highlight = set.highlight.or(style.highlight);
                    style.font = set.font.or(style.font);
                    style.size = set.size.or(style.size);
                } else if let Some(blocks) = aligned_html(tag) {
                    self.line();
                    self.open = false;
                    for mut block in blocks {
                        block.quote = self.depth();
                        self.body.blocks.push(block);
                    }
                    // The writer ends the block with one blank line of its
                    // own; any more is a blank line the writer had.
                    if self.blanks > 1 {
                        self.gap();
                    }
                } else {
                    self.push(&text);
                }
            }
            Event::Start(Tag::Table(alignments)) => {
                // A tight list item's words run up to its table with no
                // break between.
                if !self.spans.is_empty() {
                    self.line();
                    self.open = false;
                }
                self.table_alignments = alignments
                    .iter()
                    .map(|alignment| match alignment {
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::Right,
                        Alignment::None | Alignment::Left => Align::Left,
                    })
                    .collect();
            }
            Event::Start(Tag::TableHead) => self.start_row(true),
            Event::End(TagEnd::TableHead) => self.end_row(),
            Event::Start(Tag::TableRow) => self.start_row(false),
            Event::End(TagEnd::TableRow) => self.end_row(),
            Event::Start(Tag::TableCell) => self.start_cell(),
            Event::End(TagEnd::TableCell) => self.end_cell(),
            Event::End(TagEnd::Table) => {
                self.table_alignments.clear();
                self.gap();
            }
            _ => {}
        }
    }

    fn finish(mut self) -> RichBody {
        self.line();
        while self
            .body
            .blocks
            .last()
            .is_some_and(|b| b.kind == BlockKind::Paragraph && b.is_blank())
        {
            self.body.blocks.pop();
        }
        self.body
    }
}

/// What a tag opens, for the tags that hold lines of their own.
fn container(name: &str) -> Option<BlockKind> {
    Some(match name {
        "ul" => BlockKind::Bullet,
        "ol" => BlockKind::Numbered,
        "pre" => BlockKind::Code,
        _ => return None,
    })
}

/// The look an inline element gives its text; each part may be unset.
#[derive(Clone, Copy, Default)]
struct Inline {
    color: Option<[u8; 3]>,
    highlight: Option<[u8; 3]>,
    font: Option<Font>,
    size: Option<u8>,
}

/// What an open inline element sets, keyed by its tag's name so a
/// close pops its own open even when the markup nests badly.
type ColorFrame = (String, Inline);

/// The alignment an open block element sets, and whether it is a spaced div.
type AlignFrame = (String, Align, bool);

/// An open inline element's bold and italic, where it sets them.
type FaceFrame = (String, Option<bool>, Option<bool>);

/// A CSS color as red, green and blue: a hex `#rgb` or `#rrggbb`, an
/// `rgb()` or `rgba()`, or one of the sixteen names HTML has always
/// known. Anything else reads as no color, since a sender's sheet can
/// hold any nonsense.
pub fn parse_color(value: &str) -> Option<[u8; 3]> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        // The slices below cut at byte offsets, which panic inside a
        // multi-byte character.
        if !hex.is_ascii() {
            return None;
        }
        let byte = |pair: &str| u8::from_str_radix(pair, 16).ok();
        return match hex.len() {
            3 => Some([
                byte(&hex[0..1].repeat(2))?,
                byte(&hex[1..2].repeat(2))?,
                byte(&hex[2..3].repeat(2))?,
            ]),
            6 => Some([byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?]),
            _ => None,
        };
    }
    if let Some(inner) = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = inner.split(',').map(|part| part.trim().parse::<u8>().ok());
        return Some([parts.next()??, parts.next()??, parts.next()??]);
    }
    Some(match value.as_str() {
        "black" => [0x00, 0x00, 0x00],
        "silver" => [0xc0, 0xc0, 0xc0],
        "gray" | "grey" => [0x80, 0x80, 0x80],
        "white" => [0xff, 0xff, 0xff],
        "maroon" => [0x80, 0x00, 0x00],
        "red" => [0xff, 0x00, 0x00],
        "purple" => [0x80, 0x00, 0x80],
        "fuchsia" | "magenta" => [0xff, 0x00, 0xff],
        "green" => [0x00, 0x80, 0x00],
        "lime" => [0x00, 0xff, 0x00],
        "olive" => [0x80, 0x80, 0x00],
        "yellow" => [0xff, 0xff, 0x00],
        "navy" => [0x00, 0x00, 0x80],
        "blue" => [0x00, 0x00, 0xff],
        "teal" => [0x00, 0x80, 0x80],
        "aqua" | "cyan" => [0x00, 0xff, 0xff],
        "orange" => [0xff, 0xa5, 0x00],
        _ => return None,
    })
}

/// `color` the way the HTML and the tags spell it, `#rrggbb`.
pub fn hex_color(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

/// The size in points a `font-size` value names: whole points, or pixels
/// at 3 points to 4 pixels. Anything else (em, keywords) reads as none.
fn parse_size(value: &str) -> Option<u8> {
    let value = value.trim().to_ascii_lowercase();
    let (number, px) = match value.strip_suffix("pt") {
        Some(n) => (n, false),
        None => (value.strip_suffix("px")?, true),
    };
    let number: f32 = number.trim().parse().ok()?;
    let pt = if px { number * 0.75 } else { number };
    (1.0..=200.0).contains(&pt).then(|| pt.round() as u8)
}

/// What CSS rules give the text: `color`, `background-color` or a color
/// in `background`, `font-family` and `font-size`.
fn css_inline(style: &str) -> Inline {
    let mut colors = Inline::default();
    for rule in style.split(';') {
        let mut parts = rule.splitn(2, ':');
        let (Some(prop), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let prop = prop.trim().to_ascii_lowercase();
        if prop == "color" && colors.color.is_none() {
            colors.color = parse_color(value);
        } else if prop == "background-color" && colors.highlight.is_none() {
            colors.highlight = parse_color(value);
        } else if prop == "background" && colors.highlight.is_none() {
            colors.highlight = value.split_whitespace().find_map(parse_color);
        } else if prop == "font-family" && colors.font.is_none() {
            colors.font = Font::from_css(value);
        } else if prop == "font-size" && colors.size.is_none() {
            colors.size = parse_size(value);
        }
    }
    colors
}

/// The look a `style` attribute gives the text, when it names any.
fn style_inline(tag: &HtmlTag<'_>) -> Inline {
    attribute(tag, "style").map_or_else(Inline::default, |style| css_inline(&style))
}

/// Whether a `style` attribute makes text bold and italic, when it says.
/// Browsers and office suites copy bold as `font-weight: 700` on a span,
/// and Google Docs wraps a whole copy in `<b style="font-weight:normal">`.
fn style_faces(tag: &HtmlTag<'_>) -> (Option<bool>, Option<bool>) {
    let mut faces = (None, None);
    let Some(style) = attribute(tag, "style") else {
        return faces;
    };
    for rule in style.split(';') {
        let mut parts = rule.splitn(2, ':');
        let (Some(prop), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        // `font-weight:700 !important` is still 700.
        let value = value.trim().to_ascii_lowercase();
        let value = value.strip_suffix("!important").unwrap_or(&value).trim();
        match prop.trim().to_ascii_lowercase().as_str() {
            "font-weight" => {
                faces.0 = match value {
                    "bold" | "bolder" => Some(true),
                    "normal" | "lighter" => Some(false),
                    number => number.parse::<u16>().ok().map(|weight| weight >= 600),
                }
            }
            "font-style" => {
                faces.1 = match value {
                    "italic" | "oblique" => Some(true),
                    "normal" => Some(false),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    faces
}

/// The alignment a block tag asks for, from `text-align` in its inline
/// style or from the legacy `align` attribute mail still carries.
fn text_align(tag: &HtmlTag<'_>) -> Option<Align> {
    if let Some(style) = attribute(tag, "style") {
        for rule in style.split(';') {
            let mut parts = rule.splitn(2, ':');
            if let (Some(prop), Some(value)) = (parts.next(), parts.next())
                && prop.trim().eq_ignore_ascii_case("text-align")
                && let Some(align) = parse_align(value.trim())
            {
                return Some(align);
            }
        }
    }
    attribute(tag, "align").and_then(|align| parse_align(align.trim()))
}

/// The blocks a piece of aligned block HTML holds: the shape
/// [`RichBody::to_markdown`] writes for an aligned line, read back rather
/// than printed as the literal tag.
fn aligned_html(text: &str) -> Option<Vec<Block>> {
    let starts = ["<p ", "<h1 ", "<h2 ", "<h3 ", "<ul", "<ol"];
    if !starts.iter().any(|start| text.starts_with(start)) || !text.contains("text-align") {
        return None;
    }
    let mut builder = HtmlBuilder::default();
    html::walk(text, |piece| match piece {
        Piece::Text(text) => builder.text(text),
        Piece::Tag(tag) => builder.tag(&tag),
    });
    let body = builder.finish();
    if body.blocks.iter().any(|block| block.align != Align::Left) {
        Some(body.blocks)
    } else {
        None
    }
}

fn parse_align(value: &str) -> Option<Align> {
    Some(match value.to_ascii_lowercase().as_str() {
        "left" => Align::Left,
        "center" => Align::Center,
        "right" => Align::Right,
        "justify" => Align::Justify,
        _ => return None,
    })
}

/// Tags that end the line they sit on.
fn breaks_line(name: &str) -> bool {
    matches!(
        name,
        "p" | "div" | "li" | "tr" | "td" | "table" | "section" | "article" | "hr" | "dt" | "dd"
    ) || heading_level(name).is_some()
        || container(name).is_some()
        || name == "blockquote"
}

fn heading_level(name: &str) -> Option<u8> {
    match name {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" | "h4" | "h5" | "h6" => Some(3),
        _ => None,
    }
}

/// The value of `wanted` on `tag`, when it has one worth reading.
fn attribute(tag: &HtmlTag<'_>, wanted: &str) -> Option<String> {
    tag.attribute(wanted)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(String::from)
}

/// One more level deep, or one less.
fn step(depth: usize, back: bool) -> usize {
    match back {
        true => depth.saturating_sub(1),
        false => depth + 1,
    }
}

/// Drops the whitespace at a cell's edges, which HTML itself collapses
/// away at those edges, without touching the spaces inside it.
fn trim_spans(spans: &mut [Span]) {
    if let Some(first) = spans.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = spans.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
}

/// What the tokenizer says about one table while [`html_table_choices`]
/// decides whether its rows can be represented without losing cells.
#[derive(Default)]
struct TableScan {
    spanning: bool,
    presentation: bool,
    header: bool,
    bordered: bool,
    complex: bool,
    row_open: bool,
    row_cells: usize,
    row_all_th: bool,
    cell_open: bool,
    cell_blocks: usize,
    /// Whether a cell holds another table, which is how pages are laid out.
    nests: bool,
    rows: usize,
    cells: usize,
    widest: usize,
}

/// How many empty cells the tables of one message may gain when short rows
/// are padded out, so that a small mail cannot grow with the square of its
/// size. Cells the sender wrote do not count.
pub(crate) const PADDED_CELLS: usize = 1 << 14;

impl TableScan {
    fn finish_row(&mut self) {
        if self.row_open && self.row_cells > 0 {
            self.header |= self.row_all_th;
            self.rows += 1;
            self.cells += self.row_cells;
            self.widest = self.widest.max(self.row_cells);
        }
        self.row_open = false;
        self.row_cells = 0;
        self.row_all_th = true;
        self.cell_open = false;
    }

    fn start_row(&mut self) {
        self.finish_row();
        self.row_open = true;
    }

    fn accepted(&self) -> bool {
        // A table reads as rows when it is meant as a data table, which a
        // header row or a visible border says. Without that sign it is how
        // the page is arranged, not data: a signature or a footer link grid.
        // A header row is sign enough to flatten a cell that holds more than
        // one line; a border alone is not.
        !self.spanning
            && !self.presentation
            && !self.nests
            && (self.header || (self.bordered && !self.complex))
    }
}

/// Whether a tag inside a cell is content the single-line row model cannot
/// represent faithfully, which a table without a header row is refused for.
/// Structural table tags are not content; a nested table itself is, and a
/// line break is, since a cell is one line. One wrapping `<p>` or `<div>`
/// is not: it carries no shape of its own, and real tables often wrap every
/// cell in one. A second block would run into the first's line, so two are
/// complex.
fn complex_table_content(name: &str) -> bool {
    if matches!(name, "br" | "table") {
        return true;
    }
    if matches!(
        name,
        "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" | "colgroup" | "col" | "p" | "div"
    ) {
        return false;
    }
    breaks_line(name)
}

/// Whether a style attribute draws a visible border: some border property
/// with a line style in it and a width that is not zero. `border:none` and
/// `border:0` draw nothing, and neither does a width without a style, since
/// the initial style is none.
fn visible_border(style: &str) -> bool {
    const STYLES: [&str; 8] = [
        "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
    ];
    let declarations: Vec<(String, String)> = style
        .split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .map(|(property, value)| {
            // A color function's numbers are not widths.
            let mut depth = 0_u32;
            let value = value
                .chars()
                .filter(|ch| {
                    match ch {
                        '(' => depth += 1,
                        ')' => depth = depth.saturating_sub(1),
                        _ => return depth == 0,
                    }
                    false
                })
                .collect::<String>();
            (
                property.trim().to_ascii_lowercase(),
                value.to_ascii_lowercase(),
            )
        })
        .filter(|(property, _)| {
            property.starts_with("border") && !property.starts_with("border-image")
        })
        .collect();
    // Whether the lengths in a value, when it has any, are all zero.
    let zero = |value: &str| {
        let mut lengths = value
            .split_whitespace()
            .filter(|word| word.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.'))
            .peekable();
        lengths.peek().is_some()
            && lengths.all(|word| !word.bytes().any(|b| matches!(b, b'1'..=b'9')))
    };
    let no_width = declarations
        .iter()
        .any(|(property, value)| property == "border-width" && zero(value));
    declarations.iter().any(|(property, value)| {
        !zero(value)
            && !(no_width && property.ends_with("-style"))
            && value
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| STYLES.contains(&word))
    })
}

/// One boolean for each outer `<table>` in document order: whether the row
/// reader may represent it. Tables with spans or an explicit presentation
/// role stay legacy markup, and so do tables that hold another table and
/// tables past [`PADDED_CELLS`]. Without
/// a genuine all-header row a table needs a visible border, and cells with
/// no breaks, lists, headings, second blocks or nested tables.
fn html_table_choices(html: &str) -> Vec<bool> {
    let mut choices = Vec::new();
    let mut padding_left = PADDED_CELLS;
    let mut choose = |scan: &TableScan| {
        let padding = scan.rows.saturating_mul(scan.widest) - scan.cells;
        let chosen = scan.accepted() && padding <= padding_left;
        if chosen {
            padding_left -= padding;
        }
        chosen
    };
    let mut scans: Vec<TableScan> = Vec::new();
    let mut hidden: Option<String> = None;
    html::walk(html, |piece| {
        let Piece::Tag(tag) = piece else {
            return;
        };
        let (name, closing) = (tag.name, tag.closing);
        if let Some(open) = hidden.clone() {
            // Match HtmlBuilder: a browser ends the head at the body.
            if open == "head" && name == "body" && !closing {
                hidden = None;
            } else {
                if closing && open == name {
                    hidden = None;
                }
                return;
            }
        }
        if matches!(name, "style" | "script" | "head" | "title" | "noscript") && !closing {
            hidden = Some(name.to_string());
            return;
        }
        if !closing && scans.first().is_some_and(|scan| scan.cell_open) {
            scans[0].nests |= name == "table";
            if complex_table_content(name) {
                if let Some(outer) = scans.first_mut() {
                    outer.complex = true;
                }
            } else if matches!(name, "p" | "div")
                && let Some(outer) = scans.first_mut()
            {
                outer.cell_blocks += 1;
                if outer.cell_blocks > 1 {
                    outer.complex = true;
                }
            }
        }
        match name {
            "table" if !closing => {
                let presentation = attribute(&tag, "role").is_some_and(|role| {
                    role.eq_ignore_ascii_case("presentation") || role.eq_ignore_ascii_case("none")
                });
                // As a browser reads it: the leading number, and one pixel
                // when there is none, as in a bare `<table border>`.
                let bordered = tag.attribute("border").is_some_and(|value| {
                    let digits: String = value
                        .trim()
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    digits.is_empty() || digits.bytes().any(|digit| digit != b'0')
                }) || attribute(&tag, "style")
                    .is_some_and(|style| visible_border(&style));
                scans.push(TableScan {
                    presentation,
                    bordered,
                    ..TableScan::default()
                });
            }
            "table" => {
                if scans.is_empty() {
                    return;
                }
                let outermost = scans.len() == 1;
                if outermost {
                    scans[0].finish_row();
                }
                let finished = scans.pop().expect("the depth was just checked");
                if outermost {
                    choices.push(choose(&finished));
                }
            }
            "tr" if !closing && scans.len() == 1 => scans[0].start_row(),
            "tr" if closing && scans.len() == 1 => scans[0].finish_row(),
            "td" | "th" if !closing && !scans.is_empty() => {
                // A span of one spans nothing, whatever the generator meant.
                let spanning =
                    |name: &str| tag.attribute(name).is_some_and(|value| value.trim() != "1");
                if spanning("rowspan") || spanning("colspan") {
                    scans[0].spanning = true;
                }
                if scans.len() == 1 {
                    if !scans[0].row_open {
                        scans[0].start_row();
                    }
                    scans[0].row_cells += 1;
                    scans[0].row_all_th &= name == "th";
                    scans[0].cell_blocks = 0;
                    if let Some(style) = attribute(&tag, "style")
                        && visible_border(&style)
                    {
                        scans[0].bordered = true;
                    }
                }
                if let Some(table) = scans.last_mut() {
                    table.cell_open = true;
                }
            }
            "td" | "th" if closing => {
                if let Some(table) = scans.last_mut() {
                    table.cell_open = false;
                }
            }
            _ => {}
        }
    });
    if !scans.is_empty() {
        scans[0].finish_row();
        choices.push(choose(&scans[0]));
    }
    choices
}

/// The table being read from HTML. Rows go out one at a time, so the
/// reader holds only the row and cell currently open; a nested table is
/// flattened into the cell it sits in rather than mistaken for the outer
/// one's rows.
#[derive(Default)]
struct TableRead {
    nested: usize,
    row_open: bool,
    row_header: bool,
    row_cells: Vec<Vec<Span>>,
    row_alignments: Vec<Align>,
    cell_open: bool,
    cell_align: Align,
}

/// Builds blocks from HTML tags and the text between them.
#[derive(Default)]
struct HtmlBuilder {
    body: RichBody,
    spans: Vec<Span>,
    /// How deep we are inside each style, since tags nest.
    bold: usize,
    italic: usize,
    strike: usize,
    underline: usize,
    code: usize,
    links: Vec<String>,
    /// The lists and code blocks we are inside, innermost last.
    open: Vec<BlockKind>,
    /// How many blockquotes we are inside. Wide because a sender controls
    /// the nesting and a counter that saturates would fail open: back at
    /// zero inside live quotes, an image there would be fetched.
    quote: usize,
    heading: Option<u8>,
    /// Inside `<pre>`, where the spaces and the line breaks are the text.
    pre: usize,
    /// The alignment each open block element sets, innermost last, keyed
    /// by its tag's name so a close pops its own open even when a tag such
    /// as `<hr>` never closes. The flag marks the paragraph spacing the
    /// writer gives a div, which reads back as a blank line when it closes.
    aligns: Vec<AlignFrame>,
    /// The color and highlight each open inline element sets, innermost
    /// last, keyed by its tag's name so a close pops its own open even
    /// when the markup nests badly.
    colors: Vec<ColorFrame>,
    /// Bold and italic as each open inline element sets them, innermost
    /// last, keyed by its tag's name like `colors`. `<b>` and `<em>` say
    /// yes, and a `style` with `font-weight` or `font-style` says yes or
    /// no, as text copied from a browser or an office suite spells it.
    faces: Vec<FaceFrame>,
    /// A tag whose content the reader never sees, such as `<style>`.
    hidden: Option<String>,
    /// The table whose rows are being read, when one is open.
    table: Option<TableRead>,
    /// Whether each outer table may become rows, in document order.
    table_choices: Vec<bool>,
    next_table_choice: usize,
    /// Tables being read by the pre-table legacy handling, nested ones
    /// included, so a table inside rejected layout markup cannot reappear
    /// as rows.
    legacy_tables: usize,
}

impl HtmlBuilder {
    fn for_document(html: &str) -> HtmlBuilder {
        HtmlBuilder {
            table_choices: html_table_choices(html),
            ..HtmlBuilder::default()
        }
    }

    fn depth(&self) -> u8 {
        depth(self.quote)
    }

    fn kind(&self) -> BlockKind {
        if let Some(level) = self.heading {
            return BlockKind::Heading(level);
        }
        self.open.last().copied().unwrap_or(BlockKind::Paragraph)
    }

    fn style(&self) -> Style {
        let bold = self.faces.iter().rev().find_map(|(_, bold, _)| *bold);
        let italic = self.faces.iter().rev().find_map(|(_, _, italic)| *italic);
        Style {
            bold: bold.unwrap_or(self.bold > 0),
            italic: italic.unwrap_or(self.italic > 0),
            strike: self.strike > 0,
            underline: self.underline > 0,
            code: self.code > 0 && self.pre == 0,
            color: self.colors.iter().rev().find_map(|(_, i)| i.color),
            highlight: self.colors.iter().rev().find_map(|(_, i)| i.highlight),
            font: self.colors.iter().rev().find_map(|(_, i)| i.font),
            size: self.colors.iter().rev().find_map(|(_, i)| i.size),
        }
    }

    fn ends_with_space(&self) -> bool {
        self.spans
            .last()
            .is_some_and(|span| span.text.ends_with(' '))
    }

    fn push(&mut self, text: &str) {
        let span = Span {
            text: text.to_string(),
            style: self.style(),
            link: self.links.last().cloned(),
            image: None,
        };
        match self.spans.last_mut() {
            Some(last)
                if last.style == span.style && last.link == span.link && last.image.is_none() =>
            {
                last.text.push_str(text)
            }
            _ => self.spans.push(span),
        }
    }

    /// Ends the line being built. Inside `<pre>` a blank line is a line.
    /// Inside a table cell a line break cannot end the row's only line.
    fn line(&mut self) {
        if self.in_cell() || (self.spans.is_empty() && self.pre == 0) {
            return;
        }
        let kind = self.kind();
        let spans = std::mem::take(&mut self.spans);
        self.body.blocks.push(Block {
            kind,
            quote: self.depth(),
            align: self
                .aligns
                .last()
                .map(|(_, align, _)| *align)
                .unwrap_or_default(),
            spans,
            table: None,
        });
    }

    /// A blank line between blocks, unless one is already there.
    fn gap(&mut self) {
        if self.table.is_some() || !self.open.is_empty() || self.body.blocks.is_empty() {
            return;
        }
        if self
            .body
            .blocks
            .last()
            .is_some_and(|b| b.kind == BlockKind::Paragraph && b.spans.is_empty())
        {
            return;
        }
        self.body.blocks.push(Block::default());
    }

    /// Whether the text being read belongs to a table cell.
    fn in_cell(&self) -> bool {
        self.table.as_ref().is_some_and(|table| table.cell_open)
    }

    /// Starts a table row, closing a malformed open one first.
    fn start_row(&mut self) {
        if self.table.as_ref().is_none_or(|table| table.nested > 0) {
            return;
        }
        if self.table.as_ref().is_some_and(|table| table.cell_open) {
            self.close_cell();
        }
        if self.table.as_ref().is_some_and(|table| table.row_open) {
            self.close_row();
        }
        // A caption, or stray words between two rows, is a line of its own.
        // In `<pre>` a line may be empty, which would part the rows.
        if !self.spans.is_empty() {
            self.line();
        }
        if let Some(table) = self.table.as_mut() {
            table.row_open = true;
            table.row_header = true;
            table.row_cells.clear();
            table.row_alignments.clear();
        }
    }

    /// Starts a table cell. Text directly inside malformed table markup
    /// stays where it is and becomes part of the cell rather than being
    /// dropped.
    fn start_cell(&mut self, header: bool, align: Align) {
        if self.table.as_ref().is_none_or(|table| table.nested > 0) {
            return;
        }
        if self.table.as_ref().is_some_and(|table| table.cell_open) {
            self.close_cell();
        }
        if self.table.as_ref().is_some_and(|table| !table.row_open) {
            self.start_row();
        }
        if let Some(table) = self.table.as_mut() {
            table.cell_open = true;
            table.cell_align = align;
            table.row_header &= header;
        }
    }

    /// Ends the open table cell, empty cells included.
    fn close_cell(&mut self) {
        if !self.in_cell() {
            return;
        }
        let mut spans = std::mem::take(&mut self.spans);
        trim_spans(&mut spans);
        if let Some(table) = self.table.as_mut() {
            table.row_cells.push(spans);
            table.row_alignments.push(table.cell_align);
            table.cell_open = false;
            table.cell_align = Align::Left;
        }
    }

    /// Ends the open table row and puts it out as one block.
    fn close_row(&mut self) {
        self.close_cell();
        let depth = self.depth();
        let Some(table) = self.table.as_mut() else {
            return;
        };
        if !table.row_open {
            return;
        }
        table.row_open = false;
        if table.row_cells.is_empty() {
            return;
        }
        let cells = std::mem::take(&mut table.row_cells);
        let alignments = std::mem::take(&mut table.row_alignments);
        let row = Block::table_row(&cells, table.row_header, alignments).quoted(depth);
        self.body.blocks.push(row);
    }

    /// Ends the outer table.
    fn close_table(&mut self) {
        if self.table.is_none() {
            return;
        }
        self.close_row();
        if !self.spans.is_empty() {
            self.line();
        }
        self.table = None;
        self.gap();
    }

    /// Handles a table's structural tags. Returns whether the tag was one
    /// of them, so the usual line-breaking tags inside a table do not
    /// flatten its cells into separate paragraphs.
    fn table_tag(&mut self, tag: &HtmlTag<'_>) -> bool {
        let (name, closing) = (tag.name, tag.closing);
        if name == "table" {
            if closing {
                if self.legacy_tables > 0 {
                    self.legacy_tables -= 1;
                    return false;
                }
                let Some(table) = self.table.as_mut() else {
                    return false;
                };
                if table.nested > 0 {
                    table.nested -= 1;
                    self.cell_break();
                    return true;
                }
                self.close_table();
                return true;
            }
            if self.legacy_tables > 0 {
                self.legacy_tables += 1;
                return false;
            }
            self.cell_break();
            if let Some(table) = self.table.as_mut() {
                table.nested += 1;
                return true;
            }
            let accepted = self
                .table_choices
                .get(self.next_table_choice)
                .copied()
                .unwrap_or(false);
            self.next_table_choice += 1;
            if !accepted {
                self.legacy_tables = 1;
                return false;
            }
            self.line();
            // Two tables that touch would read as one, padded to the wider
            // of the two. In a list or `<pre>` no gap parts them.
            let touching = |block: &Block| block.kind == BlockKind::TableRow;
            if self.body.blocks.last().is_some_and(touching) {
                self.body.blocks.push(Block::default());
            }
            self.gap();
            self.table = Some(TableRead::default());
            return true;
        }
        if self.table.is_none() {
            return false;
        }
        let nested = self.table.as_ref().is_some_and(|table| table.nested > 0);
        if nested && matches!(name, "tr" | "td" | "th") {
            self.cell_break();
            return true;
        }
        match name {
            "thead" | "tbody" | "tfoot" | "colgroup" | "col" => true,
            "tr" => {
                if !closing && !nested {
                    self.start_row();
                } else if closing && !nested {
                    self.close_row();
                }
                true
            }
            "td" | "th" => {
                if !nested {
                    if closing {
                        self.close_cell();
                    } else {
                        self.start_cell(name == "th", text_align(tag).unwrap_or_default());
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// The line break a `<br>` or block tag would mean inside a cell,
    /// which the row model cannot hold as another line.
    fn cell_break(&mut self) {
        if self.in_cell() && !self.spans.is_empty() && !self.ends_with_space() {
            self.push(" ");
        }
    }

    /// Takes a run of text, its references already decoded.
    fn text(&mut self, decoded: &str) {
        if self.hidden.is_some() || decoded.is_empty() {
            return;
        }
        if self.table.is_some() && !self.in_cell() && decoded.trim().is_empty() {
            return;
        }
        if self.pre > 0 {
            let mut lines = decoded.split('\n').peekable();
            while let Some(line) = lines.next() {
                if !line.is_empty() {
                    self.push(line);
                }
                if lines.peek().is_some() {
                    self.cell_break();
                    self.line();
                }
            }
            return;
        }
        // Outside `<pre>`, any run of spaces and line breaks is one space.
        let mut collapsed = String::with_capacity(decoded.len());
        let mut space = false;
        for character in decoded.chars() {
            if character.is_whitespace() {
                space = true;
                continue;
            }
            if space && !collapsed.is_empty() {
                collapsed.push(' ');
            }
            space = false;
            collapsed.push(character);
        }
        let leading = decoded.starts_with(char::is_whitespace);
        let room = !self.spans.is_empty() && !self.ends_with_space();
        if collapsed.is_empty() {
            // Space between two tags belongs to the words around it.
            if room {
                self.push(" ");
            }
            return;
        }
        if leading && room {
            self.push(" ");
        }
        self.push(&collapsed);
        if space {
            self.push(" ");
        }
    }

    fn tag(&mut self, tag: &HtmlTag<'_>) {
        let (name, closing) = (tag.name, tag.closing);
        if let Some(hidden) = self.hidden.clone() {
            // A browser ends the head at the body, with or without `</head>`.
            if hidden == "head" && name == "body" && !closing {
                self.hidden = None;
            } else {
                if closing && hidden == name {
                    self.hidden = None;
                }
                return;
            }
        }
        if self.table_tag(tag) {
            return;
        }
        match name {
            "style" | "script" | "head" | "title" | "noscript" if !closing => {
                self.hidden = Some(name.to_string());
                return;
            }
            "br" => {
                if self.in_cell() {
                    self.cell_break();
                } else {
                    self.line();
                }
                return;
            }
            "img" if !closing => {
                if let Some(source) = attribute(tag, "src") {
                    let alt = attribute(tag, "alt").unwrap_or_default();
                    self.spans.push(Span::image(alt, source));
                }
                return;
            }
            "b" | "strong" => self.bold = step(self.bold, closing),
            "i" | "em" => self.italic = step(self.italic, closing),
            "s" | "del" | "strike" => self.strike = step(self.strike, closing),
            "u" | "ins" => self.underline = step(self.underline, closing),
            "code" | "tt" | "kbd" | "samp" => self.code = step(self.code, closing),
            "a" => match closing {
                true => {
                    self.links.pop();
                }
                false => {
                    if let Some(href) = attribute(tag, "href") {
                        self.links.push(href);
                    }
                }
            },
            _ => {}
        }
        if breaks_line(name) {
            if self.in_cell() {
                self.cell_break();
            } else {
                self.line();
            }
        } else {
            match closing {
                true => {
                    if let Some(at) = self.colors.iter().rposition(|(open, _)| open == name) {
                        self.colors.remove(at);
                    }
                    if let Some(at) = self.faces.iter().rposition(|(open, ..)| open == name) {
                        self.faces.remove(at);
                    }
                }
                false => {
                    let (mut bold, mut italic) = style_faces(tag);
                    match name {
                        "b" | "strong" => bold = bold.or(Some(true)),
                        "i" | "em" => italic = italic.or(Some(true)),
                        _ => {}
                    }
                    self.faces.push((name.to_string(), bold, italic));
                    let mut inline = style_inline(tag);
                    if inline.color.is_none()
                        && name == "font"
                        && let Some(value) = attribute(tag, "color")
                    {
                        inline.color = parse_color(&value);
                    }
                    if inline.highlight.is_none() && name == "mark" {
                        inline.highlight = Some([0xff, 0xff, 0x00]);
                    }
                    self.colors.push((name.to_string(), inline));
                }
            }
            return;
        }
        // `<hr>` has no close and holds nothing, so it sets no alignment.
        let mut spaced = false;
        if name != "hr" {
            match closing {
                true => {
                    if let Some(at) = self.aligns.iter().rposition(|(open, ..)| open == name) {
                        spaced = self.aligns[at].2;
                        // Tags left open inside it end with it.
                        self.aligns.truncate(at);
                    }
                }
                false => {
                    let align = text_align(tag).unwrap_or_else(|| {
                        self.aligns
                            .last()
                            .map(|(_, align, _)| *align)
                            .unwrap_or_default()
                    });
                    let spaced = name == "div"
                        && attribute(tag, "style").is_some_and(|style| style.contains(PARAGRAPH));
                    self.aligns.push((name.to_string(), align, spaced));
                }
            }
        }
        if spaced {
            self.gap();
        }
        if let Some(level) = heading_level(name) {
            match closing {
                true => {
                    self.heading = None;
                    self.gap();
                }
                false => self.heading = Some(level),
            }
            return;
        }
        if name == "blockquote" {
            match closing {
                true => {
                    self.quote = self.quote.saturating_sub(1);
                    self.gap();
                }
                false => self.quote = self.quote.saturating_add(1),
            }
            return;
        }
        if let Some(kind) = container(name) {
            match closing {
                true => {
                    if let Some(at) = self.open.iter().rposition(|open| *open == kind) {
                        self.open.remove(at);
                    }
                    if kind == BlockKind::Code {
                        self.pre = step(self.pre, true);
                    }
                    self.gap();
                }
                false => {
                    self.open.push(kind);
                    if kind == BlockKind::Code {
                        self.pre += 1;
                    }
                }
            }
            return;
        }
        // A paragraph leaves a blank line behind it; a div or a table row
        // does not, because mail clients write one of those per line.
        if name == "p" && closing {
            self.gap();
        }
    }

    fn finish(mut self) -> RichBody {
        if self.table.is_some() {
            self.close_table();
        }
        self.pre = 0;
        self.line();
        while self
            .body
            .blocks
            .last()
            .is_some_and(|b| b.kind == BlockKind::Paragraph && b.spans.is_empty())
        {
            self.body.blocks.pop();
        }
        for block in &mut self.body.blocks {
            if matches!(block.kind, BlockKind::Code | BlockKind::TableRow) {
                continue;
            }
            // Spaces that only came from the markup read as ragged text.
            if let Some(first) = block.spans.first_mut() {
                first.text = first.text.trim_start().to_string();
            }
            if let Some(last) = block.spans.last_mut() {
                last.text = last.text.trim_end().to_string();
            }
            block
                .spans
                .retain(|span| !span.text.is_empty() || span.image.is_some());
        }
        self.body
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_block_names_its_direction_for_readers_that_default_to_left() {
        let html =
            RichBody::from_markdown("\u{5e9}\u{5dc}\u{5d5}\u{5dd}.\n\n- one\n\n# Head\n\n> quoted")
                .to_html();
        for tag in ["<p ", "<li", "<h1 ", "<blockquote "] {
            let at = html
                .find(tag)
                .unwrap_or_else(|| panic!("no {tag} in {html}"));
            assert!(
                html[at..]
                    .split('>')
                    .next()
                    .unwrap()
                    .contains("dir=\"auto\""),
                "{tag}: {html}"
            );
        }
        // Read back for display, the sanitizer keeps the direction.
        let shown = crate::sanitize::sanitize_html(&html, None);
        assert!(shown.contains("dir=\"auto\""), "{shown}");
    }

    use super::*;

    fn bold(text: &str) -> Span {
        Span {
            style: Style {
                bold: true,
                ..Style::default()
            },
            ..Span::plain(text)
        }
    }

    fn linked(text: &str, url: &str) -> Span {
        Span {
            link: Some(url.into()),
            ..Span::plain(text)
        }
    }

    fn body(blocks: Vec<Block>) -> RichBody {
        RichBody { blocks }
    }

    #[test]
    fn styled_runs_become_html() {
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![
                Span::plain("Hi "),
                bold("Ann"),
                Span::plain(", see "),
                linked("the menu", "https://example.com/menu"),
            ],
        )]);
        let html = doc.to_html();
        assert!(html.contains("<strong>Ann</strong>"), "{html}");
        assert!(
            html.contains("<a href=\"https://example.com/menu\">the menu</a>"),
            "{html}"
        );
        assert_eq!(
            doc.to_plain(),
            "Hi Ann, see the menu <https://example.com/menu>"
        );
    }

    #[test]
    fn underline_round_trips_through_html_and_markdown() {
        let underlined = |text: &str| Span {
            style: Style {
                underline: true,
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("see "), underlined("this")],
        )]);
        let html = doc.to_html();
        assert!(html.contains("<u>this</u>"), "{html}");
        assert_eq!(RichBody::from_html(&html), doc, "our own HTML reads back");
        // Mail from other composers spells it either way.
        assert_eq!(
            RichBody::from_html("<p>see <ins>this</ins></p>"),
            doc,
            "ins is underline too"
        );
        // Markdown has no mark for it, so the writer uses inline HTML and
        // the parse reads it back rather than printing the tag.
        let markdown = doc.to_markdown();
        assert!(markdown.contains("<u>this</u>"), "{markdown}");
        assert_eq!(RichBody::from_markdown(&markdown), doc, "{markdown}");
    }

    #[test]
    fn colors_round_trip_through_html_and_markdown() {
        let red = [0xff, 0x00, 0x00];
        let yellow = [0xff, 0xff, 0x00];
        let colored = |text: &str| Span {
            style: Style {
                color: Some(red),
                highlight: Some(yellow),
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("see "), colored("this")],
        )]);
        let html = doc.to_html();
        assert!(
            html.contains("color:#ff0000") && html.contains("background-color:#ffff00"),
            "{html}"
        );
        assert_eq!(RichBody::from_html(&html), doc, "our own HTML reads back");
        // Markdown carries it as inline HTML, which the parse reads back.
        let markdown = doc.to_markdown();
        assert!(markdown.contains("<span style="), "{markdown}");
        assert_eq!(RichBody::from_markdown(&markdown), doc, "{markdown}");
        // Mail from other composers spells colors their own ways.
        for incoming in [
            "<p>see <span style=\"color: rgb(255, 0, 0); background-color: yellow\">this</span></p>",
            "<p>see <font color=\"#ff0000\"><span style=\"background-color:#ffff00\">this</span></font></p>",
            "<p>see <span style=\"color:red\"><mark>this</mark></span></p>",
        ] {
            assert_eq!(RichBody::from_html(incoming), doc, "{incoming}");
        }
    }

    #[test]
    fn bold_and_italic_spelled_as_css_read_back() {
        let styled = |text: &str, bold: bool, italic: bool| Span {
            style: Style {
                bold,
                italic,
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![
                styled("Jane Doe", true, false),
                Span::plain(", "),
                styled("Example Role", false, true),
            ],
        )]);
        for incoming in [
            // A browser's copy.
            "<p><span style=\"font-weight: 700\">Jane Doe</span>, <span style=\"font-style:italic\">Example Role</span></p>",
            // Google Docs wraps the whole copy in a bold tag it turns off.
            "<meta charset=\"utf-8\"><b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\"><p dir=\"ltr\"><span style=\"font-weight:700;font-style:normal\">Jane Doe</span><span style=\"font-weight:400\">, </span><span style=\"font-weight:400;font-style:italic\">Example Role</span></p></b>",
            // Plain tags still work, and a span inside them can turn them off.
            "<p><b>Jane Doe<span style=\"font-weight:normal\">, </span></b><em>Example Role</em></p>",
            // A sheet's `!important` does not change the weight.
            "<p><span style=\"font-weight:700 !important\">Jane Doe</span>, <span style=\"font-style: italic!important\">Example Role</span></p>",
        ] {
            assert_eq!(RichBody::from_html(incoming), doc, "{incoming}");
        }
        assert_eq!(doc.to_markdown(), "**Jane Doe**, *Example Role*");
    }

    #[test]
    fn font_and_size_round_trip_through_html_and_markdown() {
        let styled = |text: &str| Span {
            style: Style {
                font: Some(Font::Georgia),
                size: Some(12),
                color: Some([0x00, 0x00, 0xff]),
                ..Style::default()
            },
            ..Span::plain(text)
        };
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("see "), styled("this")],
        )]);
        let html = doc.to_html();
        assert!(
            html.contains("font-family:Georgia,'Times New Roman',serif;font-size:12pt"),
            "{html}"
        );
        assert_eq!(RichBody::from_html(&html), doc, "our own HTML reads back");
        let markdown = doc.to_markdown();
        assert_eq!(RichBody::from_markdown(&markdown), doc, "{markdown}");
        // Other composers spell the family and size their own ways; a size
        // in pixels becomes points, and a family we do not list reads as none.
        assert_eq!(
            RichBody::from_html(
                "<p>see <span style=\"font-family: 'Times New Roman', serif; font-size: 16px\">this</span></p>"
            )
            .blocks[0]
            .spans[1]
            .style,
            Style {
                font: Some(Font::Times),
                size: Some(12),
                ..Style::default()
            }
        );
        let other =
            RichBody::from_html("<p><span style=\"font-family:Comic Sans MS\">x</span></p>");
        assert_eq!(other.blocks[0].spans[0].style.font, None);
    }

    #[test]
    fn defaults_fill_new_text_but_not_quotes_or_styled_words() {
        let defaults = TypeDefaults {
            font: Some(Font::Verdana),
            size: Some(11),
            color: Some([0x80, 0x00, 0x80]),
        };
        let own = Span {
            style: Style {
                size: Some(18),
                ..Style::default()
            },
            ..Span::plain("big")
        };
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("new "), own]),
            Block::new(BlockKind::Paragraph, vec![Span::plain("old")]).quoted(1),
            Block::new(BlockKind::Heading(1), vec![Span::plain("title")]),
        ])
        .with_defaults(&defaults);
        let [new, quote, heading] = &doc.blocks[..] else {
            panic!("three blocks")
        };
        assert_eq!(new.spans[0].style.font, Some(Font::Verdana));
        assert_eq!(new.spans[0].style.size, Some(11));
        assert_eq!(new.spans[0].style.color, Some([0x80, 0x00, 0x80]));
        assert_eq!(new.spans[1].style.size, Some(18), "its own size stays");
        assert_eq!(new.spans[1].style.font, Some(Font::Verdana));
        assert_eq!(
            quote.spans[0].style,
            Style::default(),
            "the quote keeps its look"
        );
        assert_eq!(
            heading.spans[0].style.size, None,
            "a heading keeps its size"
        );
        assert_eq!(heading.spans[0].style.font, Some(Font::Verdana));
        assert_eq!(
            body(vec![Block::new(
                BlockKind::Paragraph,
                vec![Span::plain("x")]
            )])
            .with_defaults(&TypeDefaults::default())
            .to_html(),
            body(vec![Block::new(
                BlockKind::Paragraph,
                vec![Span::plain("x")]
            )])
            .to_html(),
            "no defaults, no change"
        );
    }

    #[test]
    fn alignment_round_trips_through_html_and_markdown() {
        // Blank lines between the blocks, the way the editor writes them.
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("plain")]),
            Block::default(),
            Block::new(BlockKind::Paragraph, vec![Span::plain("centered")]).aligned(Align::Center),
            Block::default(),
            Block::new(BlockKind::Paragraph, vec![Span::plain("right")]).aligned(Align::Right),
            Block::default(),
            Block::new(BlockKind::Heading(2), vec![Span::plain("title")]).aligned(Align::Center),
            Block::default(),
            Block::new(BlockKind::Bullet, vec![Span::plain("item")]).aligned(Align::Justify),
        ]);
        let html = doc.to_html();
        assert!(html.contains("text-align:center"), "{html}");
        assert!(html.contains("text-align:right"), "{html}");
        assert!(html.contains("text-align:justify"), "{html}");
        // The heading and the item carry it too, each on its own element.
        assert!(
            html.contains("<h2 dir=\"auto\" style=\"margin:0 0 0.5em;text-align:center\">"),
            "{html}"
        );
        assert!(
            html.contains("<li dir=\"auto\" style=\"text-align:justify\">item</li>"),
            "{html}"
        );
        assert_eq!(RichBody::from_html(&html), doc, "our own HTML reads back");
        // The legacy align attribute mail carries reads the same way.
        assert_eq!(
            RichBody::from_html("<p align=\"center\">centered</p>"),
            body(vec![
                Block::new(BlockKind::Paragraph, vec![Span::plain("centered")])
                    .aligned(Align::Center),
            ]),
        );
        // A line that never aligned writes exactly the HTML it always did.
        let plain = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("plain")],
        )]);
        assert!(
            !plain.to_html().contains("text-align"),
            "{}",
            plain.to_html()
        );
        // Markdown has no alignment mark, so the line goes as block HTML
        // and the parse reads it back rather than printing the tag.
        let markdown = doc.to_markdown();
        assert!(
            markdown.contains("<p dir=\"auto\" style=\"text-align:center\">centered</p>"),
            "{markdown}"
        );
        assert_eq!(RichBody::from_markdown(&markdown), doc, "{markdown}");
    }

    #[test]
    fn a_color_with_a_multibyte_character_reads_as_no_color() {
        for value in ["#é1", "#éé", "#ééé", "#12345é"] {
            assert_eq!(parse_color(value), None, "{value}");
        }
        assert_eq!(parse_color("#0af"), Some([0x00, 0xaa, 0xff]));
    }

    #[test]
    fn adjacent_lines_keep_their_alignment_and_spacing_through_html() {
        // No blank line between them: the composer showed none.
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("centered")]).aligned(Align::Center),
            Block::new(BlockKind::Paragraph, vec![Span::plain("left")]),
            Block::new(BlockKind::Paragraph, vec![Span::plain("right")]).aligned(Align::Right),
            Block::default(),
            Block::new(BlockKind::Paragraph, vec![Span::plain("after")]),
        ]);
        let html = doc.to_html();
        assert_eq!(html.matches("<p ").count(), 1, "{html}");
        assert_eq!(RichBody::from_html(&html), doc, "{html}");
    }

    #[test]
    fn an_aligned_line_does_not_swallow_the_markdown_line_below_it() {
        let doc = body(vec![
            Block::new(BlockKind::Heading(1), vec![Span::plain("Update")]).aligned(Align::Center),
            Block::new(
                BlockKind::Paragraph,
                vec![
                    Span::plain("Hi {{date}}, "),
                    bold("numbers"),
                    Span::plain(" are up"),
                ],
            ),
        ]);
        let markdown = doc.to_markdown();
        assert!(markdown.contains("**numbers**"), "{markdown}");
        let read = RichBody::from_markdown(&markdown);
        assert_eq!(read, doc, "{markdown}");
        // A template fills the field on the line below the aligned one.
        let filled = crate::templates::fill(
            &read,
            &crate::templates::Filling {
                recipient: None,
                subject: String::new(),
                date: "9 June".into(),
            },
        );
        assert_eq!(filled.blocks[1].text(), "Hi 9 June, numbers are up");
    }

    #[test]
    fn alignment_does_not_leak_past_a_tag_that_never_closes() {
        let read =
            RichBody::from_html("<div style=\"text-align:center\">Thanks<hr></div><p>PS</p>");
        let ps = read.blocks.last().expect("a last line");
        assert_eq!((ps.text().as_str(), ps.align), ("PS", Align::Left));
        let read = RichBody::from_html("<hr><p>PS</p>");
        assert_eq!(read.blocks[0].align, Align::Left);
    }

    #[test]
    fn lists_quotes_and_code_each_get_their_own_html_block() {
        let doc = body(vec![
            Block::new(BlockKind::Heading(2), vec![Span::plain("Order")]),
            Block::new(BlockKind::Bullet, vec![Span::plain("milk")]),
            Block::new(BlockKind::Bullet, vec![Span::plain("eggs")]),
            Block::new(BlockKind::Numbered, vec![Span::plain("first")]),
            Block::new(BlockKind::Numbered, vec![Span::plain("second")]),
            Block::new(BlockKind::Paragraph, vec![Span::plain("she said")]).quoted(1),
            Block::new(BlockKind::Code, vec![Span::plain("cargo test")]),
        ]);
        let html = doc.to_html();
        assert!(
            html.contains("<h2 dir=\"auto\" style=\"margin:0 0 0.5em\">Order</h2>"),
            "{html}"
        );
        assert!(
            html.contains("<li dir=\"auto\">milk</li><li dir=\"auto\">eggs</li></ul>"),
            "{html}"
        );
        assert!(
            html.contains("<li dir=\"auto\">first</li><li dir=\"auto\">second</li></ol>"),
            "{html}"
        );
        assert!(html.contains("<blockquote dir=\"auto\" style="), "{html}");
        assert!(html.contains("<pre style="), "{html}");
        assert_eq!(
            doc.to_plain(),
            "Order\n- milk\n- eggs\n1. first\n2. second\n> she said\ncargo test"
        );
    }

    #[test]
    fn a_draft_saved_before_quote_depth_still_opens() {
        // The old shapes: a `Quote` line, and a bullet and a heading with
        // `quoted` set beside their own kind.
        let old = r#"{"blocks":[
            {"kind":"Quote","quoted":true,"spans":[{"text":"said"}]},
            {"kind":"Bullet","quoted":true,"spans":[{"text":"soup"}]},
            {"kind":{"Heading":2},"quoted":true,"spans":[{"text":"Note"}]},
            {"kind":"Numbered","quoted":false,"spans":[{"text":"mine"}]}
        ]}"#;
        let body: RichBody = serde_json::from_str(old).unwrap();
        let shape: Vec<(BlockKind, u8)> = body.blocks.iter().map(|b| (b.kind, b.quote)).collect();
        assert_eq!(
            shape,
            [
                (BlockKind::Paragraph, 1),
                (BlockKind::Bullet, 1),
                (BlockKind::Heading(2), 1),
                (BlockKind::Numbered, 0),
            ]
        );
        // What is written now reads back the same.
        let again: RichBody = serde_json::from_str(&serde_json::to_string(&body).unwrap()).unwrap();
        assert_eq!(again, body);
    }

    #[test]
    fn a_numbered_list_starts_over_when_the_quote_depth_changes() {
        let item = |text: &str, depth| {
            Block::new(BlockKind::Numbered, vec![Span::plain(text)]).quoted(depth)
        };
        let body = RichBody {
            blocks: vec![item("a", 0), item("b", 0), item("c", 1), item("d", 1)],
        };
        assert_eq!(body.to_plain(), "1. a\n2. b\n> 1. c\n> 2. d");
        assert_eq!(body.to_markdown(), "1. a\n2. b\n> 1. c\n> 2. d");
    }

    #[test]
    fn a_quote_inside_a_quote_nests_and_a_list_inside_a_quote_stays_a_list() {
        let markdown = "On Monday, Ann wrote:\n> Hi\n>\n> - one\n> - two\n>\n> > Bob wrote:\n> > older\n>\n> bye";
        let doc = RichBody::from_markdown(markdown);
        let shape: Vec<(BlockKind, u8, String)> = doc
            .blocks
            .iter()
            .map(|b| (b.kind, b.quote, b.text()))
            .collect();
        let line = |kind, quote, text: &str| (kind, quote, text.to_string());
        assert_eq!(
            shape,
            [
                line(BlockKind::Paragraph, 0, "On Monday, Ann wrote:"),
                line(BlockKind::Paragraph, 0, ""),
                line(BlockKind::Paragraph, 1, "Hi"),
                line(BlockKind::Paragraph, 0, ""),
                line(BlockKind::Bullet, 1, "one"),
                line(BlockKind::Bullet, 1, "two"),
                line(BlockKind::Paragraph, 0, ""),
                line(BlockKind::Paragraph, 2, "Bob wrote:"),
                line(BlockKind::Paragraph, 2, "older"),
                line(BlockKind::Paragraph, 0, ""),
                line(BlockKind::Paragraph, 1, "bye"),
            ],
            "{doc:#?}"
        );
        let html = doc.to_html();
        assert_eq!(html.matches("<blockquote").count(), 2, "{html}");
        assert_eq!(html.matches("</blockquote>").count(), 2, "{html}");
        assert!(html.contains("<li dir=\"auto\">one</li>"), "{html}");
        // The inner quote sits inside the outer one, ahead of "bye".
        let inner = html.find("Bob wrote").unwrap();
        let bye = html.find("bye").unwrap();
        assert!(html[..inner].matches("<blockquote").count() == 2, "{html}");
        assert!(html[inner..bye].contains("</blockquote>"), "{html}");
        // Markdown and plain text keep every level's marks.
        assert_eq!(
            doc.to_markdown(),
            "On Monday, Ann wrote:\n\n> Hi\n>\n> - one\n> - two\n>\n> > Bob wrote:\n> > older\n>\n> bye"
        );
        assert_eq!(RichBody::from_markdown(&doc.to_markdown()), doc);
        assert!(doc.to_plain().contains("\n> > Bob wrote:\n> > older\n"));
    }

    #[test]
    fn a_blank_the_editor_could_not_mark_stays_inside_the_quote() {
        // The editor reads an empty line back with no quote on it.
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("a")]).quoted(1),
            Block::new(BlockKind::Paragraph, Vec::new()),
            Block::new(BlockKind::Paragraph, vec![Span::plain("b")]).quoted(1),
            Block::new(BlockKind::Paragraph, Vec::new()),
            Block::new(BlockKind::Paragraph, vec![Span::plain("mine")]),
        ]);
        assert_eq!(doc.to_markdown(), "> a\n>\n> b\n\nmine");
        assert_eq!(doc.to_plain(), "> a\n>\n> b\n\nmine");
    }

    #[test]
    fn nested_blockquotes_in_mail_html_keep_their_depth() {
        let doc = RichBody::from_html(
            "<div>Thanks</div><blockquote><p>Ann wrote:</p><blockquote><p>Bob wrote:</p><p>older</p></blockquote><p>newer</p></blockquote><p>after</p>",
        );
        let shape: Vec<(u8, String)> = doc
            .blocks
            .iter()
            .filter(|b| !b.is_blank())
            .map(|b| (b.quote, b.text()))
            .collect();
        let line = |quote, text: &str| (quote, text.to_string());
        assert_eq!(
            shape,
            [
                line(0, "Thanks"),
                line(1, "Ann wrote:"),
                line(2, "Bob wrote:"),
                line(2, "older"),
                line(1, "newer"),
                line(0, "after"),
            ],
            "{doc:#?}"
        );
    }

    #[test]
    fn a_quote_with_blank_lines_between_its_paragraphs_stays_one_quote() {
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("Sounds good.")]),
            Block::new(
                BlockKind::Paragraph,
                vec![Span::plain("On Monday, Ann wrote:")],
            )
            .quoted(1),
            Block::new(BlockKind::Paragraph, vec![Span::plain("Hello,")]).quoted(1),
            Block::new(BlockKind::Paragraph, Vec::new()),
            Block::new(BlockKind::Paragraph, vec![Span::plain("Lunch on Monday?")]).quoted(1),
            Block::new(BlockKind::Paragraph, Vec::new()),
            Block::new(BlockKind::Paragraph, vec![Span::plain("Ann")]).quoted(1),
        ]);
        let html = doc.to_html();
        assert_eq!(html.matches("<blockquote").count(), 1, "{html}");
        assert!(html.ends_with("</blockquote></div>"), "{html}");
        assert_eq!(
            html.matches("<p dir=\"auto\" style").count(),
            4,
            "one paragraph above, three inside: {html}"
        );
    }

    #[test]
    fn a_blank_line_ends_a_paragraph_and_a_single_break_stays_a_break() {
        let doc = body(vec![
            Block::new(BlockKind::Paragraph, vec![Span::plain("One")]),
            Block::new(BlockKind::Paragraph, vec![Span::plain("still one")]),
            Block::default(),
            Block::new(BlockKind::Paragraph, vec![Span::plain("Two")]),
        ]);
        let html = doc.to_html();
        assert!(html.contains("One<br />still one</p>"), "{html}");
        assert!(
            html.contains("<p dir=\"auto\" style=\"margin:0 0 1em\">Two</p>"),
            "{html}"
        );
    }

    #[test]
    fn html_escapes_what_the_writer_typed() {
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("a < b & \"c\"")],
        )]);
        assert!(
            doc.to_html().contains("a &lt; b &amp; &quot;c&quot;"),
            "{}",
            doc.to_html()
        );
    }

    #[test]
    fn markdown_becomes_blocks() {
        let doc = RichBody::from_markdown(
            "# Title\n\nHi **Ann**, see [the menu](https://e.com).\nSecond line.\n\n- milk\n- eggs\n\n> quoted\n\n1. one\n2. two",
        );
        let kinds: Vec<BlockKind> = doc.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Heading(1),
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Numbered,
                BlockKind::Numbered,
            ],
            "{doc:#?}"
        );
        assert_eq!(doc.blocks[2].spans[1], bold("Ann"));
        assert_eq!(doc.blocks[2].spans[3], linked("the menu", "https://e.com"));
        assert_eq!(doc.blocks[3].text(), "Second line.");
    }

    #[test]
    fn a_head_that_is_never_closed_ends_at_the_body() {
        let doc = RichBody::from_html("<html><head><title>x</title><body><p>Hello</p>");
        let words: Vec<String> = doc.blocks.iter().map(|b| b.text()).collect();
        assert_eq!(words, ["Hello"]);
    }

    #[test]
    fn markdown_round_trips_through_blocks() {
        let markdown = "# Title\n\nHi **Ann**, see [the menu](https://e.com).\nSecond *line*.\n\n- milk\n- ~~eggs~~\n\n> quoted\n\n1. one\n2. two\n\n> - salt\n\n> # Note\n\n```\ncargo test\n```\n\nBye.";
        let once = RichBody::from_markdown(markdown);
        let again = RichBody::from_markdown(&once.to_markdown());
        assert_eq!(once, again, "{}", once.to_markdown());
        assert_eq!(once.to_html(), again.to_html());
    }

    /// A list and a heading inside a quote keep being quoted, whatever the
    /// quote made of them. The composer needs to know their words are not
    /// the writer's own, after a re-parse of what it wrote out included.
    #[test]
    fn a_quote_holds_its_lists_and_headings() {
        let doc = RichBody::from_markdown("> - milk\n> # Title\n> said");
        let bullet = doc
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Bullet)
            .expect("the list item survives");
        assert!(bullet.is_quote(), "{doc:#?}");
        let heading = doc
            .blocks
            .iter()
            .find(|block| matches!(block.kind, BlockKind::Heading(_)))
            .expect("the heading survives");
        assert!(heading.is_quote(), "{doc:#?}");
        assert_eq!(
            doc.to_markdown(),
            "> - milk\n>\n> # Title\n>\n> said",
            "the quote survives the way back too"
        );
        assert_eq!(RichBody::from_markdown(&doc.to_markdown()), doc);
    }

    /// A reply arrives as HTML, and a list inside its quote is quoted
    /// content too. The composer reads bodies in from HTML as well, so
    /// the same rule holds there.
    #[test]
    fn a_quoted_list_from_html_keeps_being_quoted() {
        let doc = RichBody::from_html("<blockquote><ul><li>milk</li></ul></blockquote>");
        assert!(
            doc.blocks
                .iter()
                .any(|block| block.kind == BlockKind::Bullet && block.is_quote()),
            "{doc:#?}"
        );
    }

    /// A quote inside a quote ends halfway through the outer one, and a
    /// list or heading after it is still the other person's words.
    #[test]
    fn a_list_after_an_inner_quote_stays_quoted() {
        let doc = RichBody::from_markdown("> > inner\n>\n> - milk\n>\n> # Note");
        for kind in [BlockKind::Bullet, BlockKind::Heading(1)] {
            let block = doc
                .blocks
                .iter()
                .find(|block| block.kind == kind)
                .unwrap_or_else(|| panic!("no {kind:?} in {doc:#?}"));
            assert!(block.is_quote(), "{kind:?} lost the quote: {doc:#?}");
        }
    }

    #[test]
    fn a_list_after_an_inner_blockquote_stays_quoted() {
        let doc = RichBody::from_html(
            "<blockquote><blockquote>inner</blockquote><ul><li>milk</li></ul><h2>Note</h2></blockquote>",
        );
        for kind in [BlockKind::Bullet, BlockKind::Heading(2)] {
            let block = doc
                .blocks
                .iter()
                .find(|block| block.kind == kind)
                .unwrap_or_else(|| panic!("no {kind:?} in {doc:#?}"));
            assert!(block.is_quote(), "{kind:?} lost the quote: {doc:#?}");
        }
    }

    /// The reply chains Gmail and Thunderbird send put bare words after
    /// the inner quote, not paragraphs. They are the outer person's words
    /// too, and they must stay on a line of their own.
    #[test]
    fn bare_words_after_an_inner_quote_stay_separate_and_quoted() {
        let doc = RichBody::from_html(
            "<blockquote>On Monday Ann wrote:<blockquote>the old mail</blockquote>the reply</blockquote>",
        );
        let words: Vec<String> = doc.blocks.iter().map(|block| block.text()).collect();
        let joined = words.join(" / ");
        assert!(
            words.iter().any(|line| line == "the reply"),
            "the reply merged into another line: {joined}"
        );
        // A blank line is never quoted itself; the text forms quote it
        // when quoted lines sit on both sides.
        for block in doc.blocks.iter().filter(|block| !block.is_blank()) {
            assert!(block.is_quote(), "a line lost the quote: {block:?}");
        }
    }

    /// The counter returning to zero is what hands the writer's own lines
    /// back: words after the outermost quote are theirs, not quoted.
    #[test]
    fn words_after_the_outermost_quote_are_not_quoted() {
        let doc = RichBody::from_html("<blockquote>their line</blockquote>my line");
        let mine = doc
            .blocks
            .iter()
            .find(|block| block.text() == "my line")
            .unwrap_or_else(|| panic!("{doc:#?}"));
        assert!(!mine.is_quote(), "trailing words stayed quoted: {doc:#?}");
    }

    /// A sender may send a quote close with no quote open. Nothing may
    /// panic, and nothing after it may be mistaken for quoted words.
    #[test]
    fn a_stray_quote_close_changes_nothing_after() {
        let doc = RichBody::from_html("<p>hi</p></blockquote><p>after</p>");
        let after = doc
            .blocks
            .iter()
            .find(|block| block.text() == "after")
            .unwrap_or_else(|| panic!("{doc:#?}"));
        assert!(!after.is_quote(), "{doc:#?}");
    }

    /// The reason the counter is wide: a sender controls the nesting, and
    /// a count that saturates would read zero while still inside quotes.
    #[test]
    fn quotes_deeper_than_a_byte_stay_quotes() {
        let open = "<blockquote>".repeat(300);
        let close = "</blockquote>".repeat(299);
        let doc = RichBody::from_html(&format!("{open}buried{close}"));
        let buried = doc
            .blocks
            .iter()
            .find(|block| block.text() == "buried")
            .unwrap_or_else(|| panic!("{doc:#?}"));
        assert!(buried.is_quote(), "buried lost the quote: {doc:#?}");
    }

    #[test]
    fn markdown_and_rich_html_agree_on_the_same_body() {
        let markdown = "Hi **Ann**\n\n- milk\n- eggs";
        let rich = RichBody::from_markdown(markdown).to_html();
        assert!(rich.contains("<strong>Ann</strong>"), "{rich}");
        assert!(rich.contains("<li dir=\"auto\">milk</li>"), "{rich}");
        assert!(!rich.contains("**"), "{rich}");
    }

    #[test]
    fn an_image_keeps_its_source_through_every_form() {
        let doc = body(vec![Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("Look: "), Span::image("map", "cid:map1@mailrs")],
        )]);
        assert!(
            doc.to_html().contains("src=\"cid:map1@mailrs\""),
            "{}",
            doc.to_html()
        );
        assert_eq!(doc.to_plain(), "Look: [map]");
        assert_eq!(doc.to_markdown(), "Look: ![map](cid:map1@mailrs)");
        assert_eq!(RichBody::from_markdown(&doc.to_markdown()), doc);
    }

    fn written_body() -> RichBody {
        body(vec![
            Block::new(BlockKind::Heading(2), vec![Span::plain("Order")]),
            Block::default(),
            Block::new(
                BlockKind::Paragraph,
                vec![
                    Span::plain("Hi "),
                    bold("Ann"),
                    Span::plain(", see "),
                    linked("the menu", "https://e.com/menu"),
                    Span::plain("."),
                ],
            ),
            Block::new(BlockKind::Paragraph, vec![Span::plain("Friday works.")]),
            Block::default(),
            Block::new(BlockKind::Bullet, vec![Span::plain("soup")]),
            Block::new(BlockKind::Bullet, vec![Span::plain("salad")]),
            Block::default(),
            Block::new(BlockKind::Numbered, vec![Span::plain("first")]),
            Block::new(BlockKind::Numbered, vec![Span::plain("second")]),
            Block::default(),
            Block::new(BlockKind::Paragraph, vec![Span::plain("she said")]).quoted(1),
            Block::new(BlockKind::Paragraph, vec![Span::plain("and then some")]).quoted(1),
            Block::default(),
            Block::new(BlockKind::Code, vec![Span::plain("cargo test")]),
            Block::new(BlockKind::Code, vec![Span::plain("cargo fmt")]),
            Block::default(),
            Block::new(
                BlockKind::Paragraph,
                vec![Span::plain("Bye. "), Span::image("map", "cid:map1@mailrs")],
            ),
        ])
    }

    #[test]
    fn a_body_comes_back_from_its_own_html() {
        let wanted = written_body();
        let read_back = RichBody::from_html(&wanted.to_html());
        assert_eq!(read_back, wanted, "{}", read_back.to_markdown());
        assert_eq!(read_back.to_html(), wanted.to_html());
    }

    #[test]
    fn styled_words_survive_the_html() {
        let body = RichBody::from_html(
            "<div><p>Hi <strong>Ann</strong>, <em>Friday</em> <del>or Monday</del> \
             works. See <a href=\"https://e.com?a=1&amp;b=2\">the menu</a>.</p></div>",
        );
        assert_eq!(
            body.to_plain(),
            "Hi Ann, Friday or Monday works. See the menu <https://e.com?a=1&b=2>."
        );
        assert_eq!(body.blocks[0].spans[1], bold("Ann"));
        assert!(body.blocks[0].spans[3].style.italic);
        assert!(body.blocks[0].spans[5].style.strike);
    }

    #[test]
    fn html_from_another_client_opens_sensibly() {
        // What Gmail's own composer writes, more or less.
        let body = RichBody::from_html(
            "<div dir=\"ltr\"><div>Hi&nbsp;Ann,</div><div><br></div>\
             <div>Bringing <b>soup</b> and <i>salad</i>.</div>\
             <div><span style=\"color:#111\">See you Friday.</span></div>\
             <ul><li>one</li><li>two</li></ul></div>",
        );
        assert_eq!(
            body.to_plain(),
            "Hi Ann,\nBringing soup and salad.\nSee you Friday.\n- one\n- two"
        );
        assert!(body.blocks[1].spans[1].style.bold);
    }

    #[test]
    fn markup_it_does_not_know_still_reads_as_text() {
        let body = RichBody::from_html(
            "<html><head><style>p{color:red}</style></head><body>\
             <table><tr><td>Left</td><td>Right</td></tr></table>\
             <marquee>Moving on</marquee><p>a &lt; b &amp; c</p>\
             <script>alert('x')</script></body></html>",
        );
        let plain = body.to_plain();
        assert!(plain.contains("Left"), "{plain}");
        assert!(plain.contains("Moving on"), "{plain}");
        assert!(plain.contains("a < b & c"), "{plain}");
        assert!(!plain.contains("color:red"), "{plain}");
        assert!(!plain.contains("alert"), "{plain}");
    }

    #[test]
    fn a_greater_than_sign_in_an_attribute_ends_no_tag() {
        let body = RichBody::from_html(
            r#"<p title="a > b">Hi <a href="https://e.com/?q=1>2" title='x>y'>there</a></p>"#,
        );
        assert_eq!(body.to_plain(), "Hi there <https://e.com/?q=1>2>");
        assert_eq!(
            body.blocks[0].spans[1].link.as_deref(),
            Some("https://e.com/?q=1>2")
        );
        // A reference is decoded once, not twice.
        assert_eq!(RichBody::from_html("<p>&amp;lt;</p>").to_plain(), "&lt;");
    }

    #[test]
    fn broken_html_neither_panics_nor_loses_the_words() {
        for html in [
            "",
            "<",
            "<p>unclosed",
            "no tags at all",
            "<p>a < b</p>",
            "<b><i>deep</b></i>",
            "<a href>bare</a>",
            "<img>",
            "<pre>code without an end",
            "</p></div></ul>",
            "<p>&amp;&#x1F600; &notreal;</p>",
        ] {
            let body = RichBody::from_html(html);
            let _ = body.to_html();
            let _ = body.to_markdown();
        }
        assert_eq!(RichBody::from_html("<p>unclosed").to_plain(), "unclosed");
        assert_eq!(RichBody::from_html("<p>a < b</p>").to_plain(), "a < b");
        assert!(RichBody::from_html("").is_empty());
    }

    #[test]
    fn a_markdown_table_becomes_a_real_html_table() {
        let doc = RichBody::from_markdown(
            "| Day | Dish |\n|-----|------|\n| Mon | Soup |\n| Tue | Stew |",
        );
        let html = doc.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("<th"), "{html}");
        assert!(html.contains("Day</th>"), "{html}");
        assert!(html.contains("Dish</th>"), "{html}");
        assert!(html.contains("<td"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
        assert!(html.contains("Soup</td>"), "{html}");
        assert!(!html.contains("Day | Dish"), "{html}");
    }

    #[test]
    fn a_table_alignment_reaches_the_html() {
        let doc = RichBody::from_markdown("| Day | Dish |\n|:----|-----:|\n| Mon | Soup |");
        let html = doc.to_html();
        assert!(html.contains("text-align:right"), "{html}");
    }

    #[test]
    fn a_table_keeps_its_pipe_form_in_markdown_and_plain_text() {
        let doc = RichBody::from_markdown("| Day | Dish |\n|:-----|------:|\n| Mon | Soup |");
        let pipes = "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |";
        assert_eq!(doc.to_markdown(), pipes);
        assert_eq!(doc.to_plain(), pipes);
        let read_back = RichBody::from_markdown(&doc.to_markdown());
        assert_eq!(read_back.to_html(), doc.to_html());
    }

    #[test]
    fn an_html_table_keeps_its_shape() {
        let doc = RichBody::from_html(
            "<table><tr><th>Day</th><th style=\"text-align:right\">Dish</th></tr>\
             <tr><td>Mon</td><td style=\"text-align:right\">Soup</td></tr></table>",
        );
        let html = doc.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("Day</th>"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
        assert!(html.contains("text-align:right"), "{html}");
        assert_eq!(
            doc.to_markdown(),
            "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |"
        );
        let read_back = RichBody::from_html(&doc.to_html());
        assert_eq!(read_back.to_html(), html);
    }

    #[test]
    fn a_quoted_table_keeps_its_shape() {
        let doc = RichBody::from_markdown("> | Day | Dish |\n> | --- | --- |\n> | Mon | Soup |");
        let html = doc.to_html();
        assert!(html.contains("<blockquote"), "{html}");
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("Mon</td>"), "{html}");
        assert_eq!(
            doc.to_markdown(),
            "> | Day | Dish |\n> | --- | --- |\n> | Mon | Soup |"
        );
        let read_back = RichBody::from_markdown(&doc.to_markdown());
        assert_eq!(read_back.to_html(), html);
    }

    #[test]
    fn an_escaped_pipe_stays_inside_its_cell() {
        let doc = RichBody::from_markdown("| Day | Dish |\n| --- | --- |\n| Mon | a \\| b |");
        let html = doc.to_html();
        assert!(html.contains("<td style"), "{html}");
        assert!(html.contains("a | b</td>"), "{html}");
        assert_eq!(
            doc.to_markdown(),
            "| Day | Dish |\n| --- | --- |\n| Mon | a \\| b |"
        );
        let read_back = RichBody::from_markdown(&doc.to_markdown());
        assert_eq!(read_back.to_html(), html);
    }

    #[test]
    fn a_short_table_row_is_padded_to_the_tables_width() {
        let doc = RichBody::from_markdown("| Day | Dish |\n| --- | --- |\n| Mon |\n| Tue | Stew |");
        let html = doc.to_html();
        assert_eq!(html.matches("<td").count(), 4, "{html}");
        assert_eq!(
            doc.to_markdown(),
            "| Day | Dish |\n| --- | --- |\n| Mon |  |\n| Tue | Stew |"
        );
    }

    #[test]
    fn a_short_html_table_row_is_padded_to_the_tables_width() {
        let doc = RichBody::from_html(
            "<table><tr><th>Day</th><th>Dish</th></tr>\
             <tr><td>Mon</td></tr><tr><td>Tue</td><td>Stew</td></tr></table>",
        );
        let html = doc.to_html();
        assert_eq!(html.matches("<td").count(), 4, "{html}");
        assert_eq!(
            doc.to_markdown(),
            "| Day | Dish |\n| --- | --- |\n| Mon |  |\n| Tue | Stew |"
        );
    }

    #[test]
    fn formatted_html_table_cells_keep_their_styles() {
        let doc = RichBody::from_html(
            "<table><tbody><tr><td><b>bold</b> plain \
             <span style=\"color:#c00000\">red</span></td></tr></tbody></table>",
        );
        let html = doc.to_html();
        assert!(html.contains("<strong>bold</strong>"), "{html}");
        assert!(html.contains("color:#c00000"), "{html}");
        let read_back = RichBody::from_html(&html);
        assert_eq!(read_back.to_html(), html);
    }

    #[test]
    fn a_table_with_multibyte_cells_round_trips() {
        let doc = RichBody::from_markdown("| 🎉 café | ñ |\n| --- | ---: |\n|  | é \\| yes |");
        let markdown = doc.to_markdown();
        assert!(markdown.contains("🎉 café"), "{markdown}");
        assert!(markdown.contains("é \\| yes"), "{markdown}");
        let read_back = RichBody::from_markdown(&markdown);
        assert_eq!(read_back.to_html(), doc.to_html());
    }

    #[test]
    fn a_long_html_table_row_widens_the_whole_table() {
        let doc = RichBody::from_html(
            "<table><tr><th>Day</th><th>Dish</th></tr>\
             <tr><td>Mon</td><td>Soup</td><td>Extra</td></tr></table>",
        );
        assert_eq!(
            doc.to_markdown(),
            "| Day | Dish |  |\n| --- | --- | --- |\n| Mon | Soup | Extra |"
        );
        let html = doc.to_html();
        assert_eq!(html.matches("<th").count(), 3, "{html}");
        assert_eq!(html.matches("<td").count(), 3, "{html}");
    }

    #[test]
    fn html_table_sections_and_align_attributes_read_back() {
        let doc = RichBody::from_html(
            "<table><thead><tr><th align=\"right\">Day</th></tr></thead>\
             <tbody><tr><td align=\"right\">Mon</td></tr></tbody></table>",
        );
        let html = doc.to_html();
        assert!(html.contains("text-align:right"), "{html}");
        assert_eq!(doc.to_markdown(), "| Day |\n| ---: |\n| Mon |");
    }

    #[test]
    fn a_body_cell_alignment_becomes_the_markdown_columns_alignment() {
        let doc = RichBody::from_html(
            "<table><tr><th>Day</th></tr><tr><td align=\"right\">Mon</td></tr></table>",
        );
        assert_eq!(doc.to_markdown(), "| Day |\n| ---: |\n| Mon |");
    }

    #[test]
    fn an_empty_alt_image_in_a_table_cell_is_not_dropped() {
        let doc = RichBody::from_markdown("| Day |\n| --- |\n| ![](cid:one) |");
        let html = doc.to_html();
        assert!(html.contains("<img"), "{html}");
        assert!(html.contains("cid:one"), "{html}");
        assert_eq!(RichBody::from_html(&html).to_html(), html);
    }

    #[test]
    fn an_empty_alt_image_does_not_split_a_later_cell() {
        let doc = RichBody::from_markdown(
            "| Day | Note |\n| --- | --- |\n| Mon | a \\| b ![](cid:one) |",
        );
        let html = doc.to_html();
        assert!(html.contains("a | b <img"), "{html}");
        assert!(html.contains("cid:one"), "{html}");
        assert!(!html.contains("<td>b</td>"), "{html}");
    }

    #[test]
    fn an_html_table_inside_a_blockquote_reads_quoted() {
        let doc = RichBody::from_html(
            "<blockquote><table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table></blockquote>",
        );
        assert_eq!(doc.to_markdown(), "> | Day |\n> | --- |\n> | Mon |");
    }

    #[test]
    fn a_nested_table_flattens_without_joining_its_words() {
        let doc = RichBody::from_html(
            "<table><tr><th>Notes</th></tr><tr><td>outer<table><tr><td>inner</td><td>cell</td></tr></table>end</td></tr></table>",
        );
        let plain = doc.to_plain();
        for word in ["Notes", "outer", "inner", "cell", "end"] {
            assert!(plain.contains(word), "{plain}");
        }
        assert!(!plain.contains("outerinner"), "{plain}");
        assert!(!plain.contains("cellend"), "{plain}");
        // A table in a table is how a newsletter is laid out, whatever
        // its title cell is made of.
        assert_eq!(rows(&doc), 0, "{doc:?}");
    }

    #[test]
    fn words_right_above_a_markdown_table_stay() {
        for (above, word) in [("- Prices:", "Prices:"), ("<div>note</div>", "note")] {
            let doc = RichBody::from_markdown(&format!(
                "{above}\n  | Day | Dish |\n  | --- | --- |\n  | Mon | Soup |"
            ));
            let plain = doc.to_plain();
            assert!(plain.contains(word), "{plain}");
            assert!(plain.contains("Mon"), "{plain}");
        }
        let doc = RichBody::from_markdown(
            "- Prices:\n  | Day | Dish |\n  | --- | --- |\n  | Mon | Soup |",
        );
        assert_eq!(rows(&doc), 2, "{doc:?}");
        assert_eq!(doc.blocks[0].text(), "Prices:");
    }

    #[test]
    fn a_caption_is_a_line_above_its_table() {
        let table = "<tr><th>Day</th><th>Dish</th></tr><tr><td>Mon</td><td>Soup</td></tr>";
        for html in [
            format!("<table><caption>Prices</caption>{table}</table>"),
            format!("<table><caption>Prices</caption><tbody>\n{table}</tbody></table>"),
        ] {
            let doc = RichBody::from_html(&html);
            assert_eq!(doc.blocks[0].text(), "Prices", "{doc:?}");
            assert_eq!(rows(&doc), 2, "{doc:?}");
            assert!(doc.to_plain().contains("| Day | Dish |"), "{doc:?}");
        }
        let pre = RichBody::from_html(&format!("<pre><table>{table}</table></pre>"));
        let kinds: Vec<_> = pre.blocks.iter().map(|block| block.kind).collect();
        let pair = [BlockKind::TableRow; 2];
        assert!(kinds.windows(2).any(|two| two == pair), "{pre:?}");
        let after = RichBody::from_html(&format!("<table>{table}Prices</table>Bye"));
        assert!(!after.to_plain().contains("PricesBye"), "{after:?}");
    }

    #[test]
    fn a_layout_table_with_rich_cells_stays_lines_and_keeps_its_image() {
        let doc = RichBody::from_html(
            "<table><tr><td><img src=\"cid:logo\" alt=\"logo\"><br>Ann<br>Engineer</td>             <td><p>Example Inc.</p></td></tr></table>",
        );
        assert!(
            !doc.blocks
                .iter()
                .any(|block| block.kind == BlockKind::TableRow),
            "{doc:?}"
        );
        assert!(
            doc.blocks
                .iter()
                .flat_map(|block| &block.spans)
                .any(|span| span.image.as_deref() == Some("cid:logo")),
            "{doc:?}"
        );
        let lines: Vec<String> = doc.blocks.iter().map(Block::text).collect();
        assert!(lines.iter().any(|line| line == "Ann"), "{lines:?}");
        assert!(lines.iter().any(|line| line == "Engineer"), "{lines:?}");
    }

    #[test]
    fn a_headerless_html_table_needs_a_visible_border_to_be_rows() {
        let layout = RichBody::from_html(
            "<table><tr><td>Day</td><td>Dish</td></tr><tr><td>Mon</td><td>Soup</td></tr></table>",
        );
        assert!(
            !layout
                .blocks
                .iter()
                .any(|block| block.kind == BlockKind::TableRow),
            "{layout:?}"
        );
        assert!(layout.to_plain().contains("Day"), "{}", layout.to_plain());
        for html in [
            "<table border=\"1\"><tr><td>Day</td><td>Dish</td></tr><tr><td>Mon</td><td>Soup</td></tr></table>",
            "<table><tr><td style=\"border:1px solid #d4d4d4\">Day</td><td style=\"border:1px solid #d4d4d4\">Dish</td></tr><tr><td>Mon</td><td>Soup</td></tr></table>",
        ] {
            let doc = RichBody::from_html(html);
            assert_eq!(
                doc.blocks
                    .iter()
                    .filter(|block| block.kind == BlockKind::TableRow)
                    .count(),
                2,
                "{html}: {doc:?}"
            );
            assert_eq!(
                doc.to_plain(),
                "| Day | Dish |\n| --- | --- |\n| Mon | Soup |"
            );
        }
    }

    #[test]
    fn a_table_with_one_block_per_cell_still_reads_as_rows() {
        let doc = RichBody::from_html(
            "<table border=\"1\"><tr><td><p>Day</p></td><td><div>Dish</div></td></tr><tr><td><p>Mon</p></td><td><p>Soup</p></td></tr></table>",
        );
        assert_eq!(
            doc.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableRow)
                .count(),
            2,
            "{doc:?}"
        );
    }

    #[test]
    fn a_span_of_one_does_not_cost_a_table_its_rows() {
        let doc = RichBody::from_html(
            "<table><tr><th colspan=\"1\">Day</th><th rowspan=\"1\">Dish</th></tr><tr><td colspan=\"1\">Mon</td><td>Soup</td></tr></table>",
        );
        assert_eq!(
            doc.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableRow)
                .count(),
            2,
            "{doc:?}"
        );
    }

    #[test]
    fn spanning_html_tables_keep_their_words_in_order_without_becoming_rows() {
        for html in [
            "<table><tr><td rowspan=\"2\">A</td><td>B</td></tr><tr><td>C</td></tr></table>",
            "<table><tr><td colspan=\"2\">A</td></tr><tr><td>B</td><td>C</td></tr></table>",
        ] {
            let doc = RichBody::from_html(html);
            assert!(
                !doc.blocks
                    .iter()
                    .any(|block| block.kind == BlockKind::TableRow),
                "{html}: {doc:?}"
            );
            let plain = doc.to_plain();
            let (a, b, c) = (
                plain.find('A').expect("A"),
                plain.find('B').expect("B"),
                plain.find('C').expect("C"),
            );
            assert!(a < b && b < c, "{html}: {plain}");
        }
    }

    #[test]
    fn a_table_inside_hidden_markup_does_not_shift_the_later_table_choice() {
        let doc = RichBody::from_html(
            "<head><table><tr><td rowspan=\"2\">hidden</td></tr></table></head>             <table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table>",
        );
        assert_eq!(
            doc.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableRow)
                .count(),
            2,
            "{doc:?}"
        );
        assert!(doc.to_markdown().contains("| Day |"), "{doc:?}");
        assert!(!doc.to_plain().contains("hidden"), "{doc:?}");
    }

    #[test]
    fn a_rejected_layout_table_does_not_hide_a_later_data_table() {
        let doc = RichBody::from_html(
            "<table role=\"presentation\"><tr><td><img src=\"cid:logo\"><br>Ann</td></tr></table>             <table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table>",
        );
        assert_eq!(
            doc.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableRow)
                .count(),
            2,
            "{doc:?}"
        );
        assert!(doc.to_markdown().contains("| Day |"), "{doc:?}");
    }

    #[test]
    fn a_nested_table_inside_a_rejected_layout_table_stays_flat_too() {
        let doc = RichBody::from_html(
            "<table role=\"presentation\"><tr><td><table><tr><th>Day</th></tr><tr><td>Mon</td></tr></table></td></tr></table>",
        );
        assert!(
            !doc.blocks
                .iter()
                .any(|block| block.kind == BlockKind::TableRow),
            "{doc:?}"
        );
        assert!(doc.to_plain().contains("Day"), "{doc:?}");
        assert!(doc.to_plain().contains("Mon"), "{doc:?}");
    }

    #[test]
    fn a_row_header_inside_a_data_row_does_not_make_the_data_a_header() {
        let doc = RichBody::from_html(
            "<table border=\"1\"><tr><th scope=\"row\">Day</th><td>Mon</td></tr></table>",
        );
        let html = doc.to_html();
        assert!(html.contains(">Day</td>"), "{html}");
        assert!(html.contains(">Mon</td>"), "{html}");
        assert!(!html.contains("<th"), "{html}");
    }

    #[test]
    fn pipes_without_a_separator_stay_plain_text() {
        let doc = RichBody::from_markdown("| Day | Dish |\n| Mon | Soup |");
        assert!(!doc.to_html().contains("<table"));
        assert_eq!(doc.to_markdown(), "| Day | Dish |\n| Mon | Soup |");
    }

    #[test]
    fn table_cell_markup_is_escaped_as_text() {
        let doc =
            RichBody::from_markdown("| <script>alert(1)</script> |\n| --- |\n| <img src=x> |");
        let html = doc.to_html();
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<img src=x"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn an_unclosed_html_table_still_ends_at_the_end_of_the_body() {
        let doc = RichBody::from_html("<table border=\"1\"><tr><td>never closed");
        let html = doc.to_html();
        assert!(html.contains("never closed</td>"), "{html}");
        assert_eq!(doc.to_plain(), "| never closed |\n| --- |");
        let layout = RichBody::from_html("<table><tr><td>never closed");
        assert_eq!(layout.to_plain(), "never closed");
    }

    #[test]
    fn empty_table_cells_keep_their_columns() {
        let doc = RichBody::from_markdown("|  |  |\n| --- | --- |\n|  |  |");
        assert_eq!(doc.to_markdown(), "|  |  |\n| --- | --- |\n|  |  |");
        let html = doc.to_html();
        assert_eq!(html.matches("<th").count(), 2, "{html}");
        assert_eq!(html.matches("<td").count(), 2, "{html}");
    }

    #[test]
    fn prose_after_a_table_stays_prose_through_markdown() {
        let mut doc = RichBody::from_markdown("| A |\n| --- |\n| 1 |");
        doc.blocks.push(Block::new(
            BlockKind::Paragraph,
            vec![Span::plain("Kind regards")],
        ));
        let markdown = doc.to_markdown();
        assert!(markdown.contains("| 1 |\n\nKind regards"), "{markdown}");
        let back = RichBody::from_markdown(&markdown);
        assert!(
            !back
                .blocks
                .iter()
                .any(|block| block.text().contains("Kind regards")
                    && block.kind == BlockKind::TableRow),
            "{back:?}"
        );
        assert!(back.to_plain().contains("Kind regards"), "{markdown}");
    }

    #[test]
    fn a_table_and_prose_part_ways_across_quote_depths() {
        // The table sits in the quote, the answer does not: the line after
        // the rows reads back as neither a row nor a quote.
        let mut doc = RichBody::from_markdown("> | A |\n> | --- |\n> | 1 |");
        doc.blocks
            .push(Block::new(BlockKind::Paragraph, vec![Span::plain("mine")]));
        let markdown = doc.to_markdown();
        let back = RichBody::from_markdown(&markdown);
        let mine = back
            .blocks
            .iter()
            .find(|block| block.text().contains("mine"))
            .unwrap_or_else(|| panic!("{markdown}"));
        assert_ne!(mine.kind, BlockKind::TableRow, "{markdown}");
        assert_eq!(mine.quote, 0, "{markdown}");
        // And the other way: prose first, then a quoted table line. The
        // quote mark does not become part of the table.
        let mut doc = RichBody::from_markdown("| A |\n| --- |\n| 1 |");
        let mut quoted = Block::new(BlockKind::Paragraph, vec![Span::plain("theirs")]);
        quoted.quote = 1;
        doc.blocks.push(quoted);
        let markdown = doc.to_markdown();
        let back = RichBody::from_markdown(&markdown);
        let theirs = back
            .blocks
            .iter()
            .find(|block| block.text().contains("theirs"))
            .unwrap_or_else(|| panic!("{markdown}"));
        assert_ne!(theirs.kind, BlockKind::TableRow, "{markdown}");
    }

    #[test]
    fn quoted_plain_text_keeps_no_live_markup_through_markdown() {
        let mut doc = RichBody::default();
        let mut block = Block::new(
            BlockKind::Paragraph,
            vec![Span::plain(
                "see <img src=\"https://t.example/p.gif\"> here",
            )],
        );
        block.quote = 1;
        doc.blocks.push(block);
        let markdown = doc.to_markdown();
        assert!(markdown.contains("\\<img"), "{markdown}");
        let back = RichBody::from_markdown(&markdown);
        assert!(
            !back
                .blocks
                .iter()
                .flat_map(|block| &block.spans)
                .any(|span| span.image.is_some()),
            "{markdown}"
        );
        assert!(back.to_plain().contains("see <img src="), "{markdown}");
    }

    #[test]
    fn a_table_does_not_swallow_the_blocks_after_it() {
        let doc = RichBody::from_markdown("| A |\n| --- |\n| 1 |\n\n- item\n\nafter");
        assert_eq!(
            doc.to_markdown(),
            "| A |\n| --- |\n| 1 |\n\n- item\n\nafter"
        );
        let html = doc.to_html();
        assert!(html.contains("</table><ul"), "{html}");
        assert!(html.contains("<p"), "{html}");
    }

    #[test]
    fn a_table_after_a_paragraph_keeps_its_shape_through_markdown() {
        let doc = RichBody::from_html(
            "<p>Intro<table><tr><th>A</th></tr><tr><td>1</td></tr></table><p>After</p>",
        );
        let markdown = doc.to_markdown();
        let back = RichBody::from_markdown(&markdown);
        let rows = back
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::TableRow)
            .count();
        assert_eq!(rows, 2, "{markdown}");
        assert!(markdown.contains("Intro\n\n| A |"), "{markdown}");
    }

    #[test]
    fn a_table_row_survives_a_saved_draft() {
        let doc = RichBody::from_markdown("| Day | Dish |\n| --- | ---: |\n| Mon | a \\| b |");
        let saved = serde_json::to_string(&doc).expect("the draft serializes");
        let back: RichBody = serde_json::from_str(&saved).expect("the draft deserializes");
        assert_eq!(back, doc);
        assert_eq!(back.to_html(), doc.to_html());
    }

    fn rows(doc: &RichBody) -> usize {
        doc.blocks
            .iter()
            .filter(|block| block.kind == BlockKind::TableRow)
            .count()
    }

    /// One row of `n` header cells over `n` rows of one cell each.
    fn lopsided(n: usize) -> String {
        format!(
            "<table><tr>{}</tr>{}</table>",
            "<th>h</th>".repeat(n),
            "<tr><td>x</td></tr>".repeat(n)
        )
    }

    #[test]
    fn a_table_that_padding_would_blow_up_is_not_read_as_rows() {
        let doc = RichBody::from_html(&lopsided(2000));
        assert_eq!(rows(&doc), 0);
        assert!(doc.to_html().len() < 200_000, "{}", doc.to_html().len());
        assert!(doc.to_plain().len() < 40_000, "{}", doc.to_plain().len());
        // Under the cap it is still a table.
        assert_eq!(rows(&RichBody::from_html(&lopsided(100))), 101);
        // A large table with nothing missing needs no padding.
        let full = format!("<tr>{}</tr>", "<th>x</th>".repeat(20)).repeat(1000);
        assert_eq!(
            rows(&RichBody::from_html(&format!("<table>{full}</table>"))),
            1000
        );
    }

    #[test]
    fn the_cap_on_padding_covers_every_table_in_the_message() {
        let doc = RichBody::from_html(&lopsided(100).repeat(4));
        assert_eq!(rows(&doc), 101);
        // Two that touch in a list are padded each to its own width.
        let wide = "<th>x</th>".repeat(1000);
        let long = "<tr><th>x</th></tr>".repeat(1000);
        for (open, close) in [
            ("<ul>", "</ul>"),
            ("<ul><li>", "</li></ul>"),
            ("<pre>", "</pre>"),
        ] {
            let doc = RichBody::from_html(&format!(
                "{open}<table><tr>{wide}</tr></table><table>{long}</table>{close}"
            ));
            assert_eq!(rows(&doc), 1001);
            assert!(doc.to_plain().len() < 40_000, "{}", doc.to_plain().len());
            assert!(doc.to_html().len() < 400_000, "{}", doc.to_html().len());
        }
        // A wide table followed by narrow ones does not widen them.
        let html = format!(
            "<table><tr>{}</tr></table>{}",
            "<th>h</th>".repeat(2000),
            "<table border=1><tr><td>x</td></tr></table>".repeat(2000)
        );
        let size = RichBody::from_html(&html).to_html().len();
        assert!(size < 2_000_000, "{size}");
    }

    #[test]
    fn a_border_nobody_can_see_makes_no_grid() {
        let table = |attributes: &str| {
            let html = format!("<table {attributes}><tr><td>Tel</td><td>123</td></tr></table>");
            rows(&RichBody::from_html(&html))
        };
        for unseen in [
            "style=\"border:0 solid #000\"",
            "style=\"border:0px solid\"",
            "style=\"border-width:0;border-style:solid\"",
            "border=\"0px\"",
            "border=\"0\"",
            "style=\"border-image:url(solid.png)\"",
        ] {
            assert_eq!(table(unseen), 0, "{unseen}");
        }
        for seen in [
            "border",
            "border=\"1\"",
            "style=\"border:0.5px solid\"",
            "style=\"border-style:solid\"",
            "style=\"border-bottom:1px solid rgb(0, 0, 0)\"",
            "style=\"border:solid rgb(0, 0, 0)\"",
        ] {
            assert_eq!(table(seen), 1, "{seen}");
        }
    }

    #[test]
    fn a_line_break_in_a_cell_keeps_a_table_with_a_header() {
        for (cell, plain) in [
            ("hot<br>and sour", "| Soup | hot and sour |"),
            ("<br>", "| Soup |  |"),
            ("<pre>hot\nand sour</pre>", "| Soup | hot and sour |"),
            ("<p>hot</p><p>and sour</p>", "| Soup | hot and sour |"),
            (
                "<div>hot</div><div>and sour</div>",
                "| Soup | hot and sour |",
            ),
            (
                "<ul><li>hot</li><li>and sour</li></ul>",
                "| Soup | hot and sour |",
            ),
            ("<h2>hot</h2>and sour", "| Soup | hot and sour |"),
        ] {
            let doc = RichBody::from_html(&format!(
                "<table><tr><th>Item</th><th>Note</th></tr><tr><td>Soup</td><td>{cell}</td></tr></table>"
            ));
            assert!(doc.to_plain().contains(plain), "{cell}: {}", doc.to_plain());
        }
        let bordered = RichBody::from_html(
            "<table border=1><tr><td>Soup</td><td>hot<br>and sour</td></tr></table>",
        );
        assert_eq!(rows(&bordered), 0, "{bordered:?}");
    }

    #[test]
    fn a_table_under_any_line_keeps_its_grid() {
        let kinds = [
            BlockKind::Paragraph,
            BlockKind::Heading(2),
            BlockKind::Bullet,
            BlockKind::Numbered,
            BlockKind::Code,
        ];
        let table = RichBody::from_markdown("| A |\n| --- |\n| 1 |").blocks;
        for kind in kinds {
            for above in 0..3 {
                for below in 0..3 {
                    for align in [Align::Left, Align::Center] {
                        let mut line = Block::new(kind, vec![Span::plain("words")]).quoted(above);
                        line.align = align;
                        let mut blocks = vec![line];
                        blocks.extend(table.iter().map(|row| row.clone().quoted(below)));
                        let doc = RichBody { blocks };
                        for text in [doc.to_markdown(), doc.to_plain()] {
                            let back = RichBody::from_markdown(&text);
                            assert_eq!(rows(&back), 2, "{kind:?} {above} {below}: {text:?}");
                            assert!(!text.contains("\n\n\n"), "{text:?}");
                        }
                        let markdown = doc.to_markdown();
                        let again = RichBody::from_markdown(&markdown).to_markdown();
                        assert_eq!(
                            RichBody::from_markdown(&again).to_markdown(),
                            again,
                            "{kind:?} {above} {below}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_empty_body_knows_it_is_empty() {
        assert!(RichBody::default().is_empty());
        assert!(RichBody::from_markdown("   \n\n").is_empty());
        assert!(!RichBody::from_markdown("hi").is_empty());
    }

    #[test]
    fn a_picture_in_a_code_block_goes_out_as_a_picture() {
        let body = RichBody {
            blocks: vec![Block::new(
                BlockKind::Code,
                vec![Span::plain("x < 1 "), Span::image("a cat", "cid:p@x")],
            )],
        };
        let html = body.to_html();
        assert!(html.contains("x &lt; 1 <img"), "{html}");
        assert!(html.contains("cid:p@x"), "{html}");
        assert_eq!(RichBody::from_html(&html), body);
    }

    #[test]
    fn a_table_row_wider_than_its_header_keeps_every_cell() {
        for markdown in [
            "| a | b |\n|---|---|\n| 1 | 2 | 3 |",
            "a | b\n---|---\n1 | 2 | 3",
            "> | a | b |\n> |---|---|\n> | 1 | 2 | 3 |",
        ] {
            let html = crate::compose::markdown_to_html(markdown);
            assert!(html.contains(">3</td>"), "{markdown:?}: {html}");
            let html = RichBody::from_markdown(markdown).to_html();
            assert!(html.contains(">3</td>"), "{markdown:?}: {html}");
        }
    }

    /// The cells of each row of `markdown`'s HTML, table by table.
    fn sent_rows(markdown: &str) -> Vec<usize> {
        let html = crate::compose::markdown_to_html(markdown);
        let cells = |row: &str| row.matches("<td").count() + row.matches("<th ").count();
        html.split("</tr>")
            .map(cells)
            .filter(|cells| *cells > 0)
            .collect()
    }

    #[test]
    fn a_table_is_widened_however_its_lines_end_and_wherever_it_sits() {
        for (markdown, cells) in [
            ("| a | b |\r|---|---|\r| 1 | 2 |", 2),
            ("Hi\n\n| a | b |\r|---|---|\r| 1 | 2 | 3 |\r\rbye\nnow", 3),
            ("| a | b |\r\n|---|---|\r\n| 1 | 2 |\r\n", 2),
            ("| a | b |\r\n|---|---|\r\n| 1 | 2 | 3 |\r\n", 3),
            ("- | a | b |\n  |---|---|\n  | 1 | 2 |", 2),
            ("1. | a | b |\n   |---|---|\n   | 1 | 2 | 3 |", 3),
            ("> - | a | b |\n>   |---|---|\n>   | 1 | 2 |", 2),
            ("| a | b \\|\n|---|---|\n| 1 | 2 | 3 |", 3),
        ] {
            assert_eq!(sent_rows(markdown), [cells, cells], "{markdown:?}");
            let body = RichBody::from_markdown(markdown);
            let row = body.blocks.iter().find(|b| b.kind == BlockKind::TableRow);
            assert_eq!(row.unwrap().table_cells().len(), cells, "{markdown:?}");
        }
    }

    #[test]
    fn many_small_tables_are_widened_in_one_pass() {
        let markdown = "| a | b |\n|---|---|\n| 1 | 2 | 3 |\n\n".repeat(20_000);
        let widened = widen_tables(&markdown);
        assert_eq!(widened.matches("| a | b |  |").count(), 20_000);
        assert_eq!(widened.matches("|---|---| --- |").count(), 20_000);
    }

    #[test]
    fn one_very_wide_row_does_not_multiply_the_message() {
        let markdown = format!(
            "| a |\n|---|\n|{}\n{}",
            " x |".repeat(1_000),
            "| 1 |\n".repeat(1_000)
        );
        assert_eq!(widen_tables(&markdown), markdown.as_str());
        let html = crate::compose::markdown_to_html(&markdown);
        assert!(html.len() < 40 * markdown.len(), "{}", html.len());
    }
}
