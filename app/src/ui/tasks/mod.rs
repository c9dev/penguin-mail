//! Tasks, the third place of the main window: lists in the sidebar, the
//! tasks of one list or day beside it, and one task beside that. Tasks stay
//! on this computer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::{Local, NaiveDate};
use gtk::{gio, glib};
use mailrs_client::tasks::change::{self, Said};
use mailrs_client::tasks::keys;
use mailrs_client::tasks::page::{self, Filter, Page, Row, hue_of};
use mailrs_client::tasks::KEEP_DONE_DAYS;
use mailrs_client::tasks::words;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::tasks::{self as store, Task};

use super::contacts::parts;
use crate::app::App;
use crate::ui::undo_lane::Lane;

#[cfg(test)]
pub(crate) mod checks;
mod layout;
mod make;
mod menus;
mod pane;
mod rows;
mod side;

/// What the window lends the page.
pub struct Hooks {
    /// Opens a conversation in the Mail space, and replies to it when asked.
    pub open_thread: Box<dyn Fn(AccountId, String, bool)>,
    /// Tells the window how many tasks are due today or before, for the
    /// badge on the switch.
    pub due_changed: Box<dyn Fn(i64)>,
    /// Tells the window a task changed, so the reading pane and the calendar
    /// read again.
    pub changed: Box<dyn Fn()>,
}

/// How long a ticked row stays before it fades.
const LINGER_MS: u32 = 450;
/// How long the fade and the closing up take.
const CLOSE_MS: u32 = 200;

/// What one Undo does.
pub(super) type UndoRun = Box<dyn FnOnce(&Rc<Tasks>)>;

pub(super) struct State {
    /// What the page shows, as the Mac's page holds it too.
    pub page: Page,
    /// The row under the pointer.
    hover: Option<i64>,
    /// The fade each leaving row is on, so an Undo can cancel its timers.
    fade: HashMap<i64, u64>,
    fades: u64,
    pub undo: Option<UndoRun>,
    pub generation: u64,
    pub loaded: bool,
    /// The rows the list model holds now.
    rows: Vec<Row>,
    /// The widgets of the rows on screen, by task id.
    pub shown: HashMap<i64, glib::WeakRef<gtk::Widget>>,
}

pub struct Tasks {
    pub(super) app: Weak<App>,
    pub(super) hooks: Hooks,
    /// The list, the pane and the Undo lane under them.
    pub page: gtk::Widget,
    /// The task views and the lists, for the window's sidebar.
    pub sidebar: gtk::Widget,
    pub(super) side_box: gtk::Box,
    pub(super) head_title: gtk::Label,
    pub(super) head_sub: gtk::Label,
    pub(super) search_button: gtk::Button,
    pub(super) more_button: gtk::MenuButton,
    pub(super) entry: gtk::Entry,
    pub(super) entry_frame: gtk::Box,
    pub(super) add_button: gtk::Button,
    pub(super) chips: gtk::Box,
    pub(super) search: gtk::SearchEntry,
    pub(super) search_frame: gtk::Box,
    pub(super) list_stack: gtk::Stack,
    pub(super) status_title: gtk::Label,
    pub(super) status_body: gtk::Label,
    pub(super) status_button: gtk::Button,
    pub(super) store: gio::ListStore,
    pub(super) view: gtk::ListView,
    pub(super) main: gtk::Box,
    pane: pane::Pane,
    pub(super) lane: Lane,
    pub(super) narrow: Cell<bool>,
    pub(super) state: RefCell<State>,
    /// Shows the window's sidebar when it is folded away.
    pub sidebar_button: gtk::ToggleButton,
    controls: gtk::WindowControls,
}

fn item_row(item: &glib::Object) -> Option<Row> {
    item.downcast_ref::<glib::BoxedAnyObject>()
        .map(|o| o.borrow::<Row>().clone())
}

pub(super) fn now_millis() -> EpochMillis {
    Local::now().timestamp_millis()
}

impl Tasks {
    pub fn new(app: &Rc<App>, hooks: Hooks) -> Rc<Self> {
        Self::build(Rc::downgrade(app), hooks)
    }

    /// The page with no window around it. A page built with a dangling `app`
    /// reads and writes nothing, which the layout check relies on.
    pub(super) fn build(app: Weak<App>, hooks: Hooks) -> Rc<Self> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let view = gtk::ListView::builder()
            .model(&gtk::NoSelection::new(Some(store.clone())))
            .factory(&factory)
            .single_click_activate(true)
            .tab_behavior(gtk::ListTabBehavior::Item)
            .css_classes(["tk-rows"])
            .build();
        super::name(&view, &gettext("Tasks"));

        let head_title = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["tk-title"])
            .build();
        head_title.set_accessible_role(gtk::AccessibleRole::Heading);
        let head_sub = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["tk-sub"])
            .build();
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Start)
            .build();
        titles.append(&head_title);
        titles.append(&head_sub);
        let search_button = gtk::Button::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text(gettext("Search tasks"))
            .valign(gtk::Align::Start)
            .css_classes(["cts-iconbtn", "tk-headbtn"])
            .build();
        super::name(&search_button, &gettext("Search tasks"));
        let more_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("More"))
            .valign(gtk::Align::Start)
            .css_classes(["cts-iconbtn", "tk-headbtn", "flat"])
            .build();
        super::name(&more_button, &gettext("More"));
        let sidebar_button = gtk::ToggleButton::builder()
            .child(&gtk::Image::from_icon_name("sidebar-show-symbolic"))
            .tooltip_text(gettext("Show Lists"))
            .valign(gtk::Align::Start)
            .css_classes(["cts-iconbtn", "tk-headbtn", "tk-sidebtn"])
            .visible(false)
            .build();
        super::name(&sidebar_button, &gettext("Show Lists"));
        let controls = parts::window_controls();
        let head = gtk::Box::builder().css_classes(["tk-head"]).build();
        head.append(&sidebar_button);
        head.append(&titles);
        head.append(&search_button);
        head.append(&more_button);
        head.append(&controls);

        // The entry: a frame with the plus, the text and Add, and the
        // chips for what was read under the text.
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(gettext(
                "Add a task, such as “Call the bank Friday 10:00 #work”",
            ))
            .css_classes(["tk-entry"])
            .build();
        super::name(&entry, &gettext("Add a task"));
        let add_button = gtk::Button::builder()
            .label(gettext("Add"))
            .valign(gtk::Align::Center)
            .css_classes(["cts-btn", "yes", "tk-add"])
            .visible(false)
            .build();
        let line = gtk::Box::builder().css_classes(["tk-entryline"]).build();
        line.append(&parts::icon("plus"));
        line.append(&entry);
        line.append(&add_button);
        let chips = gtk::Box::builder()
            .spacing(6)
            .css_classes(["tk-chips"])
            .visible(false)
            .build();
        chips.update_property(&[gtk::accessible::Property::Label(&gettext("What was read"))]);
        let entry_frame = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-add-frame"])
            .build();
        entry_frame.append(&line);
        entry_frame.append(&chips);

        let search = gtk::SearchEntry::builder()
            .hexpand(true)
            .placeholder_text(gettext("Search tasks and people"))
            .css_classes(["tk-search"])
            .search_delay(120)
            .build();
        super::name(&search, &gettext("Search tasks"));
        let search_frame = gtk::Box::builder()
            .css_classes(["tk-add-frame", "tk-search-frame"])
            .visible(false)
            .build();
        search_frame.append(&search);

        let status_title = gtk::Label::builder()
            .css_classes(["tk-status-title"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let status_body = gtk::Label::builder()
            .css_classes(["tk-status-body"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .max_width_chars(38)
            .build();
        let status_button = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .css_classes(["cts-btn", "tk-status-button"])
            .visible(false)
            .build();
        let status = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .css_classes(["tk-status"])
            .build();
        status.append(
            &gtk::Image::builder()
                .icon_name("penguin-mail-task-symbolic")
                .pixel_size(44)
                .css_classes(["tk-status-icon"])
                .build(),
        );
        status.append(&status_title);
        status.append(&status_body);
        status.append(&status_button);
        let list_stack = gtk::Stack::builder().vexpand(true).build();
        list_stack.add_named(
            &gtk::ScrolledWindow::builder()
                .child(&view)
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
            Some("rows"),
        );
        list_stack.add_named(&status, Some("status"));

        let main = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .css_classes(["tk-list"])
            .build();
        main.append(&parts::draggable(&head));
        main.append(&entry_frame);
        main.append(&search_frame);
        main.append(&list_stack);

        let pane = pane::Pane::new();
        let split = gtk::Box::builder().css_classes(["tk-split"]).build();
        split.append(&main);
        split.append(&pane.root);
        let bin = adw::BreakpointBin::builder()
            .width_request(280)
            .height_request(200)
            .child(&split)
            .vexpand(true)
            .build();
        let lane = Lane::new();
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-page"])
            .build();
        page.append(&bin);
        page.append(&lane.revealer);

        let side_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-side"])
            .build();
        let sidebar = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&side_box)
            .build();

        let today = Local::now().date_naive();
        let this = Rc::new(Self {
            app,
            hooks,
            page: page.upcast(),
            sidebar: sidebar.upcast(),
            side_box,
            head_title,
            head_sub,
            search_button,
            more_button,
            entry,
            entry_frame,
            add_button,
            chips,
            search,
            search_frame,
            list_stack,
            status_title,
            status_body,
            status_button,
            store,
            view,
            main,
            pane,
            lane,
            narrow: Cell::new(false),
            state: RefCell::new(State {
                page: Page::new(today),
                hover: None,
                fade: HashMap::new(),
                fades: 0,
                undo: None,
                generation: 0,
                loaded: false,
                rows: Vec::new(),
                shown: HashMap::new(),
            }),
            sidebar_button,
            controls,
        });
        this.wire(&factory, &bin);
        this.draw_head();
        this.install_actions(&this.page);
        this.refresh_badge();
        // The window, which draws the task marks and strips, is not built yet.
        let weak = Rc::downgrade(&this);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                (this.hooks.changed)();
            }
        });
        this
    }

    /// Connects the page's controls, keys and clocks.
    fn wire(self: &Rc<Self>, factory: &gtk::SignalListItemFactory, bin: &adw::BreakpointBin) {
        self.wire_rows(factory);
        self.wire_pane();
        // The pane shares the page below 700 px: it takes the whole page
        // then, with a Back button. Between 700 and 832 px it narrows to 330.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            700.0,
            adw::LengthUnit::Px,
        ));
        let weak = Rc::downgrade(self);
        narrow.connect_apply(move |_| {
            if let Some(this) = weak.upgrade() {
                this.narrow.set(true);
                this.draw_head();
                this.arrange();
            }
        });
        let weak = Rc::downgrade(self);
        narrow.connect_unapply(move |_| {
            if let Some(this) = weak.upgrade() {
                this.narrow.set(false);
                this.draw_head();
                this.arrange();
            }
        });
        bin.add_breakpoint(narrow);
        let middle = adw::Breakpoint::new(adw::BreakpointCondition::new_and(
            adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MinWidth,
                701.0,
                adw::LengthUnit::Px,
            ),
            adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                832.0,
                adw::LengthUnit::Px,
            ),
        ));
        let root = self.pane.root.clone();
        middle.connect_apply(move |_| root.add_css_class("tk-pane-mid"));
        let root = self.pane.root.clone();
        middle.connect_unapply(move |_| root.remove_css_class("tk-pane-mid"));
        bin.add_breakpoint(middle);

        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.entry_changed();
            }
        });
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.add_from_entry();
            }
        });
        let weak = Rc::downgrade(self);
        self.add_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.add_from_entry();
            }
        });
        let weak = Rc::downgrade(self);
        self.search_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.open_search();
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |entry| {
            // The entry also answers when the search is set empty by a view change.
            if let Some(this) = weak.upgrade()
                && this.state.borrow().page.query.is_some()
            {
                this.state.borrow_mut().page.query = Some(entry.text().trim().to_string());
                this.rebuild();
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_stop_search(move |_| {
            if let Some(this) = weak.upgrade() {
                this.close_search();
            }
        });
        let weak = Rc::downgrade(self);
        self.lane.undo.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.undo();
            }
        });
        let weak = Rc::downgrade(self);
        self.status_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_filter(Filter::Upcoming);
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            match weak.upgrade().is_some_and(|this| this.key(key, modifiers)) {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        self.page.add_controller(keys);

        self.arrange();
    }

    /// Lays the list and the pane out for the width: side by side, or one
    /// at a time below 700 px.
    pub(super) fn arrange(&self) {
        let open = self.state.borrow().page.open.is_some();
        self.pane.root.set_visible(open);
        self.main.set_visible(!(open && self.narrow.get()));
        self.pane.root.set_hexpand(self.narrow.get());
        self.pane.back.set_visible(self.narrow.get());
        self.pane.close.set_visible(!self.narrow.get());
        // The window's own buttons sit in the right-most header.
        let in_pane = open && !self.narrow.get();
        self.controls
            .set_visible(!in_pane || !self.pane.root.is_visible());
        self.pane
            .controls
            .set_visible(in_pane || (open && self.narrow.get()));
    }

    /// Whether `key` was used by the page.
    fn key(self: &Rc<Self>, key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> bool {
        use gtk::gdk::{Key, ModifierType};
        let focus = self.page.root().and_then(|r| r.focus());
        let typing = !crate::ui::letters_free(self.page.root());
        let plain = !modifiers.intersects(
            ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::META_MASK,
        );
        let characters = key.to_unicode().map(String::from).unwrap_or_default();
        let press = keys::Press {
            characters: &characters,
            command: modifiers.contains(ModifierType::CONTROL_MASK),
            option: modifiers.contains(ModifierType::ALT_MASK),
            control: modifiers.contains(ModifierType::META_MASK),
        };
        match keys::key(&press, typing) {
            Some(keys::Key::Search) => {
                self.open_search();
                return true;
            }
            Some(keys::Key::Entry) => {
                self.focus_entry();
                return true;
            }
            None => {}
        }
        match key {
            Key::Escape => self.escape(),
            // On a button inside the row, Space presses the button.
            Key::space if plain && !typing && !focus.is_some_and(|w| w.is::<gtk::Button>()) => {
                self.focused_task().map(|id| self.tick(id)).is_some()
            }
            Key::Delete | Key::KP_Delete if plain && !typing => {
                self.focused_task().map(|id| self.delete_task(id)).is_some()
            }
            _ => false,
        }
    }

    /// Escape closes the search, then the pane, back to the row it came from.
    fn escape(self: &Rc<Self>) -> bool {
        let typing_entry = self.entry.has_focus() || self.entry.focus_child().is_some();
        if typing_entry && !self.entry.text().is_empty() {
            self.entry.set_text("");
            return true;
        }
        if self.state.borrow().page.query.is_some() {
            self.close_search();
            return true;
        }
        let open = self.state.borrow().page.open;
        match open {
            Some(id) => {
                self.close_pane(Some(id));
                true
            }
            None => false,
        }
    }

    /// The task of the row that has the keyboard focus.
    fn focused_task(&self) -> Option<i64> {
        let state = self.state.borrow();
        state.shown.iter().find_map(|(id, weak)| {
            let holder = weak.upgrade()?;
            let item = holder.parent()?;
            (item.has_focus() || item.focus_child().is_some()).then_some(*id)
        })
    }

    pub fn focus_entry(self: &Rc<Self>) {
        self.close_pane(None);
        if self.state.borrow().page.filter != Filter::Done && self.entry_frame.is_visible() {
            self.entry.grab_focus();
        }
    }

    pub fn focus_search(self: &Rc<Self>) {
        self.open_search();
    }

    fn open_search(self: &Rc<Self>) {
        self.state.borrow_mut().page.query = Some(String::new());
        self.entry_frame.set_visible(false);
        self.search_frame.set_visible(true);
        self.search.grab_focus();
        self.rebuild();
    }

    fn close_search(self: &Rc<Self>) {
        self.state.borrow_mut().page.query = None;
        self.search.set_text("");
        self.search_frame.set_visible(false);
        self.entry_frame
            .set_visible(self.state.borrow().page.filter != Filter::Done);
        self.rebuild();
    }

    // Reading

    /// Reads the store again and redraws.
    pub fn reload(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (generation, first) = {
            let mut state = self.state.borrow_mut();
            state.generation += 1;
            (state.generation, !state.loaded)
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if first {
                let before = now_millis() - KEEP_DONE_DAYS * 24 * 60 * 60 * 1000;
                if let Err(err) = app.core.write(move |c| store::prune_done(c, before)).await {
                    tracing::warn!(%err, "could not clear old done tasks");
                }
            }
            let loaded = app
                .core
                .read(|c| Ok((store::lists(c)?, store::tasks(c)?)))
                .await;
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().generation != generation {
                return;
            }
            match loaded {
                Ok((lists, tasks)) => {
                    let mut state = this.state.borrow_mut();
                    state.page.lists = lists;
                    state.page.tasks = tasks;
                    state.page.today = Local::now().date_naive();
                    state.loaded = true;
                    drop(state);
                    this.after_load();
                }
                Err(err) => this.tell(
                    &fill(
                        &gettext("Could not load tasks: {reason}"),
                        &[("reason", &err.to_string())],
                    ),
                    None,
                ),
            }
        });
    }

    /// Redraws everything the state shows.
    pub(super) fn after_load(self: &Rc<Self>) {
        self.state.borrow_mut().page.settle();
        self.draw_side();
        self.draw_head();
        self.rebuild();
        self.sync_pane();
        (self.hooks.due_changed)(self.due_count());
        (self.hooks.changed)();
        self.read_free_time();
    }

    /// Fills the page as a load would, for the layout check.
    #[cfg(test)]
    pub(super) fn fill_for_check(self: &Rc<Self>, lists: Vec<store::List>, tasks: Vec<Task>) {
        {
            let mut state = self.state.borrow_mut();
            state.page.lists = lists;
            state.page.tasks = tasks;
            state.page.today = Local::now().date_naive();
            state.loaded = true;
        }
        self.after_load();
    }

    /// Called when the timer wakes, which it does at midnight: Today, the
    /// badge, the strips and the calendar move on without a restart.
    pub fn day_may_have_turned(self: &Rc<Self>) {
        let today = Local::now().date_naive();
        let turned = std::mem::replace(&mut self.state.borrow_mut().page.today, today) != today;
        if turned {
            if self.state.borrow().loaded {
                self.after_load();
            }
            (self.hooks.changed)();
        }
        self.refresh_badge();
    }

    /// Reads how many tasks are due from the store and tells the window,
    /// whether or not the page was ever opened.
    pub fn refresh_badge(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !app.settings_with(|s| s.tasks_enabled) {
            (self.hooks.due_changed)(0);
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let today = Local::now().date_naive();
            if let Ok(count) = app.core.read(move |c| store::due_count(c, today)).await
                && let Some(this) = weak.upgrade()
            {
                (this.hooks.due_changed)(count);
            }
        });
    }

    /// Shows one task: the page opens on All Tasks with its pane beside it.
    pub fn show_task(self: &Rc<Self>, id: i64) {
        self.reload_then(move |this| {
            this.show_filter(Filter::All);
            this.after_load();
            this.open_task(id);
        });
    }

    pub fn due_count(&self) -> i64 {
        self.state.borrow().page.due_count()
    }

    /// Reads today's events for the longest gap, which Today's header names.
    fn read_free_time(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let today = self.state.borrow().page.today;
        let hours = app.settings_with(|s| s.working_hours);
        let ids: Vec<AccountId> = app.accounts().iter().map(|a| a.id).collect();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let text = page::free_time(&app.core, ids, hours, today).await;
            let Some(this) = weak.upgrade() else { return };
            if this.state.borrow().page.free != text {
                this.state.borrow_mut().page.free = text;
                this.draw_head();
            }
        });
    }

    // The header

    pub(super) fn draw_head(self: &Rc<Self>) {
        let (title, sub, entry) = {
            let state = self.state.borrow();
            (
                state.page.title(),
                state.page.sub(state.rows.len(), self.narrow.get()),
                state.page.takes_entry(),
            )
        };
        self.head_title.set_label(&title);
        self.head_sub.set_label(&sub);
        self.head_sub.set_visible(!sub.is_empty());
        self.entry_frame.set_visible(entry);
        self.more_button.set_menu_model(Some(&self.more_menu()));
    }

    /// The header's menu: the open list's own choices, and New List.
    fn more_menu(&self) -> gio::Menu {
        let menu = gio::Menu::new();
        let filter = self.state.borrow().page.filter;
        if let Filter::List(_) = filter {
            let list = gio::Menu::new();
            list.append(Some(&gettext("Rename List")), Some("tasks.rename"));
            list.append(Some(&gettext("Change Color")), Some("tasks.color"));
            list.append(Some(&gettext("Delete List")), Some("tasks.delete-list"));
            menu.append_section(None, &list);
        }
        let new = gio::Menu::new();
        new.append(Some(&gettext("New List")), Some("tasks.new-list"));
        menu.append_section(None, &new);
        menu
    }

    // Undo

    /// Draws the Undo lane with `words`, and runs `undo` if Undo is pressed
    /// before the lane goes.
    pub(super) fn tell(self: &Rc<Self>, words: &str, undo: Option<UndoRun>) {
        let undoable = undo.is_some();
        self.state.borrow_mut().undo = undo;
        let weak = Rc::downgrade(self);
        self.lane.say(words, undoable, move || {
            if let Some(this) = weak.upgrade() {
                this.state.borrow_mut().undo = None;
            }
        });
    }

    fn undo(self: &Rc<Self>) {
        let run = self.state.borrow_mut().undo.take();
        self.lane.hide();
        if let Some(run) = run {
            run(self);
        }
    }

    /// Runs `change` on the store's writer, then `then` on this thread with
    /// what it returned. A failure goes to the lane.
    pub(super) fn run<T: Send + 'static>(
        self: &Rc<Self>,
        change: impl FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let done = app.core.write(change).await;
            let Some(this) = weak.upgrade() else { return };
            match done {
                Ok(value) => {
                    then(&this, value);
                    // The reading pane, the list's marks and the calendar
                    // follow every change, not only a reload.
                    (this.hooks.changed)();
                }
                Err(err) => {
                    this.tell(
                        &fill(
                            &gettext("Could not save the task: {reason}"),
                            &[("reason", &err.to_string())],
                        ),
                        None,
                    );
                    this.reload();
                }
            }
        });
    }

    // Making and changing tasks

    pub(super) fn current_list(&self) -> Option<i64> {
        match self.state.borrow().page.filter {
            Filter::List(id) => Some(id),
            _ => None,
        }
    }

    fn entry_changed(self: &Rc<Self>) {
        let text = self.entry.text();
        let has = !text.trim().is_empty();
        self.add_button.set_visible(has);
        self.chips.set_visible(has);
        if has {
            self.draw_chips();
        }
        self.entry_frame.set_css_classes(if has {
            &["tk-add-frame", "reading"]
        } else {
            &["tk-add-frame"]
        });
    }

    /// What the entry would make now.
    fn draft(&self) -> page::Draft {
        self.state.borrow().page.draft(self.entry.text().as_str())
    }

    fn draw_chips(&self) {
        while let Some(child) = self.chips.first_child() {
            self.chips.remove(&child);
        }
        let draft = self.draft();
        let today = self.state.borrow().page.today;
        let chip = |icon: Option<&str>, hue: Option<usize>, text: &str| {
            let chip = gtk::Box::builder()
                .spacing(6)
                .css_classes(["tk-chip"])
                .build();
            if let Some(icon) = icon {
                chip.append(&gtk::Image::from_icon_name(icon));
            }
            if let Some(hue) = hue {
                chip.append(
                    &gtk::Box::builder()
                        .valign(gtk::Align::Center)
                        .css_classes(["tk-dot", &format!("tk-hue-{hue}")])
                        .build(),
                );
            }
            chip.append(&gtk::Label::new(Some(text)));
            chip
        };
        self.chips.append(&chip(
            Some("penguin-mail-calendar-symbolic"),
            None,
            &words::due_words(draft.due, today),
        ));
        if let Some(at) = draft.remind {
            self.chips.append(&chip(
                Some("alarm-symbolic"),
                None,
                &mailrs_client::clock_format::time_text(at),
            ));
        }
        let state = self.state.borrow();
        if let Some(list) = draft.list.and_then(|id| state.page.list(id)) {
            self.chips
                .append(&chip(None, Some(hue_of(&list.color)), &list.name));
        }
    }

    /// Makes the task the entry holds, then clears the entry.
    fn add_from_entry(self: &Rc<Self>) {
        let Some(task) = self.draft().task(now_millis()) else {
            return;
        };
        self.entry.set_text("");
        self.make_task(task);
    }

    /// Saves a new task, in the first list when there is none, and offers Undo.
    pub(super) fn make_task(self: &Rc<Self>, task: Task) {
        self.run(
            move |c| change::make(c, task),
            |this, said| {
                this.reload();
                this.tell_said(said);
            },
        );
    }

    /// Draws the lane for a change, with the Undo it came with.
    pub(super) fn tell_said(self: &Rc<Self>, said: Said) {
        let Said { words, undo } = said;
        let undo = (!undo.is_empty()).then(|| {
            Box::new(move |this: &Rc<Self>| {
                this.run(
                    move |c| change::take_back(c, undo),
                    |this, ()| {
                        this.reload();
                        this.sync_pane_force();
                    },
                )
            }) as UndoRun
        });
        self.tell(&words, undo);
    }

    /// Saves `task` after a change, and offers Undo with `words` that put `before` back.
    pub(super) fn change_task(self: &Rc<Self>, before: Task, after: Task, words: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            if let Some(slot) = state.page.tasks.iter_mut().find(|t| t.id == after.id) {
                *slot = after.clone();
            }
        }
        self.run(
            move |c| change::edit(c, &before, &after),
            move |this, undo| {
                this.reload();
                if let Some(words) = words {
                    this.tell_said(Said {
                        words,
                        undo: vec![undo],
                    });
                }
            },
        );
    }

    pub(super) fn task(&self, id: i64) -> Option<Task> {
        self.state.borrow().page.task(id).cloned()
    }

    /// Ticks a task, or opens it again. The circle fills at once and the row
    /// leaves after a moment; a repeating task makes its next copy.
    pub(super) fn tick(self: &Rc<Self>, id: i64) {
        let Some(task) = self.task(id) else { return };
        if task.is_done() {
            return self.untick_done(task);
        }
        // A tick already on its way is not sent twice.
        if self.state.borrow().page.leaving.contains(&id) {
            return;
        }
        let (today, now) = (self.state.borrow().page.today, now_millis());
        {
            let mut state = self.state.borrow_mut();
            state.page.leaving.insert(id);
            if let Some(slot) = state.page.tasks.iter_mut().find(|t| t.id == id) {
                slot.done_at = Some(now);
            }
        }
        self.mark_row(id);
        let token = self.leave_later(id);
        self.run(
            move |c| change::tick(c, id, today, now),
            move |this, ticked| {
                let Some((next, said)) = ticked else { return };
                let undo = said.undo;
                this.tell(
                    &said.words,
                    Some(Box::new(move |this| {
                        // The fade and the closing up stop; the row comes back whole.
                        {
                            let mut state = this.state.borrow_mut();
                            state.page.leaving.remove(&id);
                            state.fade.remove(&id);
                            if let Some(slot) = state.page.tasks.iter_mut().find(|t| t.id == id) {
                                slot.done_at = None;
                            }
                        }
                        this.mark_row(id);
                        this.run(
                            move |c| change::take_back(c, undo),
                            |this, ()| this.reload(),
                        );
                    })),
                );
                let _ = token;
                // The next copy shows once the ticked row has gone.
                if next.is_some() {
                    this.reload();
                }
                (this.hooks.due_changed)(this.due_count());
            },
        );
    }

    /// Opens a done task again, from the Done list or the pane.
    fn untick_done(self: &Rc<Self>, task: Task) {
        let id = task.id;
        self.run(
            move |c| store::untick(c, id, None),
            move |this, ()| this.reload(),
        );
    }

    /// Fades the ticked row after [`LINGER_MS`], closes the rows below it up
    /// over [`CLOSE_MS`], then drops it from the model. With animations off
    /// the row goes at once.
    fn leave_later(self: &Rc<Self>, id: i64) -> u64 {
        let animated = gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations());
        let token = {
            let mut state = self.state.borrow_mut();
            state.fades += 1;
            let token = state.fades;
            state.fade.insert(id, token);
            token
        };
        let weak = Rc::downgrade(self);
        let go = move || {
            let Some(this) = weak.upgrade() else { return };
            // An Undo took the id out: nothing fades or shrinks any more.
            if this.state.borrow().fade.get(&id) != Some(&token) {
                return;
            }
            let holder = this.state.borrow().shown.get(&id).and_then(|w| w.upgrade());
            let finish = {
                let weak = Rc::downgrade(&this);
                move || {
                    if let Some(this) = weak.upgrade() {
                        if this.state.borrow().fade.get(&id) != Some(&token) {
                            return;
                        }
                        {
                            let mut state = this.state.borrow_mut();
                            state.page.leaving.remove(&id);
                            state.fade.remove(&id);
                        }
                        this.rebuild();
                        this.draw_side();
                        this.draw_head();
                    }
                }
            };
            match (animated, holder) {
                (true, Some(holder)) => {
                    holder.add_css_class("leaving");
                    rows::close_up(&holder);
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(u64::from(CLOSE_MS) + 20),
                        finish,
                    );
                }
                _ => finish(),
            }
        };
        if animated {
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(u64::from(LINGER_MS)),
                go,
            );
        } else {
            go();
        }
        token
    }

    /// Moves a task to `due`, with Undo.
    pub(super) fn move_to(self: &Rc<Self>, id: i64, due: Option<NaiveDate>) {
        let Some(task) = self.task(id) else { return };
        let today = self.state.borrow().page.today;
        // The pane draws the new day before the store has answered.
        if let Some(slot) = self
            .state
            .borrow_mut()
            .page
            .tasks
            .iter_mut()
            .find(|t| t.id == id)
        {
            slot.due = due;
        }
        self.run(
            move |c| change::move_to(c, &task, due, today),
            |this, said| {
                this.reload();
                this.tell_said(said);
            },
        );
    }

    /// Moves every overdue task in view to today.
    pub(super) fn overdue_to_today(self: &Rc<Self>) {
        let (late, today) = {
            let state = self.state.borrow();
            (state.page.overdue(), state.page.today)
        };
        if late.is_empty() {
            return;
        }
        self.run(
            move |c| change::all_to_today(c, &late, today),
            |this, said| {
                this.reload();
                this.tell_said(said);
            },
        );
    }

    pub(super) fn delete_task(self: &Rc<Self>, id: i64) {
        let Some(task) = self.task(id) else { return };
        if self.state.borrow().page.open == Some(id) {
            self.close_pane(None);
        }
        self.run(
            move |c| change::delete(c, &task),
            |this, said| {
                this.reload();
                this.tell_said(said);
            },
        );
    }

    /// Shows one of the task views or a list.
    pub(super) fn show_filter(self: &Rc<Self>, filter: Filter) {
        {
            let mut state = self.state.borrow_mut();
            state.page.filter = filter;
            state.page.query = None;
        }
        self.search.set_text("");
        self.search_frame.set_visible(false);
        self.close_pane(None);
        self.draw_side();
        self.draw_head();
        self.rebuild();
        self.entry_changed();
    }

    /// Tells the window the page opened, so the list is read once.
    pub fn shown(self: &Rc<Self>) {
        if !self.state.borrow().loaded {
            self.reload();
        } else {
            let today = Local::now().date_naive();
            self.state.borrow_mut().page.today = today;
            self.after_load();
        }
    }

    /// The window actions of the header menu and the list menu.
    pub fn install_actions(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>) {
        let group = gio::SimpleActionGroup::new();
        for name in ["rename", "color", "delete-list", "new-list"] {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                let Some(this) = weak.upgrade() else { return };
                let current = this.current_list();
                match (name, current) {
                    ("new-list", _) => this.new_list(),
                    ("rename", Some(id)) => this.rename_list(id, this.more_button.upcast_ref()),
                    ("color", Some(id)) => this.color_list(id, this.more_button.upcast_ref()),
                    ("delete-list", Some(id)) => this.delete_list(id),
                    _ => {}
                }
            });
            group.add_action(&action);
        }
        widget.as_ref().insert_action_group("tasks", Some(&group));
    }
}

impl Tasks {
    /// Screenshot hooks, honoured only in demo mode (`MAILRS_DEMO_TASKS`):
    /// `open` opens the first task with steps, `tick` ticks the third row,
    /// `entry` types into the entry, `empty` clears what is due, `menu` opens the first list's menu
    /// and `repeat` opens the Repeat menu of the open task.
    pub fn demo_script(self: &Rc<Self>, mode: &str) {
        // `open+measure` runs one step, then the next a moment later.
        if let Some((now, later)) = mode.split_once('+') {
            self.demo_script(now);
            let (this, later) = (Rc::clone(self), later.to_string());
            glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                this.demo_script(&later);
            });
            return;
        }
        match mode {
            "open" | "repeat" => {
                let found = self
                    .state
                    .borrow()
                    .page
                    .tasks
                    .iter()
                    .find(|t| !t.steps.is_empty() && t.link.is_some())
                    .map(|t| t.id);
                if let Some(id) = found {
                    self.open_task(id);
                }
            }
            "measure" => {
                if let Ok(path) = std::env::var("MAILRS_DEMO_REPORT") {
                    let _ = std::fs::write(path, self.layout_report());
                }
            }
            "tick" => {
                let found = self.state.borrow().rows.get(2).map(|r| r.task.id);
                if let Some(id) = found {
                    self.tick(id);
                }
            }
            "entry" => {
                self.entry.set_text("Call the bank Friday 10:00 #work");
                self.entry.grab_focus();
                self.entry.set_position(-1);
            }
            "empty" => {
                let today = self.state.borrow().page.today;
                self.run(
                    move |c| {
                        for task in store::tasks(c)?
                            .into_iter()
                            .filter(|t| t.due.is_some_and(|d| d <= today))
                        {
                            store::delete(c, task.id)?;
                        }
                        Ok(())
                    },
                    |this, ()| this.reload(),
                );
            }
            "menu" => {
                // The first five buttons are the views; the sixth is the first list.
                let mut buttons = Vec::new();
                let mut child = self.side_box.first_child();
                while let Some(widget) = child {
                    if widget.is::<gtk::ToggleButton>() {
                        buttons.push(widget.clone());
                    }
                    child = widget.next_sibling();
                }
                let first = self.state.borrow().page.lists.first().map(|l| l.id);
                if let (Some(id), Some(anchor)) = (first, buttons.get(5)) {
                    self.list_menu(id, anchor);
                }
            }
            _ => {}
        }
        if mode == "repeat" {
            let id = self.state.borrow().page.open;
            if let Some(id) = id {
                self.demo_repeat(id);
            }
        }
    }
}

/// The strip above a conversation's first message for one open task: its
/// circle, name, due day and list, and Show Task.
pub(super) fn strip(
    tasks: &Rc<Tasks>,
    win: &Rc<crate::ui::window::MainWindow>,
    task: &Task,
    strip: &page::Strip,
) -> gtk::Box {
    let hue = strip.hue;
    let bar = gtk::Box::builder()
        .css_classes(["tk-strip".to_string(), format!("tk-hue-{hue}")])
        .build();
    let ring = tasks.circle(task, hue);
    ring.set_valign(gtk::Align::Center);
    bar.append(&ring);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .build();
    text.append(
        &gtk::Label::builder()
            .label(&strip.title)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["tk-name"])
            .build(),
    );
    text.append(
        &gtk::Label::builder()
            .label(&strip.sub)
            .xalign(0.0)
            .css_classes(["tk-strip-sub"])
            .build(),
    );
    bar.append(&text);
    let show = gtk::Button::builder()
        .label(gettext("Show Task"))
        .css_classes(["cts-btn", "tk-small"])
        .valign(gtk::Align::Center)
        .build();
    let (weak, id) = (Rc::downgrade(win), task.id);
    show.connect_clicked(move |_| {
        if let Some(win) = weak.upgrade() {
            win.show_space(mailrs_client::settings::Space::Tasks);
            win.tasks.show_task(id);
        }
    });
    bar.append(&show);
    bar
}
