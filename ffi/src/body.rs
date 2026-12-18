//! What the composer's body asks of Rust: Markdown typed into styled lines,
//! Markdown pasted from another app, and the page the preview shows. The
//! windows keep the words; these say what they become.

use mailrs_client::compose::{self, pictures};
use mailrs_client::richtext::RichBody;
use mailrs_client::stray_markdown;
use mailrs_domain::translate::gettext;

use crate::compose::{Answer, DraftData, WritingFormat};
use crate::{FfiError, PenguinMail};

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
