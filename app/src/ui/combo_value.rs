//! A combo row whose value uses the row's free width.
//!
//! `adw::ComboRow`'s own factory caps its value at 20 characters, so
//! "dana.reyes@example.com" showed as "dana.reyes@example.c…" with half
//! the row empty beside it. [`widen_value`] gives the row factories of its
//! own: the value ellipsizes only once the row runs out of room, and the
//! open list keeps the check mark beside the chosen entry.

use adw::prelude::*;

/// The most characters of the value the row keeps before anything else
/// may take its room; past them it ellipsizes when the row is short.
const MOST_KEPT: usize = 26;

/// How wide a searched list opens, in pixels.
const SEARCH_WIDTH: i32 = 260;

/// Lets `row`'s value, a `gtk::StringList` entry, take the row's free
/// width before it ellipsizes.
pub fn widen_value(row: &adw::ComboRow) {
    let shown = gtk::SignalListItemFactory::new();
    shown.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        item.set_child(Some(&label));
    });
    shown.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(label) = item.child().and_downcast::<gtk::Label>() {
            let text = text_of(item);
            item.set_accessible_label(&text);
            // The row shares its width out by what each side asks for at
            // least, and an ellipsizing label asks for one character, so a
            // long subtitle beside it took the room. Asking for the value's
            // own width, up to an address's usual length, keeps it whole.
            label.set_width_chars(text.chars().count().min(MOST_KEPT) as i32);
            label.set_label(&text);
        }
    });
    row.set_factory(Some(&shown));

    let listed = gtk::SignalListItemFactory::new();
    let weak = row.downgrade();
    listed.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        let check = gtk::Image::builder()
            .icon_name("object-select-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.append(&label);
        line.append(&check);
        item.set_child(Some(&line));
        // The check follows the row's choice while the list is open; the
        // handler holds the widgets weakly and does nothing once they go.
        let Some(row) = weak.upgrade() else { return };
        let (item_ref, check_ref) = (item.downgrade(), check.downgrade());
        row.connect_selected_item_notify(move |row| {
            if let (Some(item), Some(check)) = (item_ref.upgrade(), check_ref.upgrade()) {
                check.set_opacity(chosen(row, &item));
            }
        });
    });
    let weak = row.downgrade();
    listed.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(line) = item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        let text = text_of(item);
        item.set_accessible_label(&text);
        if let Some(label) = line.first_child().and_downcast::<gtk::Label>() {
            label.set_label(&text);
        }
        if let (Some(check), Some(row)) = (line.last_child(), weak.upgrade()) {
            check.set_opacity(chosen(&row, item));
        }
    });
    row.set_list_factory(Some(&listed));
}

/// Puts a search above `row`'s open list of `gtk::StringList` entries. It
/// finds the words anywhere in an entry: "clients" finds "Work › Clients".
/// `none` stands in for the list when nothing matches. `nothing_first` says
/// the first entry stands for no choice, such as "Don't Move": Enter then
/// takes it only when nothing else matches. Set the row's model first.
pub fn searchable(row: &adw::ComboRow, none: &str, nothing_first: bool) {
    row.set_enable_search(true);
    row.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
    // Without an expression, typing matches nothing.
    row.set_expression(Some(&gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    // The row builds its popup: the search, then the list in a scroller.
    let Some(popup) = super::listed_popup(row.upcast_ref()) else {
        return;
    };
    let Some(content) = popup.child().and_downcast::<gtk::Box>() else {
        return;
    };
    let Some(scroller) = content.last_child().and_downcast::<gtk::ScrolledWindow>() else {
        return;
    };
    let Some(list) = scroller.child().and_downcast::<gtk::ListView>() else {
        return;
    };
    let (Some(search), Some(model)) = (
        content.first_child().and_downcast::<gtk::SearchEntry>(),
        list.model(),
    ) else {
        return;
    };
    // The popup would follow the longest match in and out as one types.
    content.set_width_request(SEARCH_WIDTH);
    let message = gtk::Label::builder()
        .label(none)
        .wrap(true)
        .max_width_chars(28)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .visible(false)
        .build();
    content.append(&message);
    // The popup keeps its highlight on the row's choice, or on whatever
    // match is nearest to it; it goes to the first match here, as in the
    // Move menu, and back to the choice when the popup opens again. Not when
    // the search empties: closing does that before the row reads its pick.
    let (weak, matches) = (row.downgrade(), model.clone());
    popup.connect_show(move |_| {
        if let Some(row) = weak.upgrade() {
            matches.select_item(row.selected(), true);
        }
    });
    let weak = row.downgrade();
    search.connect_search_changed(move |search| {
        let Some(row) = weak.upgrade() else { return };
        let found = model.n_items();
        if found == 0 && !message.get_visible() {
            search.announce(
                &message.label(),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
        message.set_visible(found == 0);
        scroller.set_visible(found > 0);
        if !search.text().is_empty() {
            let first = row.model().and_then(|all| all.item(0));
            let pick = u32::from(nothing_first && found > 1 && model.item(0) == first);
            model.select_item(pick, true);
        }
    });
    // The row leaves Enter in its search doing nothing.
    let list = list.downgrade();
    search.connect_activate(move |search| {
        let Some(list) = list.upgrade() else { return };
        // The entry reports typing after a pause, which Enter can beat.
        search.emit_by_name::<()>("search-changed", &[]);
        if !search.text().is_empty() && list.model().is_some_and(|m| m.n_items() > 0) {
            // The position goes unread: the row takes the highlighted entry.
            list.emit_by_name::<()>("activate", &[&0u32]);
        }
    });
}

/// The text of the list entry `item` shows.
fn text_of(item: &gtk::ListItem) -> String {
    item.item()
        .and_downcast::<gtk::StringObject>()
        .map(|entry| entry.string().to_string())
        .unwrap_or_default()
}

/// 1 when `item` holds the row's chosen entry, else 0, for the check's
/// opacity, which keeps every line the same width.
fn chosen(row: &adw::ComboRow, item: &gtk::ListItem) -> f64 {
    match item.item().is_some() && row.selected_item() == item.item() {
        true => 1.0,
        false => 0.0,
    }
}

#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    pub fn run() {
        enter_takes_the_match_before_the_search_reports_typing();
    }

    fn enter_takes_the_match_before_the_search_reports_typing() {
        let row = adw::ComboRow::builder()
            .model(&gtk::StringList::new(&[
                "Don't Move",
                "Moving house",
                "Work",
                "Work › Clients",
                "Zoo",
            ]))
            .selected(4)
            .build();
        widen_value(&row);
        searchable(&row, "Nothing matches", true);
        let window = adw::Window::builder().content(&row).build();
        window.present();
        let popup = crate::ui::listed_popup(row.upcast_ref()).unwrap();
        let content = popup.child().unwrap();
        let search = content
            .first_child()
            .and_downcast::<gtk::SearchEntry>()
            .unwrap();
        let message = content.last_child().unwrap();
        // Opened each time, since closing empties the search.
        let taken = |typed: &str| {
            popup.popup();
            search.set_text(typed);
            search.emit_by_name::<()>("activate", &[]);
            row.selected()
        };

        assert_eq!(taken("work"), 2, "the first match, not the nearest");
        assert_eq!(taken("mov"), 1, "a folder before no folder");
        assert_eq!(taken("don't"), 0, "no folder when only that matches");
        assert_eq!(taken("zzz"), 0, "no match changes nothing");
        assert!(message.get_visible());
        popup.popdown();
        assert_eq!(taken(""), 0, "an empty search changes nothing");
        assert!(!message.get_visible());
        window.destroy();
    }
}
