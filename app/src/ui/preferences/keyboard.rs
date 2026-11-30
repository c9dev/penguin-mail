//! The Keyboard page of Preferences: which set of keys the windows start
//! from, and one row per shortcut that can move, to press a new key on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use mailrs_domain::translate::{fill, gettext};

use crate::app::App;
use crate::ui::window::shortcuts::edit::{self, Chord, Keymap, Plan, Row, Slot};
use mailrs_client::settings::{Change, Settings};

pub(super) fn page(app: &Rc<App>, settings: &Settings) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Keyboard"))
        .name("keyboard")
        .icon_name("input-keyboard-symbolic")
        .build();
    let preset = adw::PreferencesGroup::new();
    let start = super::combo(
        app,
        &gettext("Start From"),
        Some(&gettext(
            "Gmail uses its single-letter keys where the app has the action",
        )),
        settings.shortcut_preset,
        Change::ShortcutPreset,
    );
    preset.add(&start);
    page.add(&preset);
    let pages = Rc::new(Pages {
        app: Rc::downgrade(app),
        page: page.clone(),
        shown: RefCell::default(),
    });
    pages.refresh();
    // The combo saves the preset first, so the rows draw the new keys.
    start.connect_selected_notify(move |_| pages.refresh());
    page
}

struct Pages {
    app: std::rc::Weak<App>,
    page: adw::PreferencesPage,
    shown: RefCell<Vec<adw::PreferencesGroup>>,
}

impl Pages {
    /// Draws the groups again from the settings.
    fn refresh(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        for group in self.shown.take() {
            self.page.remove(&group);
        }
        let settings = app.settings();
        let map = Keymap::of(settings.shortcut_preset, &settings.shortcuts);
        let mut section = String::new();
        let mut group: Option<adw::PreferencesGroup> = None;
        for row in edit::rows(&map) {
            if row.section != section {
                section.clone_from(&row.section);
                let next = adw::PreferencesGroup::builder().title(&section).build();
                self.page.add(&next);
                self.shown.borrow_mut().push(next.clone());
                group = Some(next);
            }
            if let Some(group) = &group {
                group.add(&self.row(&app, &row));
            }
        }
        let footer = adw::PreferencesGroup::builder()
            .description(gettext(
                "The composer, the calendar, and the mailbox and flag numbers keep their keys. Keyboard Shortcuts lists every key.",
            ))
            .build();
        let reset = adw::ButtonRow::builder()
            .title(gettext("Reset All Keys"))
            .sensitive(!settings.shortcuts.is_empty())
            .build();
        let pages = Rc::downgrade(self);
        reset.connect_activated(move |_| {
            let Some(pages) = pages.upgrade() else { return };
            if let Some(app) = pages.app.upgrade() {
                app.change_settings(Change::Shortcuts(Vec::new()));
            }
            pages.refresh();
        });
        footer.add(&reset);
        self.page.add(&footer);
        self.shown.borrow_mut().push(footer);
    }

    fn row(self: &Rc<Self>, app: &Rc<App>, row: &Row) -> adw::ActionRow {
        let widget = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&row.title))
            .activatable(true)
            .build();
        let now = row.labels.join(", ");
        widget.set_tooltip_text(Some(&fill(
            &gettext("Press to choose a new key. Now {key}."),
            &[("key", &now)],
        )));
        widget
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Description(&now)]);
        let keys = gtk::Box::builder()
            .spacing(6)
            .valign(gtk::Align::Center)
            .build();
        for label in &row.labels {
            keys.append(
                &gtk::Label::builder()
                    .label(label)
                    .css_classes(["keycap"])
                    .build(),
            );
        }
        widget.add_suffix(&keys);
        if row.changed {
            let undo = gtk::Button::builder()
                .icon_name("edit-undo-symbolic")
                .valign(gtk::Align::Center)
                .tooltip_text(gettext("Restore Default Key"))
                .css_classes(["flat"])
                .build();
            undo.update_property(&[gtk::accessible::Property::Label(&fill(
                &gettext("Restore the default key for {action}"),
                &[("action", &row.title)],
            ))]);
            let (pages, slots) = (Rc::downgrade(self), row.slots.clone());
            undo.connect_clicked(move |_| {
                let Some(pages) = pages.upgrade() else { return };
                if let Some(app) = pages.app.upgrade() {
                    let user = app.settings().shortcuts;
                    app.change_settings(Change::Shortcuts(edit::reset(&user, &slots)));
                }
                pages.refresh();
            });
            widget.add_suffix(&undo);
        }
        let (pages, title, slots) = (Rc::downgrade(self), row.title.clone(), row.slots.clone());
        let weak = Rc::downgrade(app);
        widget.connect_activated(move |row| {
            if let (Some(pages), Some(app)) = (pages.upgrade(), weak.upgrade()) {
                record(&app, &pages, row, &title, &slots);
            }
        });
        widget
    }
}

/// Asks for a key and puts it on the key of `slots` that suits it. Escape cancels, Backspace goes
/// back to the default, and a key another shortcut has asks what to do.
fn record(app: &Rc<App>, pages: &Rc<Pages>, over: &adw::ActionRow, title: &str, slots: &[Slot]) {
    let slots = slots.to_vec();
    let dialog = adw::AlertDialog::builder()
        .heading(fill(&gettext("Press a Key for {action}"), &[("action", title)]))
        .body(gettext(
            "Press the key or combination you want. Escape cancels and Backspace restores the default.",
        ))
        .build();
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.set_close_response("cancel");
    // Once a key has been taken, the dialog waits for its buttons.
    let asking = Rc::new(Cell::new(false));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (weak_app, weak_pages, dialog_weak, asking_now) = (
        Rc::downgrade(app),
        Rc::downgrade(pages),
        dialog.downgrade(),
        Rc::clone(&asking),
    );
    let apply = move |list: Vec<mailrs_client::settings::ShortcutOverride>| {
        if let (Some(app), Some(pages)) = (weak_app.upgrade(), weak_pages.upgrade()) {
            app.change_settings(Change::Shortcuts(list));
            pages.refresh();
        }
    };
    let apply = Rc::new(apply);
    let settings_app = Rc::downgrade(app);
    let swap_with: Rc<RefCell<Option<Vec<mailrs_client::settings::ShortcutOverride>>>> =
        Rc::default();
    let (swap_now, apply_now) = (Rc::clone(&swap_with), Rc::clone(&apply));
    keys.connect_key_pressed(move |_, key, _, state| {
        let (Some(dialog), Some(app)) = (dialog_weak.upgrade(), settings_app.upgrade()) else {
            return glib::Propagation::Proceed;
        };
        if asking_now.get() {
            return glib::Propagation::Proceed;
        }
        let plain = !state.intersects(
            gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::META_MASK,
        );
        let settings: Settings = app.settings();
        if plain && key == gdk::Key::Escape {
            dialog.force_close();
            return glib::Propagation::Stop;
        }
        if plain && key == gdk::Key::BackSpace {
            apply_now(edit::reset(&settings.shortcuts, &slots));
            dialog.force_close();
            return glib::Propagation::Stop;
        }
        let Some(chord) = Chord::from_press(key, state) else {
            return glib::Propagation::Stop;
        };
        match edit::plan(
            settings.shortcut_preset,
            &settings.shortcuts,
            &slots,
            &chord,
        ) {
            None => dialog.force_close(),
            Some(Plan::Set(list)) => {
                apply_now(list);
                dialog.force_close();
            }
            Some(Plan::Refused(reason)) => dialog.set_body(&reason.words()),
            Some(Plan::Taken { by, swap }) => {
                asking_now.set(true);
                let pair = [("key", chord.label()), ("action", by)];
                let pair: Vec<(&str, &str)> = pair.iter().map(|(k, v)| (*k, v.as_str())).collect();
                match swap {
                    Some(list) => {
                        dialog.set_body(&fill(
                            &gettext("{key} already runs {action}. Swap the two keys?"),
                            &pair,
                        ));
                        dialog.add_response("swap", &gettext("Swap"));
                        dialog.set_response_appearance("swap", adw::ResponseAppearance::Suggested);
                        dialog.set_default_response(Some("swap"));
                        swap_now.replace(Some(list));
                    }
                    None => dialog.set_body(&fill(
                        &gettext("{key} already runs {action}, which cannot take another key."),
                        &pair,
                    )),
                }
            }
        }
        glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    dialog.connect_response(None, move |_, response| {
        if response == "swap"
            && let Some(list) = swap_with.take()
        {
            apply(list);
        }
    });
    dialog.present(Some(over));
}
