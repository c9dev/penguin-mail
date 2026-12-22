//! A sender's signature choice, saved only when the dialog is accepted.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_domain::translate::{fill, gettext};

use crate::app::App;
use mailrs_client::settings::{Change, SignatureMode};

pub(super) fn show(app: &Rc<App>, parent: &impl IsA<gtk::Widget>, account: &str, email: &str) {
    let settings = app.settings();
    let modes = [
        SignatureMode::Account,
        SignatureMode::Custom,
        SignatureMode::None,
    ];
    let selected = modes
        .iter()
        .position(|m| *m == settings.signature_mode(account, email))
        .unwrap_or(0) as u32;
    let title = fill(&gettext("Signature for {account}"), &[("account", email)]);
    let dialog = adw::AlertDialog::builder().heading(&title).build();
    let group = adw::PreferencesGroup::new();
    let labels = [
        gettext("Use Account Signature"),
        gettext("Custom Signature"),
        gettext("No signature"),
    ];
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let choice = adw::ComboRow::builder()
        .title(gettext("Signature"))
        .model(&gtk::StringList::new(&refs))
        .selected(selected)
        .build();
    crate::ui::combo_value::widen_value(&choice);
    group.add(&choice);
    let text = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(10)
        .bottom_margin(10)
        .left_margin(12)
        .right_margin(12)
        .accepts_tab(false)
        .build();
    text.buffer()
        .set_text(settings.signature_text(account, email));
    crate::ui::signature_paste::keep_formatting(&text);
    crate::ui::name(&text, &title);
    let help = gettext(
        "Markdown or HTML works. <email> becomes the sending address, including its suffix; <domain> becomes its domain.",
    );
    crate::ui::describe(&text, &title, &help);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text)
        .min_content_height(120)
        .max_content_height(220)
        .propagate_natural_height(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let bar = crate::ui::signature_format::bar(&text);
    let scroll = crate::ui::signature_preview::toggle(&bar, &scroll, &text, email);
    scroll.set_visible(selected == 1);
    scroll
        .bind_property("visible", &bar, "visible")
        .sync_create()
        .build();
    let weak_scroll = scroll.downgrade();
    choice.connect_selected_notify(move |choice| {
        if let Some(scroll) = weak_scroll.upgrade() {
            scroll.set_visible(choice.selected() == 1);
        }
    });
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&group);
    content.append(
        &gtk::Label::builder()
            .label(&help)
            .wrap(true)
            .xalign(0.0)
            .max_width_chars(48)
            .build(),
    );
    content.append(&bar);
    content.append(&scroll);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("save", &gettext("Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    {
        // Escape on a long signature asks before the words go.
        let (text, choice) = (text.clone(), choice.clone());
        let was = (
            selected,
            settings.signature_text(account, email).to_string(),
        );
        crate::ui::confirm_discard(dialog.upcast_ref(), move || {
            let buffer = text.buffer();
            let now = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            (choice.selected(), now.as_str()) != (was.0, was.1.as_str())
        });
    }
    let (app, email) = (Rc::downgrade(app), email.to_string());
    dialog.connect_response(Some("save"), move |_, _| {
        let Some(app) = app.upgrade() else { return };
        let buffer = text.buffer();
        app.change_settings(Change::SenderSignature {
            email: email.clone(),
            mode: modes[choice.selected() as usize],
            text: buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string(),
        });
    });
    dialog.present(Some(parent));
}
