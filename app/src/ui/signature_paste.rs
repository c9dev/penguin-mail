//! Formatted text pasted into a signature keeps its formatting.
//!
//! A signature is kept as Markdown or HTML in a plain text box, so the
//! box's own paste keeps only the words of text copied from a web page or
//! an office suite. A paste that offers HTML arrives as the Markdown that
//! matches it instead: bold, italics, links and pictures. Markdown cannot
//! hold a table, so a signature laid out in one arrives as its HTML.

use gtk::{gdk, glib, prelude::*};
use mailrs_client::compose::{
    expand_html_signature, is_html_signature, signature_names_local_file,
};
use mailrs_client::richtext::{BlockKind, RichBody};

/// The most of a copied HTML fragment read. A signature is a few lines,
/// and a copy larger than this pastes as plain text.
const LIMIT: usize = 1 << 20;

/// Makes a paste into the signature box `view` keep its formatting.
///
/// A signature already written in HTML takes the paste as the box always
/// did, since Markdown in the middle of HTML would show its marks. A paste
/// that replaces all of it starts anew.
pub fn keep_formatting(view: &gtk::TextView) {
    view.connect_paste_clipboard(|view| {
        let clipboard = view.clipboard();
        if !view.is_editable() || !clipboard.formats().contain_mime_type("text/html") {
            return;
        }
        let buffer = view.buffer();
        let alone = will_be_alone(&buffer);
        if !alone
            && is_html_signature(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), false))
        {
            return;
        }
        // The HTML only arrives after a wait, so the view's own paste stops
        // here and runs below when the copy holds nothing to keep.
        view.stop_signal_emission_by_name("paste-clipboard");
        let view = view.clone();
        glib::spawn_future_local(async move {
            let words = clipboard.read_text_future().await.ok().flatten();
            // The source of an HTML signature, copied from an editor that
            // colors it, is the signature itself and not words about one.
            let source = alone && words.is_some_and(|words| is_html_signature(&words));
            let pasted = match source {
                true => String::new(),
                false => read_html(&clipboard)
                    .await
                    .map(|html| signature_of(&html, alone))
                    .unwrap_or_default(),
            };
            let buffer = view.buffer();
            if pasted.is_empty() {
                buffer.paste_clipboard(&clipboard, None, true);
                return;
            }
            buffer.begin_user_action();
            buffer.delete_selection(true, true);
            buffer.insert_interactive_at_cursor(&pasted, true);
            buffer.end_user_action();
            view.scroll_mark_onscreen(&buffer.get_insert());
        });
    });
}

/// Whether a paste into `buffer` leaves nothing beside it: the box is empty,
/// or everything in it is selected.
fn will_be_alone(buffer: &gtk::TextBuffer) -> bool {
    let (from, to) = buffer
        .selection_bounds()
        .unwrap_or_else(|| (buffer.start_iter(), buffer.start_iter()));
    let around = [
        buffer.text(&buffer.start_iter(), &from, false),
        buffer.text(&to, &buffer.end_iter(), false),
    ];
    around.iter().all(|text| text.trim().is_empty())
}

/// What the box takes for a copied HTML fragment: its HTML when it is a
/// whole signature laid out in a table, else its Markdown.
fn signature_of(html: &str, alone: bool) -> String {
    match alone {
        true => laid_out(html).unwrap_or_else(|| markdown_of(html)),
        false => markdown_of(html),
    }
}

/// The copied `html` as an HTML signature, when it holds a table. A page
/// can put any address in what it hands to the clipboard, and a signature
/// that names a file on this computer would send that file with every
/// message, so one that does is not kept.
fn laid_out(html: &str) -> Option<String> {
    if !html.to_ascii_lowercase().contains("<table") || signature_names_local_file(html) {
        return None;
    }
    let signature = expand_html_signature(html, "")?;
    // Browsers put a `<meta>` naming the encoding before what they copy.
    let kept = match signature.html.strip_prefix("<meta") {
        Some(rest) => rest.split_once('>')?.1.trim_start(),
        None => &signature.html,
    };
    (!signature.shown.is_empty() && is_html_signature(kept)).then(|| kept.to_string())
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

/// Needs a display, so the shared run of GTK checks calls it.
#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    const TABLE: &str = "<table><tr><td style=\"color:#16b8d4\"><b>Jane Doe</b></td></tr></table>";

    /// What the box holds after a paste of `html` with `words` beside it,
    /// into a box that held `before`, all of it selected when `select`.
    async fn after(before: &str, select: bool, html: &str, words: &str) -> String {
        let view = gtk::TextView::new();
        keep_formatting(&view);
        let window = gtk::Window::builder().child(&view).build();
        window.present();
        let buffer = view.buffer();
        buffer.set_text(before);
        if select {
            buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        }
        let offer = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes("text/html", &glib::Bytes::from(html.as_bytes())),
            gdk::ContentProvider::for_value(&words.to_value()),
        ]);
        view.clipboard().set_content(Some(&offer)).unwrap();
        view.emit_by_name::<()>("paste-clipboard", &[]);
        let text = || buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        for _ in 0..100 {
            glib::timeout_future(std::time::Duration::from_millis(20)).await;
            if text() != before {
                break;
            }
        }
        let text = text().to_string();
        window.close();
        text
    }

    pub(crate) async fn a_paste_through_the_clipboard() {
        assert_eq!(after("", false, TABLE, "Jane Doe").await, TABLE);
        // It replaces a signature already there, in HTML or not.
        assert_eq!(after("<p>Old</p>", true, TABLE, "Jane Doe").await, TABLE);
        // An editor hands over source as colored text with the tags escaped.
        let colored = "<div><span style=\"color:#800\">&lt;table&gt;</span>Jane</div>";
        assert_eq!(after("", false, colored, TABLE).await, TABLE);
        assert_eq!(
            after("Best, ", false, "<b>Jane</b>", "Jane").await,
            "Best, **Jane**"
        );
    }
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
    fn a_signature_laid_out_in_a_table_keeps_its_html() {
        let table = "<table style=\"color:#172536\"><tr><td><img alt=\"Example\" \
            src=\"data:image/png;base64,bG9nbw==\"></td>\
            <td style=\"border-left:2px solid #16b8d4\"><b>Jane Doe</b></td></tr></table>";
        for copied in [
            format!("<meta charset='utf-8'>{table}"),
            format!("<html><body>\n{table}\n</body></html>"),
        ] {
            assert_eq!(signature_of(&copied, true), table);
        }
        // Beside words already in the box, HTML would show its tags.
        assert!(!signature_of(table, false).contains("<table"));
        // Without a table, Markdown holds it.
        assert_eq!(signature_of("<p><b>Jane</b></p>", true), "**Jane**");
    }

    #[test]
    fn a_copied_table_that_names_a_file_here_is_not_kept() {
        let file = match cfg!(windows) {
            true => "file:///C:/Users/jane/id.png",
            false => "file:///home/jane/id.png",
        };
        let copied = format!("<table><tr><td>Jane<img src=\"{file}\"></td></tr></table>");
        assert!(!signature_of(&copied, true).contains("<table"));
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
