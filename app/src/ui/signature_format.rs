//! Bold, Italic and Link for the signature box.
//!
//! The box holds Markdown or HTML as text, so each button writes the marks
//! around the selection: `**bold**`, `*italic*` and `[text](address)` in a
//! Markdown signature, the matching tags in an HTML one. What is stored and
//! sent stays the text the writer sees. The marks themselves come from
//! `mailrs_client::compose::signature_marks`, which the Mac app calls too.

use adw::prelude::*;
use gtk::glib;
use mailrs_client::compose::is_html_signature;
use mailrs_client::compose::signature_marks::{Mark, marked};
use mailrs_domain::translate::gettext;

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
