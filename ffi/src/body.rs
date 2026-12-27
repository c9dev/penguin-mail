//! What the composer's body asks of Rust: Markdown typed into styled lines,
//! Markdown pasted from another app, and the page the preview shows. The
//! windows keep the words; these say what they become.

use mailrs_client::compose::{self, pictures, web_picture};
use mailrs_client::picture_size::small_enough;
use mailrs_client::richtext::{
    Align, Block, BlockKind, Font, RichBody, SIZES, Span, Style, TableRow, choices, hex_color,
    parse_color,
};
use mailrs_client::stray_markdown;
use mailrs_domain::translate::gettext;

use crate::compose::{Answer, DraftData, WritingFormat};
use crate::{FfiError, PenguinMail};

/// The lines Remove Quoted Text takes out, and what the composer says
/// once they are gone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuotedPartData {
    pub first: u32,
    pub count: u32,
    pub said: String,
}

impl QuotedPartData {
    fn of(lines: std::ops::Range<usize>) -> Self {
        QuotedPartData {
            first: u32::try_from(lines.start).unwrap_or(u32::MAX),
            count: u32::try_from(lines.len()).unwrap_or(u32::MAX),
            said: compose::quote_removed_line(),
        }
    }
}

/// What a line of the body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BodyKind {
    Paragraph,
    /// Level 1 to 3.
    Heading {
        level: u8,
    },
    Bullet,
    Numbered,
    /// A line of a code block.
    Code,
    /// One row of a table, its cells kept apart by bars in the line.
    TableRow,
}

/// A run of words that share one style, one link or one picture.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BodySpan {
    /// The words, or the alt text of a picture.
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// A picture's source, such as `cid:` and the picture's name.
    pub image: Option<String>,
    #[uniffi(default = false)]
    pub underline: bool,
    /// The words' color as `#rrggbb`, when one is set.
    #[uniffi(default = None)]
    pub color: Option<String>,
    /// The color the words sit highlighted on, as `#rrggbb`.
    #[uniffi(default = None)]
    pub highlight: Option<String>,
    /// The font family, when one is set; none is the mail's own sans.
    #[uniffi(default = None)]
    pub font: Option<BodyFont>,
    /// The size in points, when one is set.
    #[uniffi(default = None)]
    pub size: Option<u8>,
}

/// The font families the composer offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BodyFont {
    Arial,
    Georgia,
    Times,
    Verdana,
    Courier,
}

impl From<Font> for BodyFont {
    fn from(font: Font) -> Self {
        match font {
            Font::Arial => BodyFont::Arial,
            Font::Georgia => BodyFont::Georgia,
            Font::Times => BodyFont::Times,
            Font::Verdana => BodyFont::Verdana,
            Font::Courier => BodyFont::Courier,
        }
    }
}

impl From<BodyFont> for Font {
    fn from(font: BodyFont) -> Self {
        match font {
            BodyFont::Arial => Font::Arial,
            BodyFont::Georgia => Font::Georgia,
            BodyFont::Times => Font::Times,
            BodyFont::Verdana => Font::Verdana,
            BodyFont::Courier => Font::Courier,
        }
    }
}

/// How a line's words sit across the width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BodyAlign {
    Left,
    Center,
    Right,
    Justify,
}

impl From<Align> for BodyAlign {
    fn from(align: Align) -> Self {
        match align {
            Align::Left => BodyAlign::Left,
            Align::Center => BodyAlign::Center,
            Align::Right => BodyAlign::Right,
            Align::Justify => BodyAlign::Justify,
        }
    }
}

impl From<BodyAlign> for Align {
    fn from(align: BodyAlign) -> Self {
        match align {
            BodyAlign::Left => Align::Left,
            BodyAlign::Center => Align::Center,
            BodyAlign::Right => Align::Right,
            BodyAlign::Justify => Align::Justify,
        }
    }
}

/// What a table row knows beside its words. The editor hands it back as it
/// came.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BodyTable {
    pub header: bool,
    /// How each column sits.
    pub columns: Vec<BodyAlign>,
    /// How many bytes each cell holds in the line, which tells a bar in a
    /// cell from a cell's edge. A row edited since is split at its bars.
    pub cell_lengths: Vec<u32>,
}

impl From<TableRow> for BodyTable {
    fn from(row: TableRow) -> Self {
        BodyTable {
            header: row.header,
            columns: row.alignments.into_iter().map(Into::into).collect(),
            cell_lengths: row
                .cell_lengths
                .into_iter()
                .map(|length| u32::try_from(length).unwrap_or(u32::MAX))
                .collect(),
        }
    }
}

impl From<BodyTable> for TableRow {
    fn from(table: BodyTable) -> Self {
        TableRow {
            header: table.header,
            alignments: table.columns.into_iter().map(Into::into).collect(),
            cell_lengths: table
                .cell_lengths
                .into_iter()
                .map(|length| length as usize)
                .collect(),
        }
    }
}

/// One line of the body, as the editor holds it: its kind, how many quotes
/// deep it sits, and its runs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BodyLine {
    pub kind: BodyKind,
    /// 0 for the writer's own words, 1 for what a reply quotes, 2 for what
    /// that message quoted in turn.
    pub quote: u8,
    pub spans: Vec<BodySpan>,
    /// How the line sits across the width; none is left.
    #[uniffi(default = None)]
    pub align: Option<BodyAlign>,
    /// The table shape of a table row.
    #[uniffi(default = None)]
    pub table: Option<BodyTable>,
}

impl From<BlockKind> for BodyKind {
    fn from(kind: BlockKind) -> Self {
        match kind {
            BlockKind::Paragraph => BodyKind::Paragraph,
            BlockKind::Heading(level) => BodyKind::Heading { level },
            BlockKind::Bullet => BodyKind::Bullet,
            BlockKind::Numbered => BodyKind::Numbered,
            BlockKind::Code => BodyKind::Code,
            BlockKind::TableRow => BodyKind::TableRow,
        }
    }
}

impl From<BodyKind> for BlockKind {
    fn from(kind: BodyKind) -> Self {
        match kind {
            BodyKind::Paragraph => BlockKind::Paragraph,
            BodyKind::Heading { level } => BlockKind::Heading(level.clamp(1, 3)),
            BodyKind::Bullet => BlockKind::Bullet,
            BodyKind::Numbered => BlockKind::Numbered,
            BodyKind::Code => BlockKind::Code,
            BodyKind::TableRow => BlockKind::TableRow,
        }
    }
}

/// A picture the writer put into the body, as it goes out: under its own
/// content id, with its words and its type.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct InlinePictureData {
    pub cid: String,
    /// What the picture is called to anyone who cannot see it.
    pub alt: String,
    pub filename: String,
    pub mime_type: String,
}

/// The body's HTML as the lines the editor holds.
#[uniffi::export]
pub fn body_lines(html: String) -> Vec<BodyLine> {
    RichBody::from_html(&html)
        .blocks
        .into_iter()
        .map(|block| BodyLine {
            kind: block.kind.into(),
            quote: block.quote,
            align: (block.align != Align::Left).then(|| block.align.into()),
            table: block.table.map(Into::into),
            spans: block
                .spans
                .into_iter()
                .map(|span| BodySpan {
                    text: span.text,
                    bold: span.style.bold,
                    italic: span.style.italic,
                    strike: span.style.strike,
                    code: span.style.code,
                    link: span.link,
                    image: span.image,
                    underline: span.style.underline,
                    color: span.style.color.map(hex_color),
                    highlight: span.style.highlight.map(hex_color),
                    font: span.style.font.map(Into::into),
                    size: span.style.size,
                })
                .collect(),
        })
        .collect()
}

/// The lines the editor holds as the body's HTML.
#[uniffi::export]
pub fn body_html(lines: Vec<BodyLine>) -> String {
    RichBody {
        blocks: lines
            .into_iter()
            .map(|line| {
                let mut block = Block::new(
                    line.kind.into(),
                    line.spans
                        .into_iter()
                        .map(|span| Span {
                            text: span.text,
                            style: Style {
                                bold: span.bold,
                                italic: span.italic,
                                strike: span.strike,
                                code: span.code,
                                underline: span.underline,
                                color: span.color.as_deref().and_then(parse_color),
                                highlight: span.highlight.as_deref().and_then(parse_color),
                                font: span.font.map(Into::into),
                                size: span.size,
                            },
                            link: span.link,
                            image: span.image,
                        })
                        .collect(),
                )
                .quoted(line.quote)
                .aligned(line.align.map_or(Align::Left, Into::into));
                block.table = line.table.map(Into::into);
                block
            })
            .collect(),
    }
    .to_html()
}

/// A font a picker offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FontPick {
    pub font: BodyFont,
    pub name: String,
}

/// A size a picker offers: "12 pt".
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SizePick {
    pub size: u8,
    pub label: String,
}

/// A color a palette offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ColorPick {
    /// `#rrggbb`.
    pub hex: String,
    pub name: String,
}

/// What the composer's Font, Size, color and alignment pickers offer,
/// with their words.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TextPicks {
    pub fonts: Vec<FontPick>,
    pub sizes: Vec<SizePick>,
    pub text_colors: Vec<ColorPick>,
    pub highlights: Vec<ColorPick>,
    pub font: String,
    pub default_font: String,
    pub size: String,
    pub default_size: String,
    pub text_color: String,
    pub highlight_color: String,
    pub no_color: String,
    pub underline: String,
    pub alignment: String,
    pub align_left: String,
    pub align_center: String,
    pub align_right: String,
    pub justify: String,
}

/// The composer's text pickers, in Rust's words.
#[uniffi::export]
pub fn text_picks() -> TextPicks {
    let palette = |background| {
        choices::palette(background)
            .into_iter()
            .map(|(color, name)| ColorPick {
                hex: hex_color(color),
                name,
            })
            .collect()
    };
    let words = choices::picker_words();
    TextPicks {
        fonts: Font::ALL
            .iter()
            .map(|font| FontPick {
                font: (*font).into(),
                name: font.name().to_string(),
            })
            .collect(),
        sizes: SIZES
            .iter()
            .map(|size| SizePick {
                size: *size,
                label: choices::size_label(*size),
            })
            .collect(),
        text_colors: palette(false),
        highlights: palette(true),
        font: words.font,
        default_font: words.default_font,
        size: words.size,
        default_size: words.default_size,
        text_color: words.text_color,
        highlight_color: words.highlight_color,
        no_color: words.no_color,
        underline: words.underline,
        alignment: words.alignment,
        align_left: words.align_left,
        align_center: words.align_center,
        align_right: words.align_right,
        justify: words.justify,
    }
}

/// `draft`'s rich body with the lines `convert` finds styled, or None when
/// it found none. Pictures stay where they were.
fn converted(
    draft: &DraftData,
    convert: fn(&RichBody) -> Vec<stray_markdown::Conversion>,
) -> Option<DraftData> {
    if draft.format != WritingFormat::Rich {
        return None;
    }
    let mut body = RichBody::from_html(&draft.html);
    let found = pictures::converted(&body, convert);
    if found.is_empty() {
        return None;
    }
    pictures::apply(&mut body, found);
    Some(DraftData {
        html: body.to_html(),
        ..draft.clone()
    })
}

/// Formats every run of plain lines that Markdown would change, for Format
/// in a rich body. A line already styled stays as it is.
pub(crate) fn formatted(draft: DraftData) -> DraftData {
    converted(&draft, stray_markdown::every_conversion).unwrap_or(draft)
}

#[uniffi::export]
impl PenguinMail {
    /// Whether the writer's words in a rich body still hold Markdown that
    /// nobody formatted, such as marks typed by hand. The window asks once
    /// the writer pauses.
    pub fn markdown_left(&self, html: String) -> bool {
        stray_markdown::left_in(&RichBody::from_html(&html))
    }

    /// Styles the Markdown left in the writer's words. Lines already
    /// styled, the signature and the quoted history stay as they are. None
    /// when there was nothing to format.
    pub async fn format_stray_markdown(
        &self,
        draft: DraftData,
    ) -> Result<Option<DraftData>, FfiError> {
        self.run(move |owned| -> Answer<Option<DraftData>> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                Ok(converted(&draft, stray_markdown::conversions))
            })
        })
        .await?
    }

    /// The styled body, as HTML, for text pasted into a rich body, or None
    /// when the paste is not Markdown to style: it carries styles of its
    /// own, or it reads as prose.
    pub fn paste_as_rich(&self, text: String, mime_types: Vec<String>) -> Option<String> {
        let types: Vec<&str> = mime_types.iter().map(String::as_str).collect();
        (stray_markdown::plain_text_only(&types) && stray_markdown::reads_as_markdown(&text))
            .then(|| stray_markdown::styled(&text).to_html())
    }

    /// The picture a file the writer chose is, or None when it is another
    /// kind of file, which attaches instead. The type comes from the file's
    /// first bytes, then from its name.
    pub fn inline_picture(&self, filename: String, data: Vec<u8>) -> Option<InlinePictureData> {
        let mime_type = pictures::type_of_bytes(&data)
            .or_else(|| {
                let guess = crate::compose::guessed_mime(&filename);
                guess.starts_with("image/").then_some(guess)
            })?
            .to_string();
        Some(InlinePictureData {
            cid: pictures::new_cid(),
            alt: pictures::alt_from_file_name(&filename),
            filename,
            mime_type,
        })
    }

    /// A copy of the picture a signature or a paste names by an address,
    /// for the writer to see. None when it is not an address to ask, when
    /// the picture sits in a quote, which came in with someone else's mail
    /// and would tell its host that this message was read, or when what
    /// comes back is not a picture or is too big.
    pub async fn web_picture(
        &self,
        src: String,
        in_quote: bool,
    ) -> Result<Option<Vec<u8>>, FfiError> {
        if in_quote || !web_picture::drawable(&src) {
            return Ok(None);
        }
        self.run(move |owned| -> Answer<Option<Vec<u8>>> {
            Box::pin(async move {
                let ask = src.clone();
                Ok(owned
                    .core
                    .call(async move {
                        Ok::<_, std::convert::Infallible>(web_picture::fetch(&ask).await)
                    })
                    .await
                    .ok()
                    .flatten()
                    .filter(|bytes| small_enough(bytes)))
            })
        })
        .await?
    }

    /// The lines Remove Quoted Text takes out of a styled body: the
    /// reply's quote, the line that introduces it and the blank lines left
    /// over. None when nothing is quoted.
    pub fn quoted_part(&self, lines: Vec<BodyLine>) -> Option<QuotedPartData> {
        let words: Vec<String> = lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        let depths: Vec<(u8, &str)> = lines
            .iter()
            .zip(&words)
            .map(|(line, text)| (line.quote, text.as_str()))
            .collect();
        compose::quoted_part(&depths).map(QuotedPartData::of)
    }

    /// The same for a body written as Markdown, by its lines split at each
    /// newline.
    pub fn quoted_markdown_part(&self, markdown: String) -> Option<QuotedPartData> {
        compose::quoted_markdown_part(&markdown).map(QuotedPartData::of)
    }

    /// The page the preview shows: the message as it goes out, drawn dark
    /// when the app is.
    pub fn preview_page(&self, draft: DraftData, dark: bool) -> String {
        let html = match draft.format {
            WritingFormat::Rich => draft.html,
            WritingFormat::Markdown => RichBody::from_markdown(&draft.markdown).to_html(),
        };
        compose::preview_page(&gettext("Preview"), &html, dark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_a_body_come_back_as_the_same_html() {
        let html = "<h2>Plan</h2><p>Look <strong>bold</strong>, <em>slanted</em> and \
                    <a href=\"https://example.org/\">linked</a>.</p>\
                    <ul><li>soup</li><li>salad</li></ul><ol><li>one</li></ol>\
                    <blockquote><p>they wrote</p></blockquote>";
        let lines = body_lines(html.into());
        assert_eq!(lines[0].kind, BodyKind::Heading { level: 2 });
        assert!(lines[2].spans.iter().any(|s| s.bold && s.text == "bold"));
        assert!(lines[2].spans.iter().any(|s| s.link.is_some()));
        assert_eq!(lines[4].kind, BodyKind::Bullet);
        assert_eq!(lines[7].kind, BodyKind::Numbered);
        assert_eq!(lines[9].quote, 1);
        assert_eq!(
            RichBody::from_html(&body_html(lines)),
            RichBody::from_html(html)
        );
    }

    #[test]
    fn a_table_keeps_its_header_alignment_and_cells() {
        // The bar inside a cell reads like a cell edge, which only the
        // row's measured lengths tell apart.
        let html =
            RichBody::from_markdown("| Day | Dish |\n| --- | ---: |\n| Mon | a \\| b |").to_html();
        assert_eq!(body_html(body_lines(html.clone())), html);
    }

    #[test]
    fn a_picture_keeps_its_source_and_its_alt_text() {
        let lines = body_lines("<p>See <img src=\"cid:a\" alt=\"beach\"> there</p>".into());
        let picture = lines[0].spans.iter().find(|s| s.image.is_some()).unwrap();
        assert_eq!(picture.image.as_deref(), Some("cid:a"));
        assert_eq!(picture.text, "beach");
        assert!(body_html(lines).contains("cid:a"));
    }

    #[test]
    fn a_heading_level_out_of_range_is_clamped() {
        let html = body_html(vec![BodyLine {
            kind: BodyKind::Heading { level: 9 },
            quote: 0,
            spans: vec![BodySpan {
                text: "Big".into(),
                bold: false,
                italic: false,
                strike: false,
                code: false,
                link: None,
                image: None,
                underline: false,
                color: None,
                highlight: None,
                font: None,
                size: None,
            }],
            align: None,
            table: None,
        }]);
        assert!(html.contains("<h3"), "{html}");
    }

    #[test]
    fn fonts_sizes_colors_underline_and_alignment_cross_both_ways() {
        let html = "<p style=\"text-align: center\"><span style=\"font-family: Georgia,'Times New Roman',serif; font-size: 14pt; color: #0000ff; background-color: #fff59d\"><u>Hello</u></span> there</p>";
        let lines = body_lines(html.into());
        assert_eq!(lines[0].align, Some(BodyAlign::Center));
        let hello = &lines[0].spans[0];
        assert_eq!(hello.text, "Hello");
        assert!(hello.underline);
        assert_eq!(hello.font, Some(BodyFont::Georgia));
        assert_eq!(hello.size, Some(14));
        assert_eq!(hello.color.as_deref(), Some("#0000ff"));
        assert_eq!(hello.highlight.as_deref(), Some("#fff59d"));
        assert_eq!(body_lines(body_html(lines.clone())), lines);
    }

    #[test]
    fn the_pickers_offer_rusts_fonts_sizes_and_palettes() {
        let picks = text_picks();
        assert_eq!(picks.fonts.len(), 5);
        assert_eq!(picks.sizes[3].label, "12 pt");
        assert_eq!(picks.text_colors[0].name, "Black");
        assert_eq!(picks.highlights[0].hex, "#fff59d");
        assert_eq!(picks.no_color, "No Color");
    }
}
