//! Formatted text pasted into a signature keeps its formatting.
//!
//! A signature is kept as Markdown or HTML in a plain text box, so the
//! box's own paste keeps only the words of text copied from a web page or
//! an office suite. A paste that offers HTML arrives as the Markdown that
//! matches it instead: bold, italics, links and pictures.

use gtk::{gdk, glib, prelude::*};
use mailrs_client::compose::is_html_signature;
use mailrs_client::richtext::{BlockKind, RichBody};

/// The most of a copied HTML fragment read. A signature is a few lines,
/// and a copy larger than this pastes as plain text.
const LIMIT: usize = 1 << 20;

/// Makes a paste into the signature box `view` keep its formatting.
///
/// A signature already written in HTML takes the paste as the box always
/// did, since Markdown in the middle of HTML would show its marks.
pub fn keep_formatting(view: &gtk::TextView) {
    view.connect_paste_clipboard(|view| {
        let clipboard = view.clipboard();
        if !view.is_editable() || !clipboard.formats().contain_mime_type("text/html") {
            return;
        }
        let buffer = view.buffer();
        if is_html_signature(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), false)) {
            return;
        }
        // The HTML only arrives after a wait, so the view's own paste stops
        // here and runs below when the copy holds nothing to keep.
        view.stop_signal_emission_by_name("paste-clipboard");
        let view = view.clone();
        glib::spawn_future_local(async move {
            let markdown = read_html(&clipboard)
                .await
                .map(|html| markdown_of(&html))
                .unwrap_or_default();
            let buffer = view.buffer();
            if markdown.is_empty() {
                buffer.paste_clipboard(&clipboard, None, true);
                return;
            }
            buffer.begin_user_action();
            buffer.delete_selection(true, true);
            buffer.insert_interactive_at_cursor(&markdown, true);
            buffer.end_user_action();
            view.scroll_mark_onscreen(&buffer.get_insert());
        });
    });
}

/// The HTML on the clipboard, or nothing when it cannot be read or is
/// larger than [`LIMIT`].
async fn read_html(clipboard: &gdk::Clipboard) -> Option<String> {
    let (stream, _) = clipboard
        .read_future(&["text/html"], glib::Priority::DEFAULT)
        .await
        .inspect_err(|err| tracing::info!(error = %err, "could not read the copied HTML"))
        .ok()?;
    let mut bytes = Vec::new();
    loop {
        let chunk = stream
            .read_bytes_future(64 * 1024, glib::Priority::DEFAULT)
            .await
            .ok()?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > LIMIT {
            return None;
        }
    }
    Some(decode(&bytes))
}

/// Copied HTML as text. Most programs copy it as UTF-8; some, such as
/// older Firefox releases, as UTF-16 that starts with a byte order mark.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| pair(c))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The Markdown a copied HTML fragment reads as, without the blank lines
/// around it.
fn markdown_of(html: &str) -> String {
    let mut body = RichBody::from_html(html);
    // Copied words are text, so a `<`, `*` or `_` in them must not read as
    // markup when the signature is rendered. Code keeps its characters.
    for block in body.blocks.iter_mut().filter(|b| b.kind != BlockKind::Code) {
        for span in block.spans.iter_mut().filter(|s| !s.style.code) {
            span.text = span
                .text
                .replace('<', "\\<")
                .replace('*', "\\*")
                .replace('_', "\\_");
        }
    }
    body.to_markdown().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_html_pastes_as_its_markdown() {
        let copied = "<meta charset=\"utf-8\"><p><span style=\"font-weight:700\">Jane Doe</span><br>\
            <i>Example Role</i><br><a href=\"https://example.com\">example.com</a></p>";
        assert_eq!(
            markdown_of(copied),
            "**Jane Doe**\n*Example Role*\n[example.com](https://example.com)"
        );
        assert_eq!(markdown_of("<p><br></p>"), "", "nothing to keep");
    }

    #[test]
    fn copied_text_that_looks_like_markup_stays_text() {
        assert_eq!(
            markdown_of("<p>&lt;ok&gt; *word* snake_case</p>"),
            "\\<ok> \\*word\\* snake\\_case"
        );
    }

    #[test]
    fn copied_html_decodes_from_utf8_and_utf16() {
        let text = "<b>Jürgen</b>";
        assert_eq!(decode(text.as_bytes()), text);
        let mut le = vec![0xff, 0xfe];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&le), text);
        let mut be = vec![0xfe, 0xff];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(decode(&be), text);
    }
}
