//! Manage Folders: every folder on an IMAP account's server, each with a
//! check box for whether the person subscribes to it. The sidebar shows
//! the subscribed ones alone, as Thunderbird does.
//!
//! An account can hold hundreds of folders, so the list is one
//! `gtk::ListView` whose rows are made as they scroll into view, with no
//! menu of their own: per-row menus were what made the sidebar heavy.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::services::imap::FolderSubscription;

use mailrs_client::core::Core;

pub use mailrs_client::filing::subscriptions::{Check, Line, Sends, lines, opened_for, set};

/// How far each level of the tree is indented, in pixels.
const INDENT: i32 = 18;

struct Dialog {
    core: Rc<Core>,
    account: Account,
    folders: RefCell<Vec<FolderSubscription>>,
    /// The paths whose children show.
    expanded: RefCell<HashSet<String>>,
    store: gio::ListStore,
    search: gtk::SearchEntry,
    stack: gtk::Stack,
    toasts: adw::ToastOverlay,
    sends: RefCell<Sends>,
}

/// Opens Manage Folders for `account` over `parent`, and reads the
/// folders from the server.
pub fn present(core: &Rc<Core>, parent: &impl IsA<gtk::Widget>, account: Account) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search folders"))
        .hexpand(true)
        .build();
    crate::ui::name(&search, &gettext("Search folders"));
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let factory = gtk::SignalListItemFactory::new();
    let view = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(store.clone())))
        .factory(&factory)
        .css_classes(["navigation-sidebar"])
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&view)
        .build();
    let loading = adw::Spinner::new();
    let failed = adw::StatusPage::builder()
        .icon_name("dialog-warning-symbolic")
        .title(gettext("Could Not List the Folders"))
        .build();
    let empty = adw::StatusPage::builder()
        .icon_name("system-search-symbolic")
        .title(gettext("No Matching Folders"))
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&loading, Some("loading"));
    stack.add_named(&scroller, Some("list"));
    stack.add_named(&failed, Some("failed"));
    stack.add_named(&empty, Some("empty"));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.set_margin_bottom(12);
    content.append(
        &gtk::Label::builder()
            .label(gettext(
                "The sidebar shows the folders you subscribe to. Inbox and the folders mail is filed into always show.",
            ))
            .wrap(true)
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build(),
    );
    content.append(&search);
    content.append(&stack);
    let header = adw::HeaderBar::new();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&toolbar));
    let dialog = adw::Dialog::builder()
        .title(fill(
            &gettext("Folders of {account}"),
            &[("account", &account.email)],
        ))
        .content_width(420)
        .content_height(560)
        .child(&toasts)
        .build();
    let this = Rc::new(Dialog {
        core: Rc::clone(core),
        account,
        folders: Default::default(),
        expanded: Default::default(),
        store,
        search: search.clone(),
        stack,
        toasts,
        sends: Default::default(),
    });

    let weak = Rc::downgrade(&this);
    factory.connect_setup(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("list items are ListItems");
        item.set_activatable(false);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let arrow = gtk::Button::builder()
            .css_classes(["flat", "circular"])
            .valign(gtk::Align::Center)
            .build();
        let check = gtk::CheckButton::new();
        let label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        row.append(&arrow);
        row.append(&check);
        row.append(&label);
        item.set_child(Some(&row));
        {
            let (weak, item) = (weak.clone(), item.downgrade());
            arrow.connect_clicked(move |_| {
                let (Some(this), Some(item)) = (weak.upgrade(), item.upgrade()) else {
                    return;
                };
                if let Some(line) = line_of(&item).filter(|l| l.children) {
                    this.flip(&line.path, item.position());
                }
            });
        }
        let (weak, item) = (weak.clone(), item.downgrade());
        check.connect_toggled(move |check| {
            let (Some(this), Some(item)) = (weak.upgrade(), item.upgrade()) else {
                return;
            };
            let Some(line) = line_of(&item) else { return };
            // Binding sets the box to the line's state; only a change by
            // the person differs from it.
            if line.check != Check::Toggle(!check.is_active()) {
                return;
            }
            this.toggle(line.id.clone(), check.is_active());
        });
    });
    factory.connect_bind(|_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("list items are ListItems");
        let (Some(line), Some(row)) = (line_of(item), item.child()) else {
            return;
        };
        let row = row.downcast::<gtk::Box>().expect("the row is a box");
        let arrow = row
            .first_child()
            .and_downcast::<gtk::Button>()
            .expect("the row starts with its arrow");
        let check = arrow
            .next_sibling()
            .and_downcast::<gtk::CheckButton>()
            .expect("the arrow is followed by the check box");
        let label = row
            .last_child()
            .and_downcast::<gtk::Label>()
            .expect("the row ends with its label");
        row.set_margin_start(line.depth as i32 * INDENT);
        label.set_label(&line.label);
        // Grayed, as Thunderbird draws a folder that holds no mail. Rows
        // are reused as the list scrolls, so the class comes off too.
        match line.check {
            Check::None => label.add_css_class("dim-label"),
            _ => label.remove_css_class("dim-label"),
        }
        // A folder with nothing under it keeps the arrow's room, so the
        // names line up, but there is nothing to open.
        arrow.set_opacity(if line.children { 1.0 } else { 0.0 });
        arrow.set_can_focus(line.children);
        arrow.set_can_target(line.children);
        arrow.set_icon_name(if line.expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        if line.children {
            let said = match line.expanded {
                true => gettext("Hide the folders in {folder}"),
                false => gettext("Show the folders in {folder}"),
            };
            crate::ui::name(&arrow, &fill(&said, &[("folder", &line.path)]));
            arrow.update_state(&[gtk::accessible::State::Expanded(Some(line.expanded))]);
        }
        let (active, sensitive, visible) = match line.check {
            Check::Toggle(on) => (on, true, true),
            Check::AlwaysShown => (true, false, true),
            Check::None => (false, false, false),
        };
        check.set_active(active);
        check.set_sensitive(sensitive);
        // A parent that holds no mail keeps the box's room, so the names
        // under it line up, but there is nothing to tick.
        check.set_opacity(if visible { 1.0 } else { 0.0 });
        check.set_can_focus(visible);
        let name = match line.check {
            Check::AlwaysShown => fill(
                &gettext("{folder}, always shown"),
                &[("folder", &line.path)],
            ),
            _ => line.path.clone(),
        };
        crate::ui::name(&check, &name);
    });

    let weak = Rc::downgrade(&this);
    search.connect_search_changed(move |_| {
        if let Some(this) = weak.upgrade() {
            this.show();
        }
    });
    // The dialog owns the state behind its boxes until it closes.
    let keep = std::cell::RefCell::new(Some(Rc::clone(&this)));
    dialog.connect_closed(move |_| {
        keep.borrow_mut().take();
    });
    dialog.present(Some(parent));
    this.load(failed);
}

fn line_of(item: &gtk::ListItem) -> Option<Line> {
    let object = item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let line = object.borrow::<Line>().clone();
    Some(line)
}

impl Dialog {
    fn load(self: &Rc<Self>, failed: adw::StatusPage) {
        self.stack.set_visible_child_name("loading");
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let id = this.account.id;
            let Some(sync) = this.core.account(id) else {
                failed.set_description(Some(&gettext("This account is not syncing yet")));
                return this.stack.set_visible_child_name("failed");
            };
            match this
                .core
                .call_for(id, async move { sync.folder_subscriptions().await })
                .await
            {
                Ok(folders) => {
                    *this.expanded.borrow_mut() = opened_for(&folders);
                    *this.folders.borrow_mut() = folders;
                    this.show();
                }
                Err(err) => {
                    failed.set_description(Some(&glib::markup_escape_text(&err.to_string())));
                    this.stack.set_visible_child_name("failed");
                }
            }
        });
    }

    /// Fills the list from the folders and the search.
    fn show(&self) {
        let lines = self.lines();
        let items: Vec<glib::BoxedAnyObject> =
            lines.into_iter().map(glib::BoxedAnyObject::new).collect();
        self.store.splice(0, self.store.n_items(), &items);
        self.stack
            .set_visible_child_name(match self.store.n_items() {
                0 => "empty",
                _ => "list",
            });
    }

    fn lines(&self) -> Vec<Line> {
        lines(
            &self.folders.borrow(),
            &self.search.text(),
            &self.expanded.borrow(),
        )
    }

    /// Opens or closes the folder at `path`, on the row at `position`.
    /// Only the rows under it change, so the rest keep their place and the
    /// focus stays on the arrow.
    fn flip(&self, path: &str, position: u32) {
        {
            let mut expanded = self.expanded.borrow_mut();
            if !expanded.remove(path) {
                expanded.insert(path.to_string());
            }
        }
        let depth_at = |position: u32| {
            self.store
                .item(position)
                .and_downcast::<glib::BoxedAnyObject>()
                .map(|object| object.borrow::<Line>().depth)
        };
        let Some(depth) = depth_at(position) else {
            return self.show();
        };
        let mut shown_under = 0;
        while depth_at(position + 1 + shown_under).is_some_and(|d| d > depth) {
            shown_under += 1;
        }
        let fresh = self.lines();
        let Some(at) = fresh.iter().position(|l| l.path == path) else {
            return self.show();
        };
        let under: Vec<glib::BoxedAnyObject> = fresh[at + 1..]
            .iter()
            .take_while(|l| l.depth > depth)
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        let row = glib::BoxedAnyObject::new(fresh[at].clone());
        self.store
            .splice(position, 1 + shown_under, &[&[row], &under[..]].concat());
    }

    /// Sends the change to the server. The box shows it at once; a
    /// refusal puts it back and says why.
    fn toggle(self: &Rc<Self>, id: String, on: bool) {
        set(&mut self.folders.borrow_mut(), &id, on);
        self.refresh_line(&id);
        let now = self.sends.borrow_mut().want(&id, on);
        if let Some(on) = now {
            self.send(id, on);
        }
    }

    /// Sends one change, then the next one made meanwhile, if any; see
    /// [`Sends`]. Once the folder settles, its box shows what the server
    /// has, which after a refusal is the old value.
    fn send(self: &Rc<Self>, id: String, on: bool) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let done = match this.core.account(this.account.id) {
                Some(sync) => {
                    let asked = id.clone();
                    this.core
                        .call_for(this.account.id, async move {
                            sync.set_folder_subscribed(&asked, on).await
                        })
                        .await
                }
                None => Err(anyhow::anyhow!(gettext("This account is not syncing yet"))),
            };
            let server = match done {
                Ok(()) => on,
                Err(err) => {
                    let said = fill(
                        &gettext("Could not change the subscription: {reason}"),
                        &[("reason", &err.to_string())],
                    );
                    this.toasts.add_toast(crate::ui::toast(&said));
                    !on
                }
            };
            let next = this.sends.borrow_mut().done(&id, server);
            match next {
                Some(next) => this.send(id, next),
                None => {
                    set(&mut this.folders.borrow_mut(), &id, server);
                    this.refresh_line(&id);
                }
            }
        });
    }

    /// Puts the folder's line in the list again, so its row binds anew.
    fn refresh_line(&self, id: &str) {
        let fresh = self.lines();
        let Some(line) = fresh.into_iter().find(|l| l.id == id) else {
            return;
        };
        for position in 0..self.store.n_items() {
            let Some(object) = self
                .store
                .item(position)
                .and_downcast::<glib::BoxedAnyObject>()
            else {
                continue;
            };
            if object.borrow::<Line>().id == id {
                self.store
                    .splice(position, 1, &[glib::BoxedAnyObject::new(line)]);
                return;
            }
        }
    }
}
