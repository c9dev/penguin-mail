//! What the composer's body asks of Rust: Markdown typed into styled lines,
//! Markdown pasted from another app, and the page the preview shows. The
//! windows keep the words; these say what they become.

use mailrs_client::compose::{self, pictures, web_picture};
use mailrs_client::richtext::{Block, BlockKind, RichBody, Span, Style};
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
}

impl From<BlockKind> for BodyKind {
    fn from(kind: BlockKind) -> Self {
        match kind {
            BlockKind::Paragraph => BodyKind::Paragraph,
            BlockKind::Heading(level) => BodyKind::Heading { level },
            BlockKind::Bullet => BodyKind::Bullet,
            BlockKind::Numbered => BodyKind::Numbered,
            BlockKind::Code => BodyKind::Code,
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
                Block::new(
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
                                ..Style::default()
                            },
                            link: span.link,
                            image: span.image,
                        })
                        .collect(),
                )
                .quoted(line.quote)
            })
            .collect(),
    }
    .to_html()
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
                    .flatten())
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
            }],
        }]);
        assert!(html.contains("<h3"), "{html}");
    }
}
