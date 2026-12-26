//! Quick conditions for the current list, kept while moving between mailboxes.

use std::rc::Rc;

use gtk::prelude::*;
use mailrs_domain::ListFilter;
use mailrs_client::listing::header::filter_words;

pub struct Filters {
    pub button: gtk::MenuButton,
    unread: gtk::CheckButton,
    flagged: gtk::CheckButton,
    attachments: gtk::CheckButton,
}

impl Filters {
    pub fn new() -> Self {
        let words = filter_words();
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let unread = gtk::CheckButton::with_label(&words.unread);
        let flagged = gtk::CheckButton::with_label(&words.flagged);
        let attachments = gtk::CheckButton::with_label(&words.attachments);
        for check in [&unread, &flagged, &attachments] {
            super::super::name(check, &check.label().unwrap_or_default());
            content.append(check);
        }
        let hint = gtk::Label::builder()
            .label(&words.match_all)
            .css_classes(["dim-label", "caption"])
            .build();
        content.append(&hint);
        let clear = gtk::Button::with_label(&words.clear);
        content.append(&clear);
        let checks = [unread.clone(), flagged.clone(), attachments.clone()];
        clear.connect_clicked(move |_| {
            for check in &checks {
                check.set_active(false);
            }
        });
        let popover = gtk::Popover::builder().child(&content).build();
        let button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-filter-symbolic")
            .tooltip_text(&words.title)
            .popover(&popover)
            .build();
        super::super::name(&button, &words.title);
        Self {
            button,
            unread,
            flagged,
            attachments,
        }
    }

    pub fn clear(&self) {
        for check in [&self.unread, &self.flagged, &self.attachments] {
            check.set_active(false);
        }
    }

    pub fn get(&self) -> ListFilter {
        ListFilter {
            unread: self.unread.is_active(),
            flagged: self.flagged.is_active(),
            attachments: self.attachments.is_active(),
        }
    }

    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        let changed = Rc::new(changed);
        for check in [&self.unread, &self.flagged, &self.attachments] {
            let changed = Rc::clone(&changed);
            let button = self.button.downgrade();
            let checks = [
                self.unread.downgrade(),
                self.flagged.downgrade(),
                self.attachments.downgrade(),
            ];
            check.connect_toggled(move |_| {
                let Some(button) = button.upgrade() else {
                    return;
                };
                let active = checks
                    .iter()
                    .filter_map(|check| check.upgrade())
                    .any(|check| check.is_active());
                if active {
                    button.add_css_class("accent");
                } else {
                    button.remove_css_class("accent");
                }
                let words = filter_words();
                let label = if active {
                    words.active_title
                } else {
                    words.title
                };
                button.set_tooltip_text(Some(&label));
                super::super::name(&button, &label);
                changed();
            });
        }
    }
}

#[cfg(test)]
pub(super) fn check() {
    use std::cell::Cell;
    let filters = Filters::new();
    let changes = Rc::new(Cell::new(0));
    let calls = Rc::clone(&changes);
    filters.connect_changed(move || calls.set(calls.get() + 1));
    assert!(!filters.get().active());
    filters.unread.set_active(true);
    filters.flagged.set_active(true);
    assert!(filters.get().unread && filters.get().flagged);
    assert!(!filters.get().attachments);
    assert!(filters.button.has_css_class("accent"));
    filters.clear();
    assert!(!filters.get().active());
    assert!(!filters.button.has_css_class("accent"));
    assert_eq!(changes.get(), 4);
}
