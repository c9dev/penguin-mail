//! Rich text inside the composer's text buffer: the tags that draw each
//! style, and the two conversions between the buffer and a [`RichBody`].
//!
//! Every style the writer applies is a named tag, and every line carries
//! the tag of its kind, so the buffer holds the whole body on its own. A
//! list line also starts with a marker the writer cannot edit, because
//! GTK draws no bullets of its own.

use gtk::prelude::*;
use gtk::{gdk, glib, pango};

use mailrs_domain::translate::gettext;

use super::table::PlacedTable;
use super::web_picture;
use mailrs_client::compose::OutgoingAttachment;
use mailrs_client::richtext::{
    Align, Block, BlockKind, Font, RichBody, Span, Style, TableRow, hex_color, parse_color,
};

/// A picture shown in the text: the anchor it sits in, where the picture
/// comes from, and the words that describe it, which go out as its alt
/// text.
#[derive(Debug, Clone)]
pub struct Placed {
    pub anchor: gtk::TextChildAnchor,
    /// The `cid:` the message refers to the picture by, or the address the
    /// message names it by when the bytes stay on someone else's computer.
    pub src: String,
    pub alt: String,
}

impl Placed {
    /// The picture as a span of the body.
    pub fn span(&self) -> Span {
        Span::image(self.alt.as_str(), self.src.as_str())
    }
}

/// The pictures shown in the text.
pub type Anchors = Vec<Placed>;

/// Names `picture` for a screen reader by `alt`, the words that describe
/// it, or as a picture when there are none.
pub fn describe(picture: &gtk::Picture, alt: &str) {
    picture.set_alternative_text(Some(alt));
    let name = match alt.trim() {
        "" => gettext("Picture"),
        alt => alt.to_string(),
    };
    picture.update_property(&[gtk::accessible::Property::Label(&name)]);
}

/// The tag on the bullet or number a list line starts with.
pub const MARKER: &str = "marker";
/// Link tags carry their target in the name, one tag per address.
const LINK: &str = "link:";
const COLOR: &str = "color:";
const HIGHLIGHT: &str = "highlight:";
const FONT: &str = "font:";
const SIZE: &str = "size:";
/// The style tags, in the order the formatting bar shows them.
pub const STYLES: [&str; 5] = ["bold", "italic", "strike", "underline", "code"];
/// The line kinds, as tag names.
const BLOCKS: [&str; 8] = [
    "paragraph",
    "heading1",
    "heading2",
    "heading3",
    "bullet",
    "numbered",
    "code-block",
    "table-row",
];
/// The deepest quote the editor indents for. A line quoted deeper still
/// keeps its true depth, drawn at this indent.
const MAX_INDENT: u8 = 6;
/// A quote depth's tag name starts with this and ends with the depth. A
/// line carries one of them beside its kind, so a quoted bullet is still a
/// bullet.
const QUOTE: &str = "quote";

pub fn block_tag(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Paragraph => "paragraph",
        BlockKind::Heading(1) => "heading1",
        BlockKind::Heading(2) => "heading2",
        BlockKind::Heading(_) => "heading3",
        BlockKind::Bullet => "bullet",
        BlockKind::Numbered => "numbered",
        BlockKind::Code => "code-block",
        BlockKind::TableRow => "table-row",
    }
}

fn block_kind(tag: &str) -> Option<BlockKind> {
    Some(match tag {
        "paragraph" => BlockKind::Paragraph,
        "heading1" => BlockKind::Heading(1),
        "heading2" => BlockKind::Heading(2),
        "heading3" => BlockKind::Heading(3),
        "bullet" => BlockKind::Bullet,
        "numbered" => BlockKind::Numbered,
        "code-block" => BlockKind::Code,
        "table-row" => BlockKind::TableRow,
        _ => return None,
    })
}

/// The tag a line's alignment carries. Left is the absence of a tag: it
/// is what the text does with nothing on it.
fn align_tag(align: Align) -> Option<&'static str> {
    match align {
        Align::Left => None,
        Align::Center => Some("align-center"),
        Align::Right => Some("align-right"),
        Align::Justify => Some("align-justify"),
    }
}

/// The alignment a tag name stands for, beside [`align_tag`]: the tag
/// table holds the three of them even when left has none.
fn align_of(name: &str) -> Option<Align> {
    Some(match name {
        "align-center" => Align::Center,
        "align-right" => Align::Right,
        "align-justify" => Align::Justify,
        _ => return None,
    })
}

/// The tag names alignment uses, to clear them all before one goes on.
const ALIGNS: [&str; 3] = ["align-center", "align-right", "align-justify"];

/// A table row's shape rides in a tag of this prefix. The tag has no look
/// of its own; it only keeps the header, the column alignments and the
/// cell lengths with the line while GTK owns the text.
const TABLE_SHAPE: &str = "table-shape:";
/// The prefix of the tags on the bars that really separate cells. They
/// have no look: their only job is to keep a pipe inside a cell from
/// reading as a new column after the writer edits the row.
const TABLE_SEPARATOR: &str = "table-separator:";

fn align_mark(align: Align) -> char {
    match align {
        Align::Left => 'l',
        Align::Center => 'c',
        Align::Right => 'r',
        Align::Justify => 'j',
    }
}

fn marked_align(mark: char) -> Option<Align> {
    Some(match mark {
        'l' => Align::Left,
        'c' => Align::Center,
        'r' => Align::Right,
        'j' => Align::Justify,
        _ => return None,
    })
}

/// The shape tag's name for one row: header as 0 or 1, alignments as
/// letters, and cell lengths as bytes divided by commas.
fn table_shape_name(row: &TableRow) -> String {
    let alignments: String = row
        .alignments
        .iter()
        .map(|align| align_mark(*align))
        .collect();
    let lengths: Vec<String> = row.cell_lengths.iter().map(usize::to_string).collect();
    format!(
        "{TABLE_SHAPE}{}:{}:{}",
        u8::from(row.header),
        alignments,
        lengths.join(",")
    )
}

/// The shape a tag name holds, beside [`table_shape_name`].
fn table_shape_of(name: &str) -> Option<TableRow> {
    let coded = name.strip_prefix(TABLE_SHAPE)?;
    let mut parts = coded.split(':');
    let header = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let alignments: Option<Vec<Align>> = parts.next()?.chars().map(marked_align).collect();
    let cell_lengths: Option<Vec<usize>> = parts
        .next()?
        .split(',')
        .filter(|part| !part.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok();
    if parts.next().is_some() {
        return None;
    }
    Some(TableRow {
        header,
        alignments: alignments?,
        cell_lengths: cell_lengths?,
    })
}

/// The tag for a table row's shape, made the first time that shape is used.
fn table_shape_tag(buffer: &gtk::TextBuffer, row: &TableRow) -> gtk::TextTag {
    let name = table_shape_name(row);
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder().name(&name).build();
    buffer.tag_table().add(&tag);
    tag
}

/// The tag for one real cell separator, made the first time it is used.
fn table_separator_tag(buffer: &gtk::TextBuffer, index: usize) -> gtk::TextTag {
    let name = format!("{TABLE_SEPARATOR}{index}");
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder().name(&name).build();
    buffer.tag_table().add(&tag);
    tag
}

/// The shape tag on `line`, when it carries one.
fn table_shape_at(buffer: &gtk::TextBuffer, line: i32) -> Option<TableRow> {
    buffer.iter_at_line(line).and_then(|start| {
        start
            .tags()
            .iter()
            .find_map(|tag| tag.name().as_deref().and_then(table_shape_of))
    })
}

/// The byte offsets of a row's real cell separators, when its recorded
/// lengths still land on separator characters in `flat`.
fn table_separator_bytes(row: &TableRow, flat: &str) -> Option<Vec<usize>> {
    if row.cell_lengths.is_empty() {
        return None;
    }
    let separators = 3_usize.checked_mul(row.cell_lengths.len() - 1)?;
    let expected = row
        .cell_lengths
        .iter()
        .try_fold(separators, |total, length| total.checked_add(*length))?;
    if expected != flat.len() {
        return None;
    }
    let mut offsets = Vec::with_capacity(row.cell_lengths.len() - 1);
    let mut at: usize = 0;
    for length in row.cell_lengths.iter().take(row.cell_lengths.len() - 1) {
        at += length;
        if !flat.is_char_boundary(at) || flat.get(at..at + 3) != Some(" | ") {
            return None;
        }
        offsets.push(at);
        at += 3;
    }
    Some(offsets)
}

/// The character offsets of a row's real cell separators, when its shape
/// still matches its text. GTK counts offsets in characters while the
/// row's shape counts bytes, so the conversion happens here rather than
/// in the row itself.
fn table_separator_offsets(block: &Block) -> Vec<usize> {
    if block.kind != BlockKind::TableRow {
        return Vec::new();
    }
    let Some(row) = &block.table else {
        return Vec::new();
    };
    // shortcut: edited picture rows fall back to visible bars until editing tracks picture positions.
    if block.spans.iter().any(|span| span.image.is_some()) {
        return Vec::new();
    }
    let flat: String = block.spans.iter().map(|span| span.text.as_str()).collect();
    table_separator_bytes(row, &flat).map_or_else(Vec::new, |offsets| {
        offsets
            .iter()
            .map(|offset| flat[..*offset].chars().count())
            .collect()
    })
}

/// Whether the row's recorded lengths still land on real separators in
/// the flattened spans.
fn table_shape_intact(row: &TableRow, spans: &[Span]) -> bool {
    let flat: String = spans.iter().map(|span| span.text.as_str()).collect();
    table_separator_bytes(row, &flat).is_some()
}

/// The row shape with its cell lengths measured again at the separators
/// the writer's buffer still marks as real. Positions are byte offsets in
/// the flattened spans.
fn table_shape_measured(row: &TableRow, spans: &[Span], separators: &[usize]) -> TableRow {
    if separators.is_empty() || table_shape_intact(row, spans) {
        return row.clone();
    }
    let flat: String = spans.iter().map(|span| span.text.as_str()).collect();
    let mut lengths = Vec::with_capacity(separators.len() + 1);
    let mut at: usize = 0;
    for separator in separators {
        let end = separator.checked_add(3).unwrap_or(usize::MAX);
        if *separator < at || end > flat.len() || flat.get(*separator..end) != Some(" | ") {
            return row.clone();
        }
        lengths.push(separator - at);
        at = end;
    }
    lengths.push(flat.len() - at);
    TableRow {
        cell_lengths: lengths,
        ..row.clone()
    }
}

/// Takes a line's table tags off, its separator marks too when `separators`.
fn remove_table_tags(
    buffer: &gtk::TextBuffer,
    start: &gtk::TextIter,
    end: &gtk::TextIter,
    separators: bool,
) {
    let mut stale = Vec::new();
    buffer.tag_table().foreach(|tag| {
        if tag.name().is_some_and(|name| {
            name.starts_with(TABLE_SHAPE) || (separators && name.starts_with(TABLE_SEPARATOR))
        }) {
            stale.push(tag.clone());
        }
    });
    for tag in stale {
        buffer.remove_tag(&tag, start, end);
    }
}

/// Puts a row's shape tag on `line`, leaving its separator marks as they
/// are when only the words describing a picture changed.
pub fn retag_table_shape(buffer: &gtk::TextBuffer, line: i32, row: &TableRow) {
    let Some((start, end)) = line_bounds(buffer, line) else {
        return;
    };
    remove_table_tags(buffer, &start, &end, false);
    let tag = table_shape_tag(buffer, row);
    buffer.apply_tag(&tag, &start, &end);
}

/// Puts a row's shape and separator tags on `line`, replacing the ones it
/// had, or takes them off when `row` is `None`.
fn set_table_shape(
    buffer: &gtk::TextBuffer,
    line: i32,
    row: Option<&TableRow>,
    separators: &[usize],
) {
    let Some((start, end)) = line_bounds(buffer, line) else {
        return;
    };
    remove_table_tags(buffer, &start, &end, true);
    if let Some(row) = row {
        let tag = table_shape_tag(buffer, row);
        buffer.apply_tag(&tag, &start, &end);
        for (index, offset) in separators.iter().enumerate() {
            let mut from = start;
            from.forward_chars(*offset as i32);
            let mut to = from;
            to.forward_chars(3);
            if to <= end {
                let tag = table_separator_tag(buffer, index);
                buffer.apply_tag(&tag, &from, &to);
            }
        }
    }
}

/// Puts the table tags of `block` on `line`.
fn set_table_block(buffer: &gtk::TextBuffer, line: i32, block: &Block) {
    let row = (block.kind == BlockKind::TableRow)
        .then_some(block.table.as_ref())
        .flatten();
    set_table_shape(buffer, line, row, &table_separator_offsets(block));
}

/// Puts a block's kind, alignment, quote depth and table shape on `line`.
pub fn set_block(buffer: &gtk::TextBuffer, line: i32, block: &Block) {
    set_kind(buffer, line, block.kind);
    set_align(buffer, line, block.align);
    set_quote(buffer, line, block.quote);
    set_table_block(buffer, line, block);
}

/// Adds the five inline style tags to `buffer`: the small editors of a
/// table's cells carry exactly these, and the body carries them among
/// its own.
pub fn install_styles(buffer: &gtk::TextBuffer) {
    let table = buffer.tag_table();
    let add = |tag: gtk::TextTag| table.add(&tag);
    add(gtk::TextTag::builder().name("bold").weight(700).build());
    add(gtk::TextTag::builder()
        .name("italic")
        .style(pango::Style::Italic)
        .build());
    add(gtk::TextTag::builder()
        .name("strike")
        .strikethrough(true)
        .build());
    add(gtk::TextTag::builder()
        .name("underline")
        .underline(pango::Underline::Single)
        .build());
    add(gtk::TextTag::builder()
        .name("code")
        .family("monospace")
        .scale(0.94)
        .build());
}

/// Adds every tag the rich body needs to `buffer`.
pub fn install(buffer: &gtk::TextBuffer) {
    let weak = buffer.downgrade();
    // shortcut: the handler outlives its composer as a dead weak ref, a few
    // bytes a window; disconnect on close if composers ever number in the
    // thousands.
    adw::StyleManager::default().connect_dark_notify(move |style| {
        if let Some(buffer) = weak.upgrade() {
            reshade(&buffer, style.is_dark());
        }
    });
    let table = buffer.tag_table();
    let add = |tag: gtk::TextTag| table.add(&tag);
    install_styles(buffer);
    add(gtk::TextTag::builder().name("paragraph").build());
    for (name, scale, above) in [
        ("heading1", 1.5, 14),
        ("heading2", 1.3, 12),
        ("heading3", 1.15, 10),
    ] {
        add(gtk::TextTag::builder()
            .name(name)
            .weight(800)
            .scale(scale)
            .pixels_above_lines(above)
            .pixels_below_lines(2)
            .build());
    }
    for name in ["bullet", "numbered"] {
        add(gtk::TextTag::builder()
            .name(name)
            .left_margin(32)
            .indent(-16)
            .pixels_below_lines(2)
            .build());
    }
    add(gtk::TextTag::builder()
        .name("code-block")
        .family("monospace")
        .scale(0.94)
        .left_margin(26)
        .build());
    add(gtk::TextTag::builder().name("table-row").build());
    // Justification is the line's whatever the span coverage is: the tag
    // touching any character of the line turns the whole line.
    for (name, justification) in [
        ("align-center", gtk::Justification::Center),
        ("align-right", gtk::Justification::Right),
        ("align-justify", gtk::Justification::Fill),
    ] {
        add(gtk::TextTag::builder()
            .name(name)
            .justification(justification)
            .build());
    }
    // After the kinds, so a quoted bullet keeps the quote's margin.
    for depth in 1..=MAX_INDENT {
        quote_tag(buffer, depth);
    }
    add(gtk::TextTag::builder().name(MARKER).editable(false).build());
}

/// The tag for `url`, made the first time that address is used.
pub fn link_tag(buffer: &gtk::TextBuffer, url: &str) -> gtk::TextTag {
    let name = format!("{LINK}{url}");
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder()
        .name(&name)
        .foreground("#1c71d8")
        .underline(pango::Underline::Single)
        .build();
    buffer.tag_table().add(&tag);
    tag
}

/// The tag painting text `color`, made the first time that color is used.
pub fn color_tag(buffer: &gtk::TextBuffer, color: [u8; 3]) -> gtk::TextTag {
    let name = format!("{COLOR}{}", hex_color(color));
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder()
        .name(&name)
        .foreground(shown(color, adw::StyleManager::default().is_dark()))
        .build();
    buffer.tag_table().add(&tag);
    tag
}

/// How the composer draws `color`: as chosen, except that a dark color on
/// the dark theme is lightened until it reads. The mail keeps the color
/// as chosen, so only what the writer sees changes.
fn shown(color: [u8; 3], dark: bool) -> String {
    // The dark theme's text background is about #242424. 0.45 gives 6.6:1
    // against it and still 3.5:1 on a highlight's dark tint.
    const READABLE: f64 = 0.45;
    let luminance = |c: [f64; 3]| {
        let [r, g, b] = c.map(|v| {
            let v = v / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let base = color.map(f64::from);
    let mut shown = base;
    let mut towards_white = 0.0;
    while dark && luminance(shown) < READABLE && towards_white < 1.0 {
        towards_white += 0.05;
        shown = base.map(|v| v + (255.0 - v) * towards_white);
    }
    hex_color(shown.map(|v| v.round() as u8))
}

/// The background a highlight is drawn on: the pastel as chosen, or on the
/// dark theme a quarter of it over the composer's dark background, so the
/// theme's light text and the lightened text colors stay readable on it.
fn tinted(color: [u8; 3], dark: bool) -> String {
    if !dark {
        return hex_color(color);
    }
    hex_color(color.map(|v| (f64::from(v) * 0.25 + 36.0 * 0.75).round() as u8))
}

/// Gives every color and highlight tag the look that reads on the theme
/// now in force, for when the writer switches between light and dark.
fn reshade(buffer: &gtk::TextBuffer, dark: bool) {
    buffer.tag_table().foreach(|tag| {
        let Some(name) = tag.name() else { return };
        if let Some(color) = name.strip_prefix(COLOR).and_then(parse_color) {
            tag.set_foreground(Some(&shown(color, dark)));
        } else if let Some(color) = name.strip_prefix(HIGHLIGHT).and_then(parse_color) {
            tag.set_background(Some(&tinted(color, dark)));
        }
    });
}

/// The tag highlighting text on `color`, made the first time it is used.
pub fn highlight_tag(buffer: &gtk::TextBuffer, color: [u8; 3]) -> gtk::TextTag {
    let hex = hex_color(color);
    let name = format!("{HIGHLIGHT}{hex}");
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder()
        .name(&name)
        .background(tinted(color, adw::StyleManager::default().is_dark()))
        .build();
    buffer.tag_table().add(&tag);
    tag
}

/// The tag setting text in `font`, made the first time it is used.
pub fn font_tag(buffer: &gtk::TextBuffer, font: Font) -> gtk::TextTag {
    let name = format!("{FONT}{}", font.name());
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    // Pango takes the same fallback list the mail carries, minus the quotes.
    let tag = gtk::TextTag::builder()
        .name(&name)
        .family(font.css().replace('\'', ""))
        .build();
    buffer.tag_table().add(&tag);
    tag
}

/// The tag setting text `points` high, made the first time it is used.
pub fn size_tag(buffer: &gtk::TextBuffer, points: u8) -> gtk::TextTag {
    let name = format!("{SIZE}{points}");
    if let Some(tag) = buffer.tag_table().lookup(&name) {
        return tag;
    }
    let tag = gtk::TextTag::builder()
        .name(&name)
        .size_points(f64::from(points))
        .build();
    buffer.tag_table().add(&tag);
    tag
}

/// Sets the font on the range to `font`, or takes it off when `None`.
pub fn set_font(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    font: Option<Font>,
) {
    replace(buffer, from, to, FONT, font.map(|f| font_tag(buffer, f)));
}

/// Sets the size on the range to `points`, or takes it off when `None`.
pub fn set_size(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    points: Option<u8>,
) {
    replace(buffer, from, to, SIZE, points.map(|p| size_tag(buffer, p)));
}

/// Sets the color tags named by `prefix` on the range to exactly `color`:
/// the others come off, since one color replaces another rather than
/// mixing with it.
fn paint(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    prefix: &str,
    color: Option<[u8; 3]>,
) {
    let tag = color.map(|color| match prefix {
        COLOR => color_tag(buffer, color),
        _ => highlight_tag(buffer, color),
    });
    replace(buffer, from, to, prefix, tag);
}

/// Puts `tag` on the range in place of every other tag named by `prefix`.
fn replace(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    prefix: &str,
    tag: Option<gtk::TextTag>,
) {
    let mut stale = Vec::new();
    buffer.tag_table().foreach(|tag| {
        if tag.name().is_some_and(|name| name.starts_with(prefix)) {
            stale.push(tag.clone());
        }
    });
    for tag in stale {
        buffer.remove_tag(&tag, from, to);
    }
    if let Some(tag) = tag {
        buffer.apply_tag(&tag, from, to);
    }
}

/// Paints the range `color`, or takes its text color off when `None`.
pub fn paint_color(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    color: Option<[u8; 3]>,
) {
    paint(buffer, from, to, COLOR, color);
}

/// Highlights the range on `color`, or takes its highlight off when `None`.
pub fn paint_highlight(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    color: Option<[u8; 3]>,
) {
    paint(buffer, from, to, HIGHLIGHT, color);
}

/// The names of the tags a span owns beyond the fixed ones: its link, color,
/// highlight, font and size. They are made on first use.
fn dynamic_tags(buffer: &gtk::TextBuffer, span: &Span) -> Vec<String> {
    let style = span.style;
    [
        span.link.as_ref().map(|url| link_tag(buffer, url)),
        style.color.map(|c| color_tag(buffer, c)),
        style.highlight.map(|c| highlight_tag(buffer, c)),
        style.font.map(|f| font_tag(buffer, f)),
        style.size.map(|pt| size_tag(buffer, pt)),
    ]
    .into_iter()
    .flatten()
    .filter_map(|tag| tag.name().map(|n| n.to_string()))
    .collect()
}

/// Whether `tag` belongs to the rich body: a style, a link, a line kind or
/// a list marker. The spelling checker's tags do not.
fn is_body_tag(tag: &gtk::TextTag) -> bool {
    tag.name().is_some_and(|name| {
        STYLES.contains(&name.as_str())
            || BLOCKS.contains(&name.as_str())
            || ALIGNS.contains(&name.as_str())
            || quote_depth(&name).is_some()
            || name == MARKER
            || name.starts_with(LINK)
            || name.starts_with(COLOR)
            || name.starts_with(HIGHLIGHT)
            || name.starts_with(TABLE_SHAPE)
            || name.starts_with(TABLE_SEPARATOR)
            || name.starts_with(FONT)
            || name.starts_with(SIZE)
    })
}

/// The body's tags on the text from `from` to `to`, as runs: a length in
/// characters and the tags over it.
pub fn tag_runs(from: &gtk::TextIter, to: &gtk::TextIter) -> Vec<(i32, Vec<gtk::TextTag>)> {
    let mut runs = Vec::new();
    let mut at = *from;
    while at < *to {
        let mut next = at;
        if !next.forward_to_tag_toggle(None::<&gtk::TextTag>) || next > *to {
            next = *to;
        }
        let tags: Vec<gtk::TextTag> = at.tags().into_iter().filter(is_body_tag).collect();
        runs.push((next.offset() - at.offset(), tags));
        at = next;
    }
    runs
}

/// Puts `runs`, as [`tag_runs`] read them, on the text from offset `at`.
pub fn apply_runs(buffer: &gtk::TextBuffer, at: i32, runs: &[(i32, Vec<gtk::TextTag>)]) {
    let mut start = at;
    for (length, tags) in runs {
        let (from, to) = (
            buffer.iter_at_offset(start),
            buffer.iter_at_offset(start + length),
        );
        for tag in tags {
            buffer.apply_tag(tag, &from, &to);
        }
        start += length;
    }
}

/// The styles and link on the character at `iter`.
pub fn style_at(iter: &gtk::TextIter) -> (Style, Option<String>) {
    let mut style = Style::default();
    let mut link = None;
    for tag in iter.tags() {
        let Some(name) = tag.name() else { continue };
        match name.as_str() {
            "bold" => style.bold = true,
            "italic" => style.italic = true,
            "strike" => style.strike = true,
            "underline" => style.underline = true,
            "code" => style.code = true,
            other => {
                if let Some(url) = other.strip_prefix(LINK) {
                    link = Some(url.to_string());
                } else if let Some(hex) = other.strip_prefix(COLOR) {
                    style.color = parse_color(hex);
                } else if let Some(hex) = other.strip_prefix(HIGHLIGHT) {
                    style.highlight = parse_color(hex);
                } else if let Some(family) = other.strip_prefix(FONT) {
                    style.font = Font::ALL.into_iter().find(|f| f.name() == family);
                } else if let Some(points) = other.strip_prefix(SIZE) {
                    style.size = points.parse().ok();
                }
            }
        }
    }
    (style, link)
}

/// What text typed at `iter` should look like: the style of the character
/// before it, which is how a word carries its styling on as you type, or
/// of the character after it at the start of a line.
pub fn style_before(iter: &gtk::TextIter) -> (Style, Option<String>) {
    let mut probe = *iter;
    if !probe.starts_line() {
        probe.backward_char();
    }
    if probe
        .tags()
        .iter()
        .any(|t| t.name().as_deref() == Some(MARKER))
    {
        return (Style::default(), None);
    }
    let (style, link) = style_at(&probe);
    // Typing at either edge of a link leaves it: the link goes on only
    // where the characters on both sides carry it.
    let link = link.filter(|url| {
        let mut before = *iter;
        before.backward_char()
            && style_at(&before).1.as_deref() == Some(url.as_str())
            && style_at(iter).1.as_deref() == Some(url.as_str())
    });
    (style, link)
}

/// Takes the line's kind tags off, leaving its text alone: a bullet or
/// number whose marker an Undo took out is a plain line again.
pub fn clear_kind(buffer: &gtk::TextBuffer, line: i32) {
    if let Some((start, end)) = line_bounds(buffer, line) {
        for tag in BLOCKS {
            buffer.remove_tag_by_name(tag, &start, &end);
        }
    }
}

/// The kind of line `line`.
pub fn kind_at(buffer: &gtk::TextBuffer, line: i32) -> BlockKind {
    buffer
        .iter_at_line(line)
        .map_or(BlockKind::Paragraph, |start| kind_of(&start))
}

/// The kind of line the character at `iter` carries.
pub fn kind_of(iter: &gtk::TextIter) -> BlockKind {
    iter.tags()
        .iter()
        .find_map(|tag| tag.name().as_deref().and_then(block_kind))
        .unwrap_or(BlockKind::Paragraph)
}

/// The depth a quote tag name stands for.
fn quote_depth(name: &str) -> Option<u8> {
    name.strip_prefix(QUOTE)?.parse().ok()
}

/// How many quotes deep the character at `iter` is.
pub fn quote_of(iter: &gtk::TextIter) -> u8 {
    iter.tags()
        .iter()
        .filter_map(|tag| quote_depth(&tag.name()?))
        .max()
        .unwrap_or(0)
}

/// How many quotes deep `line` is, 0 for the writer's own words. A line
/// with no words has no character to carry the tag and reads as 0.
pub fn quote_at(buffer: &gtk::TextBuffer, line: i32) -> u8 {
    buffer
        .iter_at_line(line)
        .map_or(0, |start| quote_of(&start))
}

/// The tag for a line `depth` quotes deep, made the first time that depth
/// is used, if it is quoted at all.
pub fn quote_tag(buffer: &gtk::TextBuffer, depth: u8) -> Option<gtk::TextTag> {
    if depth == 0 {
        return None;
    }
    let name = format!("{QUOTE}{depth}");
    let table = buffer.tag_table();
    if let Some(tag) = table.lookup(&name) {
        return Some(tag);
    }
    let tag = gtk::TextTag::builder()
        .name(&name)
        .left_margin(26 * i32::from(depth.min(MAX_INDENT)))
        .foreground("#777777")
        .style(pango::Style::Italic)
        .build();
    table.add(&tag);
    // A tag made late outranks the links made before it and would grey a
    // quoted link; it takes the place after the deepest one made at start.
    if depth > MAX_INDENT
        && let Some(last) = table.lookup(&format!("{QUOTE}{MAX_INDENT}"))
    {
        tag.set_priority(last.priority() + 1);
    }
    Some(tag)
}

/// Makes `line` `depth` quotes deep, replacing the depth it had.
pub fn set_quote(buffer: &gtk::TextBuffer, line: i32, depth: u8) {
    let Some((start, end)) = line_bounds(buffer, line) else {
        return;
    };
    set_quote_range(buffer, &start, &end, depth);
}

/// Makes the exact stretch `start` to `end` `depth` quotes deep, replacing
/// the quote tags there and leaving what neighbors carry alone.
pub fn set_quote_range(
    buffer: &gtk::TextBuffer,
    start: &gtk::TextIter,
    end: &gtk::TextIter,
    depth: u8,
) {
    let new = quote_tag(buffer, depth);
    let mut tags = Vec::new();
    buffer.tag_table().foreach(|tag| {
        if tag.name().is_some_and(|name| quote_depth(&name).is_some()) {
            tags.push(tag.clone());
        }
    });
    for tag in tags {
        buffer.remove_tag(&tag, start, end);
    }
    if let Some(tag) = new {
        buffer.apply_tag(&tag, start, end);
    }
}

/// Makes `line` sit across the width as `align` says. The newline carries
/// the tag too: an empty line then keeps its alignment, and Enter at the
/// end of one passes it to the next, since the inserted break inherits
/// the tags on both sides of it.
pub fn set_align(buffer: &gtk::TextBuffer, line: i32, align: Align) {
    let Some((start, mut end)) = line_bounds(buffer, line) else {
        return;
    };
    if !end.is_end() {
        end.forward_char();
    }
    for name in ALIGNS {
        buffer.remove_tag_by_name(name, &start, &end);
    }
    if let Some(tag) = align_tag(align) {
        buffer.apply_tag_by_name(tag, &start, &end);
    }
}

/// The alignment of `line`, left when nothing says otherwise.
pub fn align_at(buffer: &gtk::TextBuffer, line: i32) -> Align {
    buffer.iter_at_line(line).map_or(Align::Left, |start| {
        start
            .tags()
            .iter()
            .find_map(|tag| tag.name().as_deref().and_then(align_of))
            .unwrap_or_default()
    })
}

/// The start and end of `line`, whole.
fn line_bounds(buffer: &gtk::TextBuffer, line: i32) -> Option<(gtk::TextIter, gtk::TextIter)> {
    let start = buffer.iter_at_line(line)?;
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    Some((start, end))
}

/// The marker a list line begins with, ready to insert.
fn marker_text(kind: BlockKind, number: usize) -> Option<String> {
    match kind {
        BlockKind::Bullet => Some("• ".to_string()),
        BlockKind::Numbered => Some(format!("{number}. ")),
        _ => None,
    }
}

/// Where the line's text starts, past any marker.
pub fn text_start(buffer: &gtk::TextBuffer, line: i32) -> gtk::TextIter {
    let Some((start, end)) = line_bounds(buffer, line) else {
        return buffer.end_iter();
    };
    let mut iter = start;
    while iter < end
        && iter
            .tags()
            .iter()
            .any(|t| t.name().as_deref() == Some(MARKER))
    {
        iter.forward_char();
    }
    iter
}

/// Whether the line holds nothing but its marker.
pub fn is_empty_line(buffer: &gtk::TextBuffer, line: i32) -> bool {
    let Some((_, end)) = line_bounds(buffer, line) else {
        return true;
    };
    let start = text_start(buffer, line);
    buffer.text(&start, &end, false).trim().is_empty()
}

/// Makes `line` a line of `kind`: its tag, and its marker.
pub fn set_kind(buffer: &gtk::TextBuffer, line: i32, kind: BlockKind) {
    let Some((start, _)) = line_bounds(buffer, line) else {
        return;
    };
    // The marker is new text and carries no quote of its own.
    let quote = quote_at(buffer, line);
    // Out with the old marker, so a bullet does not keep a number.
    let text_at = text_start(buffer, line);
    if text_at.offset() > start.offset() {
        let (mut from, mut to) = (start, text_at);
        buffer.delete(&mut from, &mut to);
    }
    if let Some((start, end)) = line_bounds(buffer, line) {
        for tag in BLOCKS {
            buffer.remove_tag_by_name(tag, &start, &end);
        }
    }
    set_table_shape(buffer, line, None, &[]);
    if let Some(marker) = marker_text(kind, 1) {
        let mut at = buffer
            .iter_at_line(line)
            .unwrap_or_else(|| buffer.end_iter());
        buffer.insert_with_tags_by_name(&mut at, &marker, &[MARKER, block_tag(kind)]);
    }
    if let Some((start, end)) = line_bounds(buffer, line) {
        buffer.apply_tag_by_name(block_tag(kind), &start, &end);
    }
    if quote > 0 {
        set_quote(buffer, line, quote);
    }
}

/// Counts the numbered list again after an edit to lines `first` to
/// `last`, so it reads 1, 2, 3. Returns how many lines it looked at.
///
/// Only the list the edit touched can have changed, so the count starts
/// where that list starts and stops where it ends. Walking the whole
/// buffer on every keystroke cost milliseconds in a long reply.
pub fn renumber(buffer: &gtk::TextBuffer, first: i32, last: i32) -> usize {
    let count = buffer.line_count();
    let last = last.min(count - 1);
    let mut line = first.clamp(0, count - 1);
    let mut looked = 0;
    while line > 0 && kind_at(buffer, line - 1) == BlockKind::Numbered {
        line -= 1;
        looked += 1;
    }
    let mut number = 0;
    while line < count {
        looked += 1;
        if kind_at(buffer, line) != BlockKind::Numbered {
            // Past the edit, a line out of the list ends the work. The
            // edit's own last line does not: it may just have left the
            // list, and the items after it now count from one.
            if line > last {
                break;
            }
            number = 0;
            line += 1;
            continue;
        }
        number += 1;
        let start = buffer
            .iter_at_line(line)
            .unwrap_or_else(|| buffer.end_iter());
        let marker = text_start(buffer, line);
        let wanted = format!("{number}. ");
        if buffer.text(&start, &marker, false) == wanted {
            line += 1;
            continue;
        }
        let quote = quote_at(buffer, line);
        let (mut from, mut to) = (start, marker);
        buffer.delete(&mut from, &mut to);
        let mut at = buffer
            .iter_at_line(line)
            .unwrap_or_else(|| buffer.end_iter());
        buffer.insert_with_tags_by_name(&mut at, &wanted, &[MARKER, "numbered"]);
        if quote > 0 {
            set_quote(buffer, line, quote);
        }
        line += 1;
    }
    looked
}

/// The whole buffer as a rich body.
///
/// It reads a run of characters at a time, from one tag toggle to the
/// next, since every character in a run carries the same tags. Asking each
/// character for its tags took a fifth of a second on a long reply.
pub fn read(buffer: &gtk::TextBuffer, anchors: &Anchors, tables: &[PlacedTable]) -> RichBody {
    read_until(buffer, anchors, tables, buffer.line_count())
}

/// The whole buffer as a rich body, with each block's buffer line.
pub fn read_mapped(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    tables: &[PlacedTable],
) -> MappedBody {
    read_until_mapped(buffer, anchors, tables, buffer.line_count())
}

/// The buffer's lines above `end` as a rich body, for a question about
/// the writer's words that has no need of the history under them.
pub fn read_until(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    tables: &[PlacedTable],
    end: i32,
) -> RichBody {
    read_until_mapped(buffer, anchors, tables, end).body
}

/// What a read gives back, with the buffer line every block sits on: a
/// mounted table reads as one block per row while it holds a single
/// line, so block numbers and line numbers part ways below one.
pub struct MappedBody {
    pub body: RichBody,
    pub lines: Vec<i32>,
}

/// `read_until`, keeping the buffer line of every block alongside.
pub fn read_until_mapped(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    tables: &[PlacedTable],
    end: i32,
) -> MappedBody {
    if end <= 0 {
        return MappedBody {
            body: RichBody::default(),
            lines: Vec::new(),
        };
    }
    let last = end.min(buffer.line_count()) - 1;
    let Some((start, _)) = line_bounds(buffer, 0) else {
        return MappedBody {
            body: RichBody::default(),
            lines: Vec::new(),
        };
    };
    let Some((_, end)) = line_bounds(buffer, last) else {
        return MappedBody {
            body: RichBody::default(),
            lines: Vec::new(),
        };
    };
    read_mapped_range(buffer, anchors, tables, start, end)
}

/// The selected stretch as a rich body, with the buffer line of every block.
fn read_mapped_range(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    tables: &[PlacedTable],
    start: gtk::TextIter,
    end: gtk::TextIter,
) -> MappedBody {
    let mut blocks = Vec::new();
    let mut lines = Vec::new();
    // Deleting a newline can bring words or another table onto the
    // anchor's line. Read each stretch in document order, including
    // pictures and styled text on either side of the grid.
    let mut mounted: Vec<_> = tables
        .iter()
        .filter(|p| !p.anchor.is_deleted())
        .map(|p| (buffer.iter_at_child_anchor(&p.anchor), &p.widget))
        .filter(|(at, _)| start <= *at && *at < end)
        .collect();
    mounted.sort_by_key(|(at, _)| at.offset());
    let mut mounted = mounted.into_iter().peekable();
    for line in start.line()..=end.line() {
        let Some((line_start, line_end)) = line_bounds(buffer, line) else {
            continue;
        };
        let mut from = if line == start.line() {
            start
        } else {
            line_start
        };
        let stop = if line == end.line() {
            if end < line_end { end } else { line_end }
        } else {
            line_end
        };
        if from > stop {
            continue;
        }
        let mut split = false;
        while let Some((at, widget)) = mounted.next_if(|(at, _)| at.line() == line) {
            if at < from || at >= stop {
                continue;
            }
            if from < at {
                blocks.push(read_range(buffer, anchors, from, at));
                lines.push(line);
            }
            let quote = quote_of(&at);
            if blocks.last().is_some_and(|block: &Block| {
                block.kind == BlockKind::TableRow && block.quote == quote
            }) {
                blocks.push(Block::default().quoted(quote));
                lines.push(line);
            }
            let rows = widget.data().to_rows(quote);
            lines.extend(std::iter::repeat_n(line, rows.len()));
            blocks.extend(rows);
            from = at;
            from.forward_char();
            split = true;
        }
        if (!split && from <= stop) || from < stop {
            blocks.push(read_range(buffer, anchors, from, stop));
            lines.push(line);
        }
    }
    MappedBody {
        body: RichBody { blocks },
        lines,
    }
}

/// The selected stretch as a rich body. A mounted table travels as its rows
/// only when its object character is inside the selection.
pub fn read_selection(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    tables: &[PlacedTable],
    start: gtk::TextIter,
    end: gtk::TextIter,
) -> RichBody {
    read_mapped_range(buffer, anchors, tables, start, end).body
}

/// Reads one line so callers can stop before reconstructing quoted history.
pub fn read_line(buffer: &gtk::TextBuffer, anchors: &Anchors, line: i32) -> Option<Block> {
    let (start, end) = line_bounds(buffer, line)?;
    Some(read_range(buffer, anchors, start, end))
}

fn read_range(
    buffer: &gtk::TextBuffer,
    anchors: &Anchors,
    start: gtk::TextIter,
    end: gtk::TextIter,
) -> Block {
    let line = start.line();
    let kind = kind_at(buffer, line);
    let mut spans: Vec<Span> = Vec::new();
    let mut separators = Vec::new();
    let mut canonical_bytes = 0;
    let mut iter = start;
    while iter < end {
        let mut next = iter;
        if !next.forward_to_tag_toggle(None::<&gtk::TextTag>) || next > end {
            next = end;
        }
        if iter
            .tags()
            .iter()
            .any(|t| t.name().as_deref() == Some(MARKER))
        {
            iter = next;
            continue;
        }
        if kind == BlockKind::TableRow
            && iter.tags().iter().any(|tag| {
                tag.name()
                    .is_some_and(|name| name.starts_with(TABLE_SEPARATOR))
            })
        {
            separators.push(canonical_bytes);
        }
        let (style, link) = style_at(&iter);
        // The slice keeps a placeholder where a picture sits, which
        // the plain text leaves out.
        let text = buffer.slice(&iter, &next, true);
        let mut from = 0;
        for (at, (index, character)) in text.char_indices().enumerate() {
            if character != '\u{fffc}' {
                continue;
            }
            canonical_bytes += text[from..index].len();
            push_text(&mut spans, &text[from..index], style, &link);
            from = index + character.len_utf8();
            let placed = buffer.iter_at_offset(iter.offset() + at as i32);
            if let Some(anchor) = placed.child_anchor()
                && let Some(picture) = anchors.iter().find(|p| p.anchor == anchor)
            {
                let span = picture.span();
                canonical_bytes += span.text.len();
                spans.push(span);
            }
        }
        canonical_bytes += text[from..].len();
        push_text(&mut spans, &text[from..], style, &link);
        iter = next;
    }
    let table = if kind == BlockKind::TableRow {
        table_shape_at(buffer, line).map(|row| table_shape_measured(&row, &spans, &separators))
    } else {
        None
    };
    Block {
        kind,
        quote: quote_at(buffer, line),
        align: align_at(buffer, line),
        spans,
        table,
    }
}

/// Adds `text` to the end of `spans`, joining the last span when it has
/// the same look.
pub(crate) fn push_text(spans: &mut Vec<Span>, text: &str, style: Style, link: &Option<String>) {
    if text.is_empty() {
        return;
    }
    match spans.last_mut() {
        Some(last) if last.style == style && last.link == *link && last.image.is_none() => {
            last.text.push_str(text)
        }
        _ => spans.push(Span {
            text: text.to_string(),
            style,
            link: link.clone(),
            image: None,
        }),
    }
}

/// Fills the view with `body`, drawing every style and showing every
/// picture the attachments still hold.
pub fn write(
    view: &gtk::TextView,
    body: &RichBody,
    attachments: &[OutgoingAttachment],
    anchors: &mut Anchors,
) {
    let buffer = view.buffer();
    let buffer = &buffer;
    anchors.clear();
    buffer.set_text("");
    let mut number = 0;
    for (index, block) in body.blocks.iter().enumerate() {
        let mut at = buffer.end_iter();
        if index > 0 {
            buffer.insert(&mut at, "\n");
        }
        number = if block.kind == BlockKind::Numbered {
            number + 1
        } else {
            0
        };
        let tag = block_tag(block.kind);
        if let Some(marker) = marker_text(block.kind, number) {
            let mut at = buffer.end_iter();
            buffer.insert_with_tags_by_name(&mut at, &marker, &[MARKER, tag]);
        }
        for span in &block.spans {
            let mut at = buffer.end_iter();
            if let Some(src) = &span.image {
                let carried = match src.strip_prefix("cid:") {
                    Some(cid) => attachments
                        .iter()
                        .find(|a| a.content_id.as_deref() == Some(cid))
                        .map(|a| (cid, a)),
                    None => None,
                };
                let start = at.offset();
                if let Some((cid, attachment)) = carried {
                    insert_image(view, &mut at, cid, &span.text, &attachment.data, anchors);
                // A picture inside a quote came with someone else's mail,
                // the quote's lists and headings included. Asking its host
                // for a copy would tell that host this person has read the
                // message it arrived in, so only the writer's own lines
                // are asked.
                } else if !block.is_quote() && web_picture::drawable(src) {
                    insert_web_picture(view, &mut at, src, &span.text, anchors);
                } else {
                    // With no bytes to draw and no address to ask, the words
                    // that describe the picture say where one was, rather
                    // than the line it sat on being lost.
                    let name = match span.text.trim() {
                        "" => "image".to_string(),
                        alt => alt.to_string(),
                    };
                    buffer.insert_with_tags_by_name(&mut at, &format!("[{name}]"), &[tag]);
                    continue;
                }
                let (from, to) = (buffer.iter_at_offset(start), buffer.end_iter());
                buffer.apply_tag_by_name(tag, &from, &to);
                continue;
            }
            let mut names: Vec<&str> = vec![tag];
            for name in STYLES {
                if has(span.style, name) {
                    names.push(name);
                }
            }
            let owned = dynamic_tags(buffer, span);
            for name in &owned {
                names.push(name);
            }
            buffer.insert_with_tags_by_name(&mut at, &span.text, &names);
        }
        // An empty line still belongs to its kind while the writer is on it.
        if block.spans.is_empty()
            && block.kind != BlockKind::Paragraph
            && let Some((start, end)) = line_bounds(buffer, buffer.line_count() - 1)
        {
            buffer.apply_tag_by_name(tag, &start, &end);
        }
        let line = buffer.line_count() - 1;
        set_quote(buffer, line, block.quote);
        set_table_block(buffer, line, block);
    }
    // The break ending each line is the separator of the block that
    // follows, written only on the next pass of the loop: the alignment
    // goes on once the whole text is there, or it never reaches it.
    for (index, block) in body.blocks.iter().enumerate() {
        set_align(buffer, index as i32, block.align);
    }
    buffer.place_cursor(&buffer.start_iter());
}

type InsertedLine = (i32, BlockKind, u8, Align, Option<TableRow>, Vec<usize>);

/// Puts `body` in at the cursor, styled, and leaves the cursor after it.
///
/// The line the cursor sits on keeps the kind it had when it holds words,
/// since the body is then arriving in the middle of someone's writing; on
/// an empty line, and on every further line, each block takes its own. A
/// picture is left out, because a body inserted this way brings no
/// attachments with it.
pub fn insert(buffer: &gtk::TextBuffer, body: &RichBody) {
    insert_with_images(buffer, body, |_, _| {});
}

/// Puts `body` in at the cursor as [`insert`] does, letting `picture`
/// place every image span itself.
pub fn insert_with_images(
    buffer: &gtk::TextBuffer,
    body: &RichBody,
    mut picture: impl FnMut(&mut gtk::TextIter, &Span),
) {
    let mut at = buffer.iter_at_mark(&buffer.get_insert());
    let empty = is_empty_line(buffer, at.line());
    let here = kind_at(buffer, at.line());
    let mut lines: Vec<InsertedLine> = Vec::new();
    for (index, block) in body.blocks.iter().enumerate() {
        if index > 0 {
            buffer.insert(&mut at, "\n");
        }
        let kind = if index == 0 && !empty {
            here
        } else {
            block.kind
        };
        let (row, separators) = if kind == BlockKind::TableRow {
            (block.table.clone(), table_separator_offsets(block))
        } else {
            (None, Vec::new())
        };
        lines.push((at.line(), kind, block.quote, block.align, row, separators));
        let mut text = 0;
        for (index, span) in block.spans.iter().enumerate() {
            if span.image.is_none() {
                continue;
            }
            if text < index {
                insert_spans(buffer, &mut at, &block.spans[text..index], kind);
            }
            picture(&mut at, span);
            text = index + 1;
        }
        if text < block.spans.len() {
            insert_spans(buffer, &mut at, &block.spans[text..], kind);
        }
    }
    // The mark holds the end while the markers go in and move it along.
    let end = buffer.create_mark(None, &at, false);
    let (first, last) = (
        lines.first().map_or(0, |l| l.0),
        lines.last().map_or(0, |l| l.0),
    );
    let skip = if empty { 0 } else { 1 };
    for (line, kind, depth, align, row, separators) in lines.into_iter().skip(skip) {
        set_kind(buffer, line, kind);
        set_quote(buffer, line, depth);
        set_align(buffer, line, align);
        set_table_shape(buffer, line, row.as_ref(), &separators);
    }
    renumber(buffer, first, last);
    buffer.place_cursor(&buffer.iter_at_mark(&end));
    buffer.delete_mark(&end);
}

/// Puts `body` in place of the whole lines from `from` to `to`, styled,
/// and leaves the cursor after them. Each picture on those lines stays in
/// its own anchor: the first picture `body` names goes where the first
/// anchor is, and so on, and an anchor `body` has no place for ends up at
/// the end of the new lines.
///
/// Only the text around the anchors is deleted and written again. GTK's
/// undo history records no anchor going into the buffer, so a picture
/// deleted and drawn anew would leave every later Undo step one character
/// out of place.
pub fn rewrite(
    buffer: &gtk::TextBuffer,
    from: &gtk::TextIter,
    to: &gtk::TextIter,
    body: &RichBody,
) {
    let start = buffer.create_mark(None, from, true);
    let end = buffer.create_mark(None, to, false);
    let mut anchors = Vec::new();
    let mut iter = *from;
    while iter < *to {
        if let Some(anchor) = iter.child_anchor() {
            anchors.push(anchor);
        }
        iter.forward_char();
    }
    // The text between the anchors goes, last stretch first, which leaves
    // the anchors side by side at the start.
    for index in (0..=anchors.len()).rev() {
        let mut after = match index {
            0 => buffer.iter_at_mark(&start),
            _ => {
                let mut iter = buffer.iter_at_child_anchor(&anchors[index - 1]);
                iter.forward_char();
                iter
            }
        };
        let mut before = match anchors.get(index) {
            Some(anchor) => buffer.iter_at_child_anchor(anchor),
            None => buffer.iter_at_mark(&end),
        };
        if after < before {
            buffer.delete(&mut after, &mut before);
        }
    }
    let first = buffer.iter_at_mark(&start).line();
    let mut at = buffer.iter_at_mark(&start);
    let mut kept = anchors.iter();
    for (index, block) in body.blocks.iter().enumerate() {
        if index > 0 {
            buffer.insert(&mut at, "\n");
        }
        for span in &block.spans {
            if span.image.is_none() {
                insert_spans(buffer, &mut at, std::slice::from_ref(span), block.kind);
            } else if let Some(anchor) = kept.next() {
                at = buffer.iter_at_child_anchor(anchor);
                at.forward_char();
            }
        }
    }
    let last = first + body.blocks.len().max(1) as i32 - 1;
    for (index, block) in body.blocks.iter().enumerate() {
        set_block(buffer, first + index as i32, block);
    }
    renumber(buffer, first, last);
    buffer.place_cursor(&buffer.iter_at_mark(&end));
    buffer.delete_mark(&start);
    buffer.delete_mark(&end);
}

/// The rich body's tags on the picture at `iter`, when one is there.
pub fn picture_tags(iter: &gtk::TextIter) -> Option<Vec<gtk::TextTag>> {
    iter.child_anchor()?;
    Some(iter.tags().into_iter().filter(is_body_tag).collect())
}

/// Gives the picture at `offset`, when one is there, `tags` in place of
/// the body tags it has. GTK's undo history keeps no tags, and a picture
/// stays in the buffer while Undo and Redo change the words around it, so
/// the line kind Format gave it would otherwise outlast an Undo.
pub fn retag_picture(buffer: &gtk::TextBuffer, offset: i32, tags: &[gtk::TextTag]) {
    let at = buffer.iter_at_offset(offset);
    if at.child_anchor().is_none() {
        return;
    }
    let after = buffer.iter_at_offset(offset + 1);
    for tag in at.tags().iter().filter(|tag| is_body_tag(tag)) {
        buffer.remove_tag(tag, &at, &after);
    }
    for tag in tags {
        buffer.apply_tag(tag, &at, &after);
    }
}

/// Puts `spans` in at `at`, styled and tagged as a line of `kind`, and
/// leaves `at` after them. Pictures are left out, since a span carries no
/// bytes to draw one from.
pub fn insert_spans(
    buffer: &gtk::TextBuffer,
    at: &mut gtk::TextIter,
    spans: &[Span],
    kind: BlockKind,
) {
    for span in spans {
        if span.image.is_some() {
            continue;
        }
        let mut names: Vec<&str> = vec![block_tag(kind)];
        for name in STYLES {
            if has(span.style, name) {
                names.push(name);
            }
        }
        // Dynamic tags (the link, the colors) own their names here so the
        // references in `names` stay valid through the insertion.
        let owned = dynamic_tags(buffer, span);
        for name in &owned {
            names.push(name);
        }
        buffer.insert_with_tags_by_name(at, &span.text, &names);
    }
}

/// Puts `picture` in at `at`, held by an anchor the reader maps back to
/// `src`, described by `alt`.
fn place(
    view: &gtk::TextView,
    at: &mut gtk::TextIter,
    picture: &gtk::Picture,
    src: &str,
    alt: &str,
    anchors: &mut Anchors,
) {
    let anchor = view.buffer().create_child_anchor(at);
    view.add_child_at_anchor(picture, &anchor);
    picture.set_visible(true);
    keep_placed(
        anchors,
        Placed {
            anchor,
            src: src.to_string(),
            alt: alt.to_string(),
        },
    );
}

/// Puts the picture in `data` at `at`, held by an anchor the reader maps
/// back to `cid`, described by `alt`.
pub fn insert_image(
    view: &gtk::TextView,
    at: &mut gtk::TextIter,
    cid: &str,
    alt: &str,
    data: &[u8],
    anchors: &mut Anchors,
) {
    let picture = new_picture(alt, data);
    place(view, at, &picture, &format!("cid:{cid}"), alt, anchors);
}

/// Puts the picture at `url` at `at`, held by an anchor the reader maps
/// back to that address, described by `alt`. The message goes out naming
/// the address, so the bytes are only ever fetched to show the writer.
pub fn insert_web_picture(
    view: &gtk::TextView,
    at: &mut gtk::TextIter,
    url: &str,
    alt: &str,
    anchors: &mut Anchors,
) {
    let picture = new_web_picture(alt, url);
    place(view, at, &picture, url, alt, anchors);
}

/// Adds `placed` to `anchors`, and lets go of pictures no longer in the
/// buffer. An Undo that brings one back gives it a new anchor.
pub fn keep_placed(anchors: &mut Anchors, placed: Placed) {
    anchors.retain(|kept| !kept.anchor.is_deleted());
    anchors.push(placed);
}

/// Shows `picture` again at `offset`, where an Undo or a Redo has put back
/// the object replacement character that stood for it. GTK's undo history
/// keeps a deleted picture as that bare character. Swapping the character
/// for an anchor keeps the buffer's length, so the history stays in step
/// with it. Returns the new anchor, or `None` when no bare character is
/// there.
pub fn put_picture_back(
    view: &gtk::TextView,
    offset: i32,
    picture: &gtk::Widget,
) -> Option<gtk::TextChildAnchor> {
    let buffer = view.buffer();
    let (mut from, mut to) = (
        buffer.iter_at_offset(offset),
        buffer.iter_at_offset(offset + 1),
    );
    if from.char() != '\u{fffc}' || from.child_anchor().is_some() {
        return None;
    }
    let tags = from.tags();
    buffer.delete(&mut from, &mut to);
    let anchor = buffer.create_child_anchor(&mut from);
    let (at, after) = (
        buffer.iter_at_offset(offset),
        buffer.iter_at_offset(offset + 1),
    );
    for tag in &tags {
        buffer.apply_tag(tag, &at, &after);
    }
    // The text view lets go of a deleted anchor's widget, so the picture
    // that was there goes back as it was, decoding or not.
    let widget = match picture.parent() {
        None => picture.clone(),
        Some(_) => copy_picture(picture),
    };
    view.add_child_at_anchor(&widget, &anchor);
    widget.set_visible(true);
    Some(anchor)
}

/// A picture showing what `picture` shows, for when `picture` itself is
/// still in place elsewhere.
fn copy_picture(picture: &gtk::Widget) -> gtk::Widget {
    let copy = gtk::Picture::new();
    copy.set_can_shrink(true);
    if let Some(picture) = picture.downcast_ref::<gtk::Picture>() {
        copy.set_content_fit(picture.content_fit());
        copy.set_paintable(picture.paintable().as_ref());
        describe(&copy, &picture.alternative_text().unwrap_or_default());
    }
    let (width, height) = picture.size_request();
    copy.set_size_request(width, height);
    copy.upcast()
}

/// A picture of `data`, described by `alt`, not yet in the text. A PNG or
/// JPEG shows at once. Any other format shows a placeholder until a
/// worker thread has decoded it, since GDK hands those to a sandboxed
/// loader that can keep the GTK thread waiting; one that never decodes
/// keeps the placeholder and still goes out with the message.
pub fn new_picture(alt: &str, data: &[u8]) -> gtk::Picture {
    let bytes = glib::Bytes::from(data);
    let picture = gtk::Picture::new();
    picture.set_can_shrink(true);
    describe(&picture, alt);
    match crate::ui::texture::here(&bytes) {
        Some(texture) => show_picture(&picture, &texture),
        None => {
            show_placeholder(&picture, "image-x-generic-symbolic");
            let weak = picture.downgrade();
            glib::spawn_future_local(async move {
                let texture = crate::ui::texture::decode(bytes).await;
                // The composer may have closed while the picture decoded.
                let Some(picture) = weak.upgrade() else {
                    return;
                };
                match texture {
                    Some(texture) => show_picture(&picture, &texture),
                    None => show_placeholder(&picture, "image-missing-symbolic"),
                }
            });
        }
    }
    picture
}

/// A picture of the bytes at `url`, described by `alt`, not yet in the
/// text. It shows a placeholder until a copy arrives, and keeps a
/// placeholder when none does: the message names the address either way,
/// and the reader's own client asks for the picture there.
pub fn new_web_picture(alt: &str, url: &str) -> gtk::Picture {
    let picture = gtk::Picture::new();
    picture.set_can_shrink(true);
    describe(&picture, alt);
    show_placeholder(&picture, "image-x-generic-symbolic");
    let weak = picture.downgrade();
    let url = url.to_string();
    glib::spawn_future_local(async move {
        let texture = match web_picture::pull(&url).await {
            Some(bytes) => crate::ui::texture::decode(bytes).await,
            None => None,
        };
        // The composer may have closed while the picture was fetched.
        let Some(picture) = weak.upgrade() else {
            return;
        };
        match texture {
            Some(texture) => show_picture(&picture, &texture),
            None => show_placeholder(&picture, "image-missing-symbolic"),
        }
    });
    picture
}

/// Shows `texture` in `picture`, brought down to a size the writer can
/// see all of.
fn show_picture(picture: &gtk::Picture, texture: &gdk::Texture) {
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_paintable(Some(texture));
    let (width, height) = (texture.width() as f64, texture.height() as f64);
    let scale = (420.0 / width).min(260.0 / height).min(1.0);
    picture.set_size_request((width * scale) as i32, (height * scale) as i32);
}

/// Shows the icon `name` in `picture`, in a box about the size of a small
/// photo, while there is no picture to show.
fn show_placeholder(picture: &gtk::Picture, name: &str) {
    const SIZE: i32 = 64;
    let icon = gtk::IconTheme::for_display(&picture.display()).lookup_icon(
        name,
        &[],
        SIZE,
        picture.scale_factor(),
        gtk::TextDirection::None,
        gtk::IconLookupFlags::empty(),
    );
    // The icon keeps its own size in the middle of the box.
    picture.set_content_fit(gtk::ContentFit::ScaleDown);
    picture.set_paintable(Some(&icon));
    picture.set_size_request(SIZE * 2, SIZE * 3 / 2);
}

pub fn has(style: Style, name: &str) -> bool {
    match name {
        "bold" => style.bold,
        "italic" => style.italic,
        "strike" => style.strike,
        "underline" => style.underline,
        "code" => style.code,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything the buffer does sits in one test on purpose: GTK belongs
    /// to the thread that starts it, and the test harness hands each test
    /// its own.
    ///
    /// The checks run on a thread that never ends. WebKit makes the thread
    /// that starts GTK its main thread and expects it to last as long as
    /// the process. When the harness's thread ended after the last check,
    /// WebKit tore its run loop down on the way out while one of its IPC
    /// threads waited to hand that run loop a message, and now and then
    /// the two waited on each other for good.
    #[test]
    fn the_buffer_holds_a_rich_body_and_gives_it_back() {
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("gtk-checks".into())
            .spawn(move || {
                let _ = done.send(std::panic::catch_unwind(run_checks));
                loop {
                    std::thread::park();
                }
            })
            .expect("a thread for the GTK checks");
        match finished.recv() {
            Ok(Ok(())) => {}
            // The panic's message is already printed; this fails the test.
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(_) => panic!("the GTK checks' thread ended without an answer"),
        }
    }

    fn run_checks() {
        // No display means no GTK, which is how most machines run the suite.
        if gtk::init().is_err() {
            return;
        }
        // GTK's win32 backend can end up with no monitors, as under a
        // disconnected remote session, and gdk_popup_present dereferences
        // the empty list's missing primary monitor. Any popover crash is
        // the app's, not the check's, so the checks stop here.
        let has_monitors = gtk::gdk::Display::default()
            .map(|display| display.monitors().n_items() > 0)
            .unwrap_or(false);
        if !has_monitors {
            eprintln!("skipping: the display reports no monitors, so GTK checks cannot run");
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        crate::web::check_scheme_after_last_view_closes();
        crate::ui::conversation::check_custom_theme_accent();
        crate::ui::translation::check_height_follows_width();
        let context = gtk::glib::MainContext::default();
        context.block_on(async {
            let other = context.spawn_local(async {});
            super::super::checks::inserting_a_table_in_a_live_composer().await;
            super::super::checks::a_click_into_a_table_cell_takes_real_typing_in_a_live_composer().await;
            super::super::editor::checks::a_click_into_a_table_cell_takes_real_typing().await;
            super::super::editor::checks::a_real_pointer_drag_moves_a_column_divider().await;
            super::super::editor::checks::table_resizing_keeps_manual_geometry_through_undo().await;
            super::super::editor::checks::column_structure_edits_keep_manual_proportions().await;
            super::super::editor::checks::structure_edits_do_not_add_scrollbars_by_themselves().await;
            super::super::editor::checks::row_structure_edits_move_focus_and_keep_row_geometry().await;
            super::super::editor::checks::table_menu_actions_insert_and_delete_at_the_focused_cell().await;
            super::super::editor::checks::table_menu_actions_insert_above_and_before_at_the_focused_cell().await;
            super::super::editor::checks::a_right_click_chooses_the_cell_under_the_pointer().await;
            super::super::editor::checks::a_right_click_keeps_the_cell_menu_visible_on_x11().await;
            super::super::editor::checks::shift_f10_keeps_the_cell_menu_visible_on_x11().await;
            super::super::editor::checks::the_menu_select_all_proxy_stays_in_the_target_cell().await;
            super::super::editor::checks::the_menu_marks_cut_and_copy_by_the_selection().await;
            super::super::editor::checks::the_menu_undo_and_redo_stay_textual().await;
            super::super::editor::checks::the_menu_insert_emoji_presents_a_body_parented_chooser_on_x11().await;
            super::super::editor::checks::ctrl_period_presents_the_body_parented_chooser_on_x11().await;
            super::super::editor::checks::ctrl_period_in_a_cell_without_emoji_presents_no_chooser().await;
            super::super::editor::checks::standard_menu_rows_return_focus_to_the_target_cell().await;
            super::super::editor::checks::the_chooser_escape_returns_focus_to_the_target_cell().await;
            super::super::editor::checks::the_menu_history_rows_respect_editable().await;
            super::super::editor::checks::escape_with_lock_modifiers_still_closes_the_menu().await;
            super::super::editor::checks::a_double_right_click_presents_the_menu_only_once().await;
            super::super::editor::checks::menus_of_two_tables_keep_their_own_targets().await;
            super::super::editor::checks::destroying_a_table_leaves_no_menu_in_the_body().await;
            super::super::editor::checks::prune_releases_the_popups_while_the_table_lives().await;
            super::super::editor::checks::table_remeasures_only_the_changed_column().await;
            super::super::checks::structured_cut_keeps_tables_pictures_and_selection().await;
            super::super::checks::edit_as_markdown_warns_and_the_table_round_trips().await;
            super::super::checks::a_cell_edit_in_an_imported_table_marks_the_draft().await;
            super::super::checks::a_style_on_written_words_marks_the_draft().await;
            super::super::checks::table_cell_formatting_survives_the_format_bar_round_trip().await;
            super::super::checks::table_cell_takes_font_and_size_from_the_format_bar().await;
            super::super::checks::closing_releases_the_body().await;
            super::super::editor::checks::tables_lie_inside_the_width_the_body_offers().await;
            super::super::editor::checks::table_width_follows_content_window_and_minimums().await;
            super::super::editor::checks::rows_grow_with_their_cells_and_the_next_paragraph_follows().await;
            super::super::editor::checks::the_paint_under_a_table_is_reviewed().await;
            super::super::editor::checks::table_keys_walk_the_cells().await;
            super::super::editor::checks::a_style_goes_to_the_table_the_focus_is_in().await;
            super::super::editor::checks::table_cells_carry_their_own_styles().await;
            super::super::editor::checks::a_cell_alignment_stays_in_that_cell().await;
            crate::ui::window::check_released().await;
            crate::ui::window::checks::run().await;
            crate::web::frame::check().await;
            crate::ui::calendar::time_grid::check_clock().await;
            crate::ui::calendar::checks::run().await;
            crate::ui::conversation::checks::metadata_preserves_disclosures().await;
            crate::ui::conversation::checks::menu_button_asks_for_the_menu().await;
            crate::ui::signature_paste::checks::a_paste_through_the_clipboard().await;
            other
                .await
                .expect("another GTK task finishes during the frame check");
        });
        a_body_reads_back_the_same();
        a_table_row_reads_back_as_a_table();
        alignment_reads_back_and_follows_the_newline();
        list_markers_stay_out_of_the_text();
        a_line_changes_kind_and_the_numbers_follow();
        typing_after_styled_words_carries_the_style_on();
        an_inserted_body_lands_at_the_cursor();
        a_picture_reads_back_where_it_sits();
        a_picture_at_an_address_reads_back_that_address();
        a_quoted_picture_keeps_its_words();
        a_picture_gdk_cannot_read_itself_waits_in_a_placeholder();
        super::super::editor::checks::run();
        super::super::fixes::run();
        crate::app::checks::run();
        crate::ui::theme_gallery::checks::run();
        crate::ui::contacts::checks::run();
        crate::ui::autocomplete::checks::run();
        super::super::clipboard::checks::run();
        super::super::spell::checks::run();
        super::super::recipients::checks::run();
        crate::ui::assistant::checks::run();
        crate::ui::invitation::checks::run();
        crate::ui::calendar::pager::checks::run();
        crate::ui::calendar::popover::checks::run();
        crate::ui::calendar::attachments::checks::run();
        crate::ui::checks::run();
        crate::ui::thread_list::checks::run();
        crate::ui::sidebar::checks::run();
        crate::ui::undo_lane::checks::run();
        crate::ui::tasks::checks::run();
        crate::ui::disclosure::checks::run();
        crate::ui::preferences::space::checks::run();
        crate::ui::preferences::dialog::checks::run();
        crate::ui::copied::checks::run();
        crate::ui::link_preview::checks::run();
        crate::ui::add_account::checks::run();
        crate::ui::route_page::checks::run();
        crate::ui::gmail_password_page::checks::run();
        crate::ui::goa_page::checks::run();
        crate::ui::preferences::google_route::checks::run();
        super::super::fixes::finish();
        // The extraction script needs a real engine to run in, and this
        // is the one test binary that starts one.
        an_unsubscribe_page_reads_back_as_its_fixture();
    }

    /// The three page shapes the rules are tested on, as HTML, read by
    /// the script that will read the sender's own page. The JSON beside
    /// each file is what the page logic's tests work from, so a change
    /// to the script that stops matching them shows up here rather than
    /// on somebody's newsletter.
    fn an_unsubscribe_page_reads_back_as_its_fixture() {
        use crate::unsubscribe_page::{PageBrowser, Waits};
        use mailrs_client::unsubscribe_page::{
            Browser, Outcome, PageForm, Pick, finish, pick, prepare, says_done,
        };
        use std::time::Duration;

        // A file address on Windows is file:///D:/..., on Unix file:///.
        fn page_url(name: &str) -> String {
            let dir = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../client/src/unsubscribe_page/fixtures/"
            )
            .replace('\\', "/");
            let slashes = if dir.starts_with('/') {
                "file://"
            } else {
                "file:///"
            };
            format!("{slashes}{dir}{name}.html")
        }
        let pages = [
            (
                "one_button",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/one_button.json"),
            ),
            (
                "email_confirm",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/email_confirm.json"),
            ),
            (
                "preferences",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/preferences.json"),
            ),
            (
                "reasons",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/reasons.json"),
            ),
            (
                "icon_button",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/icon_button.json"),
            ),
            (
                "link_only",
                include_str!("../../../../client/src/unsubscribe_page/fixtures/link_only.json"),
            ),
        ];
        // The pages come off the disk, so the run's real pauses (half a
        // second after each load and press, a second and a half before a
        // second look) would only make the check slow. late_answer.html
        // answers between the first look and the second, as with the
        // real ones.
        let browser = PageBrowser::with_waits(Waits {
            settle: Duration::from_millis(100),
            again: Duration::from_millis(400),
        });
        for (name, written) in pages {
            let url = page_url(name);
            let read = glib::MainContext::default()
                .block_on(browser.load(&url))
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            assert!(read.url.ends_with(&format!("{name}.html")), "{}", read.url);
            let wanted: PageForm =
                serde_json::from_str(written).expect("the fixture is a PageForm");
            // The fixture says where the sender's own page lives; this
            // one came off the disk.
            let read = PageForm {
                url: wanted.url.clone(),
                ..read
            };
            assert_eq!(read, wanted, "{name}");
        }

        // The other half: the ids the script left on the page are still
        // there to fill, tick and press, and the page after the press is
        // what gets read back. The box on this page starts ticked, so a
        // plan that toggled it instead of setting it would come back
        // saying "all: no".
        const ME: &str = "david@example.com";
        let read = glib::MainContext::default()
            .block_on(browser.load(&page_url("in_place")))
            .expect("in_place loads");
        let Pick::Submit(plan) = pick(&read, ME) else {
            panic!("the rules gave up on in_place: {read:?}");
        };
        let after = glib::MainContext::default()
            .block_on(browser.submit(&plan, ME))
            .expect("in_place takes the plan");
        assert!(says_done(&after), "{}", after.text);
        assert!(after.text.contains(ME), "{}", after.text);
        assert!(after.text.contains("all: yes"), "{}", after.text);

        // A page that asks "Are you sure?" before it acts. The person said
        // yes in the app's own dialog, so the run answers the page's
        // question with OK, and the page's answer reads as done.
        let read = glib::MainContext::default()
            .block_on(browser.load(&page_url("asks_first")))
            .expect("asks_first loads");
        let Pick::Submit(plan) = pick(&read, ME) else {
            panic!("the rules gave up on asks_first: {read:?}");
        };
        let after = glib::MainContext::default()
            .block_on(browser.submit(&plan, ME))
            .expect("asks_first takes the plan");
        assert!(says_done(&after), "{}", after.text);

        // A page with no form, only a link that reads as leaving. The
        // link is pressed once and the page it leads to is read.
        let read = glib::MainContext::default()
            .block_on(browser.load(&page_url("link_only")))
            .expect("link_only loads");
        let Pick::Submit(plan) = pick(&read, ME) else {
            panic!("the rules gave up on link_only: {read:?}");
        };
        let after = glib::MainContext::default()
            .block_on(browser.submit(&plan, ME))
            .expect("link_only takes the plan");
        assert!(after.url.ends_with("link_only_done.html"), "{}", after.url);
        assert!(says_done(&after), "{}", after.text);

        // A page whose answer arrives a second after the press, in the
        // same page. The run reads it again rather than calling it
        // unclear.
        let url = page_url("late_answer");
        let ended = glib::MainContext::default().block_on(async {
            let prepared = prepare(&browser, None, &url, ME).await;
            finish(&browser, &prepared).await
        });
        assert_eq!(ended, Outcome::Done);
    }

    fn buffer() -> (gtk::TextView, gtk::TextBuffer, Anchors) {
        let buffer = gtk::TextBuffer::new(None);
        install(&buffer);
        let view = gtk::TextView::with_buffer(&buffer);
        (view, buffer, Anchors::new())
    }

    fn body() -> RichBody {
        RichBody::from_markdown(
            "Hi **Ann**, see [the menu](https://e.com).\nFriday <u>works</u>, <span style=\"color:#ff0000;background-color:#ffff00\">hot</span> it is.\n\n- soup\n- salad\n\n1. first\n2. second\n\n> quoted\n\n# Title",
        )
    }

    fn a_body_reads_back_the_same() {
        let (view, buffer, mut anchors) = buffer();
        let wanted = body();
        write(&view, &wanted, &[], &mut anchors);
        let read_back = read(&buffer, &anchors, &[]);
        let mut expected = wanted.clone();
        // The editor keeps blank separators without quote provenance.
        // Lines with text or pictures must retain their quote marks.
        for block in &mut expected.blocks {
            if block.kind == BlockKind::Paragraph && block.spans.is_empty() {
                block.quote = 0;
            }
        }
        assert_eq!(read_back, expected, "{}", read_back.to_markdown());
        assert_eq!(read_back.to_html(), wanted.to_html());
        assert!(
            read_back.to_html().contains("<strong>Ann</strong>"),
            "{}",
            read_back.to_html()
        );
    }

    fn a_table_row_reads_back_as_a_table() {
        let (view, text_buffer, mut anchors) = buffer();
        let wanted =
            RichBody::from_markdown("| 🎉 Day | Dish |\n| --- | ---: |\n| Mon | a \\| b |");
        write(&view, &wanted, &[], &mut anchors);
        let visible = text_buffer.text(&text_buffer.start_iter(), &text_buffer.end_iter(), false);
        assert!(visible.contains("🎉 Day | Dish"), "{visible}");
        let read_back = read(&text_buffer, &anchors, &[]);
        assert_eq!(read_back.to_html(), wanted.to_html());
        assert_eq!(read_back.to_markdown(), wanted.to_markdown());

        let mut end = text_buffer.iter_at_line(1).expect("the table's body row");
        end.forward_to_line_end();
        text_buffer.insert(&mut end, " rice");
        let edited = read(&text_buffer, &anchors, &[]);
        let html = edited.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("a | b rice</td>"), "{html}");
        assert!(
            edited.to_markdown().contains("a \\| b rice"),
            "{}",
            edited.to_markdown()
        );

        let (_view, insert_buffer, anchors) = buffer();
        insert(&insert_buffer, &wanted);
        assert_eq!(
            read(&insert_buffer, &anchors, &[]).to_html(),
            wanted.to_html()
        );

        let (view, rewrite_buffer, mut anchors) = buffer();
        write(
            &view,
            &RichBody::from_markdown("replace me"),
            &[],
            &mut anchors,
        );
        rewrite(
            &rewrite_buffer,
            &rewrite_buffer.start_iter(),
            &rewrite_buffer.end_iter(),
            &wanted,
        );
        assert_eq!(
            read(&rewrite_buffer, &anchors, &[]).to_html(),
            wanted.to_html()
        );

        let (view, empty_buffer, mut anchors) = buffer();
        let empty =
            RichBody::from_markdown("| A |  | a \\| b |\n| --- | --- | --- |\n| x |  | y |");
        write(&view, &empty, &[], &mut anchors);
        let mut end = empty_buffer
            .iter_at_line(0)
            .expect("the row with an empty cell");
        end.forward_to_line_end();
        empty_buffer.insert(&mut end, " end");
        let html = read(&empty_buffer, &anchors, &[]).to_html();
        assert_eq!(html.matches("<th").count(), 3, "{html}");
        assert!(html.contains("a | b end</th>"), "{html}");
    }

    fn alignment_reads_back_and_follows_the_newline() {
        let (view, buffer, mut anchors) = buffer();
        let mut doc = RichBody::default();
        for (text, align) in [
            ("centered", Align::Center),
            ("plain", Align::Left),
            ("right", Align::Right),
        ] {
            doc.blocks.push(
                Block::new(
                    BlockKind::Paragraph,
                    vec![mailrs_client::richtext::Span::plain(text)],
                )
                .aligned(align),
            );
        }
        write(&view, &doc, &[], &mut anchors);
        assert_eq!(align_at(&buffer, 0), Align::Center);
        assert_eq!(align_at(&buffer, 1), Align::Left);
        assert_eq!(align_at(&buffer, 2), Align::Right);
        // A newline at the end of a centered line centers the empty line
        // it opens: the break inherits the tag the old newline carries.
        let mut at = buffer.iter_at_line(1).unwrap();
        at.backward_char();
        buffer.insert(
            &mut at, "
",
        );
        assert_eq!(align_at(&buffer, 1), Align::Center);
        // Typing on the new line keeps the alignment, and another line
        // kind reads beside it.
        let mut start = buffer.iter_at_line(1).unwrap();
        buffer.insert(&mut start, "more");
        assert_eq!(align_at(&buffer, 1), Align::Center);
        // Left is the absence of a tag, so it clears again.
        set_align(&buffer, 1, Align::Left);
        assert_eq!(align_at(&buffer, 1), Align::Left);
        let read_back = read(&buffer, &anchors, &[]);
        assert_eq!(read_back.blocks[0].align, Align::Center);
        assert_eq!(read_back.blocks[1].align, Align::Left);
    }

    fn list_markers_stay_out_of_the_text() {
        let (view, buffer, mut anchors) = buffer();
        write(&view, &body(), &[], &mut anchors);
        let plain = read(&buffer, &anchors, &[]).to_plain();
        assert!(!plain.contains('\u{2022}'), "{plain}");
        assert!(plain.contains("- soup"), "{plain}");
        assert!(plain.contains("2. second"), "{plain}");
    }

    fn a_line_changes_kind_and_the_numbers_follow() {
        let (view, buffer, mut anchors) = buffer();
        let mut body = RichBody::default();
        for text in ["one", "two", "three"] {
            body.blocks.push(Block::new(
                BlockKind::Numbered,
                vec![mailrs_client::richtext::Span::plain(text)],
            ));
        }
        write(&view, &body, &[], &mut anchors);
        assert_eq!(
            read(&buffer, &anchors, &[]).to_plain(),
            "1. one\n2. two\n3. three"
        );
        // The quoted item and the writer's own are two lists, each from 1.
        set_quote(&buffer, 0, 1);
        assert_eq!(
            read(&buffer, &anchors, &[]).to_plain(),
            "> 1. one\n1. two\n2. three"
        );
        assert_eq!(kind_at(&buffer, 0), BlockKind::Numbered);
        assert_eq!(quote_at(&buffer, 0), 1);
        set_quote(&buffer, 0, 2);
        assert_eq!(read(&buffer, &anchors, &[]).blocks[0].quote, 2);
    }

    fn an_inserted_body_lands_at_the_cursor() {
        let (view, buffer, mut anchors) = buffer();
        write(
            &view,
            &RichBody::from_markdown("Hi there."),
            &[],
            &mut anchors,
        );
        buffer.place_cursor(&buffer.iter_at_offset(3));
        insert(&buffer, &RichBody::from_markdown("Ann\n\n- one\n- two"));
        let plain = read(&buffer, &anchors, &[]).to_plain();
        assert_eq!(plain, "Hi Ann\n\n- one\n- twothere.", "{plain}");
        assert_eq!(kind_at(&buffer, 2), BlockKind::Bullet);
        // The cursor follows the text in, ready for the next word.
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        assert_eq!(kind_at(&buffer, cursor.line()), BlockKind::Bullet);
    }

    fn a_picture_reads_back_where_it_sits() {
        let (view, buffer, mut anchors) = buffer();
        let pixel = gdk::MemoryTexture::new(
            1,
            1,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from(&[255u8, 0, 0, 255][..]),
            4,
        );
        let attachment = OutgoingAttachment {
            filename: "dot.png".into(),
            mime_type: "image/png".into(),
            data: mailrs_client::compose::FileBytes::holding(pixel.save_to_png_bytes()),
            content_id: Some("dot@mailrs".into()),
        };
        let mut body = RichBody::from_markdown("Look **here** and there");
        body.blocks[0]
            .spans
            .insert(2, Span::image("A red dot", "cid:dot@mailrs"));
        write(&view, &body, &[attachment], &mut anchors);
        assert_eq!(anchors.len(), 1);
        let read_back = read(&buffer, &anchors, &[]);
        assert_eq!(read_back, body, "{}", read_back.to_markdown());
        // A screen reader names the picture by the words that describe it.
        let picture = anchors[0]
            .anchor
            .widgets()
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Picture>().ok())
            .expect("a picture sits in the anchor");
        assert_eq!(picture.alternative_text().as_deref(), Some("A red dot"));
    }

    /// A signature's logo arrives as Markdown naming an address, with no
    /// bytes to draw it from. It still holds its place in the text, and the
    /// body that goes out still names the address it was written with.
    fn a_picture_at_an_address_reads_back_that_address() {
        const LOGO: &str = "https://example.invalid/Logo.jpg";
        let (view, buffer, mut anchors) = buffer();
        let body = RichBody::from_markdown(&format!("![Logo]({LOGO})"));
        write(&view, &body, &[], &mut anchors);
        assert_eq!(anchors.len(), 1, "the picture has its place in the text");
        let read_back = read(&buffer, &anchors, &[]);
        assert_eq!(read_back, body, "{}", read_back.to_markdown());
        assert!(
            read_back.to_html().contains(&format!("src=\"{LOGO}\"")),
            "{}",
            read_back.to_html()
        );
        // A screen reader names the picture by the words that describe it.
        let picture = anchors[0]
            .anchor
            .widgets()
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Picture>().ok())
            .expect("a picture sits in the anchor");
        assert_eq!(picture.alternative_text().as_deref(), Some("Logo"));
    }

    /// Asking a stranger's server for a copy of a picture it sent would
    /// tell that server that this person has read the mail it arrived in.
    /// A quoted picture keeps the words that stand for it and is never
    /// asked for, whatever the quote made of its line.
    fn a_quoted_picture_keeps_its_words() {
        const LOGO: &str = "https://example.invalid/Logo.jpg";
        let (view, buffer, mut anchors) = buffer();
        let body = RichBody::from_markdown(&format!(
            "> ![Logo]({LOGO})\n> - ![List]({LOGO})\n> # ![Big]({LOGO})"
        ));
        assert!(
            // Blank lines stay unquoted in the model; the writers quote them.
            body.blocks
                .iter()
                .filter(|b| !b.is_blank())
                .all(|block| block.is_quote()),
            "the quote holds the list and the heading too: {}",
            body.to_markdown()
        );
        write(&view, &body, &[], &mut anchors);
        assert!(anchors.is_empty(), "no picture is drawn for a quote");
        let words = read(&buffer, &anchors, &[]).to_plain();
        for word in ["[Logo]", "[List]", "[Big]"] {
            assert!(words.contains(word), "{words}");
        }
    }

    /// Bytes GDK does not read itself would go to glycin's sandboxed
    /// loader, which can keep a synchronous caller waiting for good. The
    /// picture takes its place at once, as a placeholder, and the decode
    /// happens away from the GTK thread. These bytes are no picture at
    /// all, so no loader starts and the check waits on nothing.
    fn a_picture_gdk_cannot_read_itself_waits_in_a_placeholder() {
        let (view, buffer, mut anchors) = buffer();
        let mut at = buffer.end_iter();
        insert_image(
            &view,
            &mut at,
            "odd@mailrs",
            "odd",
            b"plain words",
            &mut anchors,
        );
        assert_eq!(anchors.len(), 1, "the picture has its place in the text");
        let picture = anchors[0]
            .anchor
            .widgets()
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Picture>().ok())
            .expect("a picture sits in the anchor");
        assert!(picture.paintable().is_some(), "the placeholder shows");
        assert!(picture.width_request() > 0 && picture.height_request() > 0);
        let read_back = read(&buffer, &anchors, &[]);
        assert_eq!(
            read_back.blocks[0].spans[0].image.as_deref(),
            Some("cid:odd@mailrs"),
            "{}",
            read_back.to_markdown()
        );
    }

    fn typing_after_styled_words_carries_the_style_on() {
        let (view, buffer, mut anchors) = buffer();
        write(
            &view,
            &RichBody::from_markdown("plain **bold**"),
            &[],
            &mut anchors,
        );
        let (style, link) = style_before(&buffer.end_iter());
        assert!(style.bold && link.is_none());
        // Inside the plain words, and at the start of the line, where the
        // line's own style stands in for the one before.
        assert_eq!(
            style_before(&buffer.iter_at_offset(3)),
            (Style::default(), None)
        );
        assert_eq!(style_before(&buffer.start_iter()), (Style::default(), None));
        // A colored word passes its colors on the same way.
        write(
            &view,
            &RichBody::from_markdown(
                "<span style=\"color:#ff0000;background-color:#00ff00\">hot</span>",
            ),
            &[],
            &mut anchors,
        );
        let (style, _) = style_before(&buffer.end_iter());
        assert_eq!(style.color, Some([0xff, 0x00, 0x00]));
        assert_eq!(style.highlight, Some([0x00, 0xff, 0x00]));
    }
}
