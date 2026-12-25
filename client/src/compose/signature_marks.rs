//! Bold, Italic and Link for the signature box.
//!
//! The box holds Markdown or HTML as text, so each button writes the marks
//! around the selection: `**bold**`, `*italic*` and `[text](address)` in a
//! Markdown signature, the matching tags in an HTML one. What is stored and
//! sent stays the text the writer sees. Both front ends call this, so the
//! marks a button writes are the same on Linux and on the Mac.

use std::ops::Range;

use super::is_html_signature;

/// What a button or shortcut makes of the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Link,
}

/// The address a new link starts with, selected so typing replaces it.
const ADDRESS: &str = "https://";

/// A signature after a mark went on or came off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    /// The whole signature.
    pub text: String,
    /// The characters to select afterwards, counted in `char`s.
    pub selection: Range<usize>,
}

/// `mark` written around the characters `selection` covers in the whole
/// signature `text`, or taken off when they already wear it. The signature
/// as a whole decides between Markdown and HTML marks. A selection past the
/// end is clamped to what the text holds, and a backwards one becomes the
/// cursor at its end.
pub fn mark_signature(text: &str, selection: Range<usize>, mark: Mark) -> Marked {
    let html = is_html_signature(text);
    let byte = |at: usize| text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    let end = byte(selection.end);
    let start = byte(selection.start).min(end);
    let (middle, chosen) = marked(&text[start..end], mark, html);
    let before = text[..start].chars().count();
    Marked {
        text: format!("{}{middle}{}", &text[..start], &text[end..]),
        selection: chosen.start + before..chosen.end + before,
    }
}

/// `selected` with `mark` written around it, or taken off when it already
/// wears it, and the character range in the result to select afterwards:
/// the words, or a new link's address. Leading and trailing whitespace,
/// newlines included, stays outside the marks. `html` says which marks the
/// signature uses.
pub fn marked(selected: &str, mark: Mark, html: bool) -> (String, Range<usize>) {
    let chars = |text: &str| text.chars().count();
    let core = selected.trim();
    let lead = &selected[..selected.len() - selected.trim_start().len()];
    let trail = &selected[lead.len() + core.len()..];
    let (text, range) = mark_core(core, mark, html);
    let shift = chars(lead);
    (
        format!("{lead}{text}{trail}"),
        range.start + shift..range.end + shift,
    )
}

/// `marked` for text with no outer whitespace.
fn mark_core(selected: &str, mark: Mark, html: bool) -> (String, Range<usize>) {
    let chars = |text: &str| text.chars().count();
    let (open, close) = match (mark, html) {
        (Mark::Bold, false) => ("**", "**"),
        (Mark::Italic, false) => ("*", "*"),
        (Mark::Bold, true) => ("<b>", "</b>"),
        (Mark::Italic, true) => ("<i>", "</i>"),
        (Mark::Link, false) => {
            let text = format!("[{selected}]({ADDRESS})");
            let at = chars(selected) + 3;
            return (text, at..at + chars(ADDRESS));
        }
        (Mark::Link, true) => {
            let text = format!("<a href=\"{ADDRESS}\">{selected}</a>");
            let at = chars("<a href=\"");
            return (text, at..at + chars(ADDRESS));
        }
    };
    // Bold in Markdown is two stars, so `**Jane**` is bold but not italic,
    // while `***Jane***` is both.
    let only_bold = selected.starts_with("**") && !selected.starts_with("***");
    let mut worn = selected.len() >= open.len() + close.len()
        && selected.starts_with(open)
        && selected.ends_with(close)
        && !(mark == Mark::Italic && !html && only_bold);
    if worn {
        // `**a** and **b**` starts and ends with the mark but is two spans.
        let inner = &selected[open.len()..selected.len() - close.len()];
        let rest = if mark == Mark::Italic && !html {
            inner.replace("**", "")
        } else {
            inner.to_string()
        };
        worn = !rest.contains(open);
    }
    if worn {
        let inner = &selected[open.len()..selected.len() - close.len()];
        return (inner.to_string(), 0..chars(inner));
    }
    let at = chars(open);
    (format!("{open}{selected}{close}"), at..at + chars(selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_around_the_selection() {
        assert_eq!(marked("Jane", Mark::Bold, false), ("**Jane**".into(), 2..6));
        assert_eq!(marked("Jane", Mark::Italic, false), ("*Jane*".into(), 1..5));
        assert_eq!(
            marked("Jane", Mark::Bold, true),
            ("<b>Jane</b>".into(), 3..7)
        );
        assert_eq!(
            marked("Jane", Mark::Italic, true),
            ("<i>Jane</i>".into(), 3..7)
        );
        assert_eq!(
            marked("", Mark::Bold, false),
            ("****".into(), 2..2),
            "the cursor lands inside"
        );
    }

    #[test]
    fn a_link_selects_its_address() {
        assert_eq!(
            marked("Jürgen", Mark::Link, false),
            ("[Jürgen](https://)".into(), 9..17)
        );
        assert_eq!(
            marked("site", Mark::Link, true),
            ("<a href=\"https://\">site</a>".into(), 9..17)
        );
    }

    #[test]
    fn a_marked_selection_loses_its_mark() {
        assert_eq!(marked("**Jane**", Mark::Bold, false), ("Jane".into(), 0..4));
        assert_eq!(marked("*Jane*", Mark::Italic, false), ("Jane".into(), 0..4));
        assert_eq!(
            marked("<b>Jane</b>", Mark::Bold, true),
            ("Jane".into(), 0..4)
        );
        // Bold is not italic, so Italic adds its star.
        assert_eq!(
            marked("**Jane**", Mark::Italic, false),
            ("***Jane***".into(), 1..9)
        );
        // Bold and italic together lose the italic.
        assert_eq!(
            marked("***Jane***", Mark::Italic, false),
            ("**Jane**".into(), 0..8)
        );
    }

    #[test]
    fn whitespace_stays_outside_the_marks() {
        assert_eq!(
            marked("Jane\n", Mark::Bold, false),
            ("**Jane**\n".into(), 2..6)
        );
        assert_eq!(
            marked(" \nJane  ", Mark::Italic, true),
            (" \n<i>Jane</i>  ".into(), 5..9)
        );
        assert_eq!(
            marked("**Jane**\n", Mark::Bold, false),
            ("Jane\n".into(), 0..4)
        );
    }

    #[test]
    fn two_marked_spans_are_not_one() {
        assert_eq!(
            marked("**a** and **b**", Mark::Bold, false),
            ("****a** and **b****".into(), 2..17)
        );
        assert_eq!(
            marked("<b>a</b> and <b>b</b>", Mark::Bold, true),
            ("<b><b>a</b> and <b>b</b></b>".into(), 3..24)
        );
    }

    #[test]
    fn the_whole_signature_gets_the_mark_where_the_selection_is() {
        let marked = mark_signature("Jürgen Smith\nAcme", 7..12, Mark::Bold);
        assert_eq!(marked.text, "Jürgen **Smith**\nAcme");
        assert_eq!(marked.selection, 9..14);
        let cursor = mark_signature("Jürgen", 6..6, Mark::Link);
        assert_eq!(cursor.text, "Jürgen[](https://)");
        assert_eq!(cursor.selection, 9..17);
    }

    #[test]
    fn an_html_signature_takes_tags() {
        let marked = mark_signature("<p>Jane Doe</p>", 3..7, Mark::Italic);
        assert_eq!(marked.text, "<p><i>Jane</i> Doe</p>");
        assert_eq!(marked.selection, 6..10);
    }

    #[test]
    fn a_selection_out_of_range_is_clamped() {
        let marked = mark_signature("Jane", 2..40, Mark::Bold);
        assert_eq!(marked.text, "Ja**ne**");
        let (from, to) = (3, 1);
        let backwards = mark_signature("Jane", from..to, Mark::Bold);
        assert_eq!(backwards.text, "J****ane");
    }
}
