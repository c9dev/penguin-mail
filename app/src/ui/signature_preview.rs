//! Preview for the signature box: a toggle at the end of its formatting
//! bar shows the signature the way messages carry it, in place of the text.
//!
//! The box holds Markdown or HTML, so the writer sees the marks and tags.
//! The preview renders the same HTML a sent message gets, on the sealed
//! page the composer's Preview uses, which runs no script and loads
//! nothing from the network.

use adw::prelude::*;
use mailrs_domain::translate::gettext;

use crate::web::WebView;

/// Puts a Preview toggle at the end of `bar`, and returns what takes the
/// place of `editor`, the scrolled signature box around `view`: the box, or
/// its preview as it goes out from `email` while the toggle is on. The
/// bar's other buttons rest while the preview shows, since they work on
/// the text.
pub fn toggle(
    bar: &gtk::Box,
    editor: &impl IsA<gtk::Widget>,
    view: &gtk::TextView,
    email: &str,
) -> gtk::Stack {
    let title = gettext("Preview");
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .vhomogeneous(false)
        .build();
    stack.add_named(editor, Some("edit"));

    let button = gtk::ToggleButton::builder()
        .label(&title)
        .css_classes(["flat"])
        .hexpand(true)
        .halign(gtk::Align::End)
        .build();
    let mut tools = Vec::new();
    let mut child = bar.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        tools.push(widget);
    }
    bar.append(&button);

    // An import from Gmail sets the text while the preview shows. Switching
    // the preview off then shows the new text instead of a stale page.
    let weak = button.downgrade();
    view.buffer().connect_changed(move |_| {
        if let Some(button) = weak.upgrade() {
            button.set_active(false);
        }
    });

    let (view, email) = (view.clone(), email.to_string());
    let weak = stack.downgrade();
    // A web view is heavy, so the first time the toggle goes on builds it.
    let page = std::cell::OnceCell::new();
    button.connect_toggled(move |button| {
        let Some(stack) = weak.upgrade() else { return };
        let on = button.is_active();
        for tool in &tools {
            tool.set_sensitive(!on);
        }
        if !on {
            stack.set_visible_child_name("edit");
            view.grab_focus();
            return;
        }
        let page = page.get_or_init(|| {
            let page = WebView::sealed();
            let shown = page.widget();
            shown.set_size_request(-1, 120);
            crate::ui::name(&shown, &title);
            stack.add_named(&shown, Some("preview"));
            page
        });
        let buffer = view.buffer();
        let template = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        let body = mailrs_client::compose::signature_html(&template, &email);
        let dark = adw::StyleManager::default().is_dark();
        page.load_html(&mailrs_client::compose::preview_page(&title, &body, dark));
        stack.set_visible_child_name("preview");
    });
    stack
}
