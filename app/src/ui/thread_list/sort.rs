//! The sort button in the list header: a menu with the field to sort on
//! and the order, kept while moving between mailboxes.

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};
use mailrs_domain::translate::gettext;
use mailrs_domain::{ListSort, SortBy};

pub struct Sorting {
    pub button: gtk::MenuButton,
    by: gio::SimpleAction,
    order: gio::SimpleAction,
    /// The labels under Order, which depend on the field.
    order_items: gio::Menu,
}

/// The names of the two orders for a field: the usual one, then its
/// reverse.
fn order_names(by: SortBy) -> [String; 2] {
    match by {
        SortBy::Date | SortBy::Received => [gettext("Newest on Top"), gettext("Oldest on Top")],
        SortBy::From | SortBy::Subject => [gettext("A to Z"), gettext("Z to A")],
    }
}

fn field(by: SortBy) -> &'static str {
    match by {
        SortBy::Date => "date",
        SortBy::Received => "received",
        SortBy::From => "from",
        SortBy::Subject => "subject",
    }
}

impl Sorting {
    pub fn new() -> Self {
        let by = gio::SimpleAction::new_stateful(
            "by",
            Some(glib::VariantTy::STRING),
            &field(SortBy::Date).to_variant(),
        );
        let order = gio::SimpleAction::new_stateful(
            "order",
            Some(glib::VariantTy::STRING),
            &"first".to_variant(),
        );
        let group = gio::SimpleActionGroup::new();
        group.add_action(&by);
        group.add_action(&order);

        let fields = gio::Menu::new();
        for (name, which) in [
            (gettext("Date"), SortBy::Date),
            (gettext("Last Received"), SortBy::Received),
            (gettext("From"), SortBy::From),
            (gettext("Subject"), SortBy::Subject),
        ] {
            let item = gio::MenuItem::new(Some(&name), None);
            item.set_action_and_target_value(Some("sort.by"), Some(&field(which).to_variant()));
            fields.append_item(&item);
        }
        let order_items = gio::Menu::new();
        let menu = gio::Menu::new();
        menu.append_section(Some(&gettext("Sort By")), &fields);
        menu.append_section(Some(&gettext("Order")), &order_items);

        let button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-sort-symbolic")
            .tooltip_text(gettext("Sort Messages"))
            .menu_model(&menu)
            .build();
        button.insert_action_group("sort", Some(&group));
        super::super::name(&button, &gettext("Sort Messages"));
        super::super::name_menu_items_of(&button);
        let sorting = Self {
            button,
            by,
            order,
            order_items,
        };
        sorting.relabel(SortBy::Date);
        sorting
    }

    /// Names the two orders for `by`.
    fn relabel(&self, by: SortBy) {
        self.order_items.remove_all();
        for (name, which) in order_names(by).into_iter().zip(["first", "second"]) {
            let item = gio::MenuItem::new(Some(&name), None);
            item.set_action_and_target_value(Some("sort.order"), Some(&which.to_variant()));
            self.order_items.append_item(&item);
        }
    }

    pub fn get(&self) -> ListSort {
        let by = match self.by.state().and_then(|s| s.get::<String>()).as_deref() {
            Some("received") => SortBy::Received,
            Some("from") => SortBy::From,
            Some("subject") => SortBy::Subject,
            _ => SortBy::Date,
        };
        let second = self
            .order
            .state()
            .and_then(|s| s.get::<String>())
            .as_deref()
            == Some("second");
        ListSort {
            by,
            reversed: second,
        }
    }

    /// Shows `sort` as chosen, without calling the change handler.
    pub fn set(&self, sort: ListSort) {
        self.by.set_state(&field(sort.by).to_variant());
        self.order
            .set_state(&(if sort.reversed { "second" } else { "first" }).to_variant());
        self.relabel(sort.by);
    }

    /// Whether the open mailbox takes the order. A list a server orders
    /// ignores it, so its button is greyed out and says why.
    pub fn set_applies(&self, applies: bool) {
        self.button.set_sensitive(applies);
        let (tip, why) = match applies {
            true => (gettext("Sort Messages"), String::new()),
            false => (
                gettext("This list can't be sorted"),
                gettext("This list can't be sorted"),
            ),
        };
        self.button.set_tooltip_text(Some(&tip));
        self.button
            .update_property(&[gtk::accessible::Property::Description(&why)]);
    }

    /// Calls `changed` with the new order each time the person picks one.
    pub fn connect_changed(self: &Rc<Self>, changed: impl Fn(ListSort) + 'static) {
        let changed = Rc::new(changed);
        for action in [&self.by, &self.order] {
            let (weak, changed) = (Rc::downgrade(self), Rc::clone(&changed));
            action.connect_activate(move |action, target| {
                let (Some(sorting), Some(target)) = (weak.upgrade(), target) else {
                    return;
                };
                // A radio item shows the action's state, so the state is
                // the pick.
                action.set_state(target);
                let sort = sorting.get();
                sorting.relabel(sort.by);
                changed(sort);
            });
        }
    }
}
