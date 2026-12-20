//! Bold, Italic and Link for the signature box.
//!
//! The box holds Markdown or HTML as text, so each button writes the marks
//! around the selection: `**bold**`, `*italic*` and `[text](address)` in a
//! Markdown signature, the matching tags in an HTML one. What is stored and
//! sent stays the text the writer sees.

use adw::prelude::*;
use gtk::glib;
use mailrs_client::compose::is_html_signature;
use mailrs_domain::translate::gettext;

/// What a button or shortcut makes of the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Bold,
    Italic,
    Link,
}

/// The address a new link starts with, selected so typing replaces it.
const ADDRESS: &str = "https://";

/// A row of formatting buttons for the signature box `view`, which also
/// takes Ctrl+B, Ctrl+I and Ctrl+K as the composer does. The caller places it.
pub fn bar(view: &gtk::TextView) -> gtk::Box {
    let bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(2)
        .margin_top(6)
        .build();
    let shortcuts = gtk::ShortcutController::new();
    // The composer's letters, tooltips and link icon, so the two bars match.
    for (mark, face, tip, keys) in [
        (
            Mark::Bold,
            Some("<b>B</b>"),
            gettext("Bold (Ctrl+B)"),
            "<Primary>b",
        ),
        (
            Mark::Italic,
            Some("<i>I</i>"),
            gettext("Italic (Ctrl+I)"),
            "<Primary>i",
        ),
        (Mark::Link, None, gettext("Link (Ctrl+K)"), "<Primary>k"),
    ] {
        let button = gtk::Button::builder()
            .tooltip_text(&tip)
            .css_classes(["flat"])
            .build();
        match face {
            Some(markup) => button.set_child(Some(
                &gtk::Label::builder()
                    .label(markup)
                    .use_markup(true)
                    .width_chars(2)
                    .build(),
            )),
            None => button.set_icon_name("penguin-mail-link-symbolic"),
        }
        // A letter reads out as the bare letter; the name says what it does.
        crate::ui::name_with_shortcut(&button, &tip);
        let weak = view.downgrade();
        button.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                apply(&view, mark);
                view.grab_focus();
            }
        });
        bar.append(&button);
        let weak = view.downgrade();
        shortcuts.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(keys),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(view) = weak.upgrade() {
                    apply(&view, mark);
                }
                glib::Propagation::Stop
            })),
        ));
    }
    view.add_controller(shortcuts);
    bar
}

/// Writes `mark` around the selection in `view`, or takes it off when the
/// selection already has it, and selects what the writer types next.
fn apply(view: &gtk::TextView, mark: Mark) {
    if !view.is_editable() {
        return;
    }
    let buffer = view.buffer();
    let html = is_html_signature(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), false));
    let (mut start, mut end) = buffer.selection_bounds().unwrap_or_else(|| {
        let at = buffer.iter_at_mark(&buffer.get_insert());
        (at, at)
    });
    let selected = buffer.text(&start, &end, false);
    let (text, chosen) = marked(&selected, mark, html);
    let offset = start.offset();
    buffer.begin_user_action();
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &text);
    buffer.end_user_action();
    let from = buffer.iter_at_offset(offset + chosen.start as i32);
    let to = buffer.iter_at_offset(offset + chosen.end as i32);
    buffer.select_range(&from, &to);
}

/// `selected` with `mark` written around it, or taken off when it already
/// wears it, and the character range in the result to select afterwards:
/// the words, or a new link's address. Leading and trailing whitespace,
/// newlines included, stays outside the marks.
fn marked(selected: &str, mark: Mark, html: bool) -> (String, std::ops::Range<usize>) {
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
fn mark_core(selected: &str, mark: Mark, html: bool) -> (String, std::ops::Range<usize>) {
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
}
