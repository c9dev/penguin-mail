//! Tasks, the third place of the main window: lists in the sidebar, the
//! tasks of one list or day beside it, and one task beside that. Tasks stay
//! on this computer.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::{Local, NaiveDate};
use gtk::{gio, glib};
use mailrs_client::tasks::group::{Group, groups};
use mailrs_client::tasks::{entry, repeat, words};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis, calendar::EVENT_COLORS};
use mailrs_store::tasks::{self as store, List, Removed, Task};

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

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Today,
    Upcoming,
    All,
    FromMail,
    Done,
    List(i64),
}

/// How long a ticked row stays before it fades.
const LINGER_MS: u32 = 450;
/// How long the fade and the closing up take.
const CLOSE_MS: u32 = 200;
/// How long a done task is kept.
const KEEP_DONE_DAYS: i64 = 30;

/// What one Undo does.
pub(super) type UndoRun = Box<dyn FnOnce(&Rc<Tasks>)>;

pub(super) struct State {
    pub lists: Vec<List>,
    pub tasks: Vec<Task>,
    pub filter: Filter,
    /// The search text; `None` while the search is closed.
    pub query: Option<String>,
    /// The task whose pane is open.
    pub open: Option<i64>,
    /// Ticked tasks whose rows are still fading out.
    pub leaving: HashSet<i64>,
    /// The row under the pointer.
    hover: Option<i64>,
    /// The fade each leaving row is on, so an Undo can cancel its timers.
    fade: HashMap<i64, u64>,
    fades: u64,
    pub today: NaiveDate,
    /// "free from 13:00 to 15:00", read from the calendar for today.
    pub free: Option<String>,
    pub undo: Option<UndoRun>,
    pub generation: u64,
    pub loaded: bool,
    /// The rows the list model holds now.
    rows: Vec<rows::RowData>,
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

fn item_row(item: &glib::Object) -> Option<rows::RowData> {
    item.downcast_ref::<glib::BoxedAnyObject>()
        .map(|o| o.borrow::<rows::RowData>().clone())
}

pub(super) fn now_millis() -> EpochMillis {
    Local::now().timestamp_millis()
}

/// The `#rrggbb` of the palette colour at `index`.
pub(super) fn hue_color(index: usize) -> &'static str {
    EVENT_COLORS[index % EVENT_COLORS.len()].1
}

/// The palette place of a stored colour, 0 for one it does not know.
pub(crate) fn hue_of(color: &str) -> usize {
    EVENT_COLORS
        .iter()
        .position(|(_, hex)| hex.eq_ignore_ascii_case(color))
        .unwrap_or(0)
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
        let search_button = parts::icon_button("search", &gettext("Search tasks"), &["tk-headbtn"]);
        search_button.set_valign(gtk::Align::Start);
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
        let controls = gtk::WindowControls::builder()
            .side(gtk::PackType::End)
            .valign(gtk::Align::Start)
            .halign(gtk::Align::End)
            .build();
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
        main.append(&head);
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
                lists: Vec::new(),
                tasks: Vec::new(),
                filter: Filter::Today,
                query: None,
                open: None,
                leaving: HashSet::new(),
                hover: None,
                fade: HashMap::new(),
                fades: 0,
                today,
                free: None,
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
                && this.state.borrow().query.is_some()
            {
                this.state.borrow_mut().query = Some(entry.text().trim().to_string());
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
        let open = self.state.borrow().open.is_some();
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
        let typing = focus.as_ref().is_some_and(|w| {
            w.is::<gtk::Text>() || w.is::<gtk::TextView>() || w.is::<gtk::Editable>()
        });
        let plain = !modifiers.intersects(
            ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::META_MASK,
        );
        match key {
            Key::f | Key::F if modifiers.contains(ModifierType::CONTROL_MASK) => {
                self.open_search();
                true
            }
            Key::n | Key::N if plain && !typing => {
                self.focus_entry();
                true
            }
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
        if self.state.borrow().query.is_some() {
            self.close_search();
            return true;
        }
        let open = self.state.borrow().open;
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
        if self.state.borrow().filter != Filter::Done && self.entry_frame.is_visible() {
            self.entry.grab_focus();
        }
    }

    pub fn focus_search(self: &Rc<Self>) {
        self.open_search();
    }

    fn open_search(self: &Rc<Self>) {
        self.state.borrow_mut().query = Some(String::new());
        self.entry_frame.set_visible(false);
        self.search_frame.set_visible(true);
        self.search.grab_focus();
        self.rebuild();
    }

    fn close_search(self: &Rc<Self>) {
        self.state.borrow_mut().query = None;
        self.search.set_text("");
        self.search_frame.set_visible(false);
        self.entry_frame
            .set_visible(self.state.borrow().filter != Filter::Done);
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
                    state.lists = lists;
                    state.tasks = tasks;
                    state.today = Local::now().date_naive();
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
        {
            // A filter on a list that is gone goes back to Today.
            let mut state = self.state.borrow_mut();
            if let Filter::List(id) = state.filter
                && !state.lists.iter().any(|l| l.id == id)
            {
                state.filter = Filter::Today;
            }
            if let Some(open) = state.open
                && !state.tasks.iter().any(|t| t.id == open)
            {
                state.open = None;
            }
        }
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
    pub(super) fn fill_for_check(self: &Rc<Self>, lists: Vec<List>, tasks: Vec<Task>) {
        {
            let mut state = self.state.borrow_mut();
            state.lists = lists;
            state.tasks = tasks;
            state.today = Local::now().date_naive();
            state.loaded = true;
        }
        self.after_load();
    }

    /// Called when the timer wakes, which it does at midnight: Today, the
    /// badge, the strips and the calendar move on without a restart.
    pub fn day_may_have_turned(self: &Rc<Self>) {
        let today = Local::now().date_naive();
        let turned = std::mem::replace(&mut self.state.borrow_mut().today, today) != today;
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
        let state = self.state.borrow();
        state
            .tasks
            .iter()
            .filter(|t| !t.is_done() && t.due.is_some_and(|d| d <= state.today))
            .count() as i64
    }

    /// Reads today's events for the longest gap, which Today's header names.
    fn read_free_time(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let today = self.state.borrow().today;
        let hours = app.settings_with(|s| s.working_hours);
        let ids: Vec<AccountId> = app.accounts().iter().map(|a| a.id).collect();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            use chrono::{Duration, TimeZone};
            let day_start = Local
                .from_local_datetime(&today.and_hms_opt(0, 0, 0).unwrap_or_default())
                .earliest();
            let Some(day_start) = day_start.map(|d| d.timestamp_millis()) else {
                return;
            };
            let day_end = day_start + Duration::hours(24).num_milliseconds();
            let found = app
                .core
                .read(move |c| {
                    mailrs_store::calendar::occurrences(
                        c,
                        &ids,
                        day_start,
                        day_end,
                        mailrs_store::calendar::CalendarScope::Shown,
                    )
                })
                .await;
            let Some(this) = weak.upgrade() else { return };
            let text = found.ok().and_then(|found| {
                if !hours.is_working_day(chrono::Datelike::weekday(&today)) {
                    return None;
                }
                let minute =
                    |at: EpochMillis| (((at - day_start) / 60_000).clamp(0, 24 * 60)) as u16;
                let busy: Vec<(u16, u16)> = found
                    .iter()
                    .filter(|o| !o.event.all_day && o.event.busy)
                    .map(|o| (minute(o.start), minute(o.end)))
                    .collect();
                let now = Local::now();
                let now =
                    (chrono::Timelike::hour(&now) * 60 + chrono::Timelike::minute(&now)) as u16;
                words::longest_gap(&busy, now, hours.start_minutes, hours.end_minutes).map(
                    |(from, to)| {
                        let clock = |m: u16| {
                            mailrs_client::clock_format::time_text(
                                chrono::NaiveTime::from_hms_opt(
                                    u32::from(m) / 60,
                                    u32::from(m) % 60,
                                    0,
                                )
                                .unwrap_or_default(),
                            )
                        };
                        fill(
                            &gettext("free from {from} to {to}"),
                            &[("from", &clock(from)), ("to", &clock(to))],
                        )
                    },
                )
            });
            if this.state.borrow().free != text {
                this.state.borrow_mut().free = text;
                this.draw_head();
            }
        });
    }

    // The header

    pub(super) fn filter_title(&self) -> String {
        let state = self.state.borrow();
        match state.filter {
            Filter::Today => gettext("Today"),
            Filter::Upcoming => gettext("Upcoming"),
            Filter::All => gettext("All Tasks"),
            Filter::FromMail => gettext("From Mail"),
            Filter::Done => gettext("Done"),
            Filter::List(id) => state
                .lists
                .iter()
                .find(|l| l.id == id)
                .map(|l| l.name.clone())
                .unwrap_or_default(),
        }
    }

    pub(super) fn draw_head(self: &Rc<Self>) {
        let title = self.filter_title();
        self.head_title.set_label(&title);
        let (sub, filter) = {
            let state = self.state.borrow();
            let shown = state.rows.len();
            // A narrow header drops the free time first, and says the date
            // short when even that does not fit.
            let narrow = self.narrow.get();
            let date = if narrow {
                state
                    .today
                    .format_localized("%a %-d %b", mailrs_domain::translate::date_locale())
                    .to_string()
            } else {
                mailrs_client::calendar_words::full_date_words(state.today)
            };
            let sub = match (state.filter, &state.free) {
                (Filter::Today, Some(free)) if !narrow => format!("{date} \u{b7} {free}"),
                (Filter::Today, _) => date,
                _ => fill_plural(
                    "{count} task",
                    "{count} tasks",
                    shown,
                    &[("count", &shown.to_string())],
                ),
            };
            (sub, state.filter)
        };
        self.head_sub.set_label(&sub);
        self.head_sub.set_visible(!sub.is_empty());
        self.entry_frame
            .set_visible(filter != Filter::Done && self.state.borrow().query.is_none());
        self.more_button.set_menu_model(Some(&self.more_menu()));
    }

    /// The header's menu: the open list's own choices, and New List.
    fn more_menu(&self) -> gio::Menu {
        let menu = gio::Menu::new();
        let filter = self.state.borrow().filter;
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
        match self.state.borrow().filter {
            Filter::List(id) => Some(id),
            _ => None,
        }
    }

    /// What the entry holds now, read for the chips.
    pub(super) fn read_entry(&self) -> entry::Entry {
        let state = self.state.borrow();
        entry::read(self.entry.text().as_str(), state.today, &state.lists)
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

    /// The task the entry would make: what was read, and the day the view
    /// implies when none was typed.
    fn entry_task(&self) -> (entry::Entry, Option<NaiveDate>, Option<i64>) {
        let found = self.read_entry();
        let state = self.state.borrow();
        let due = found.due.or_else(|| {
            (found.remind.is_some() || state.filter == Filter::Today).then_some(state.today)
        });
        let list = found
            .list
            .or(match state.filter {
                Filter::List(id) => Some(id),
                _ => None,
            })
            .or_else(|| state.lists.first().map(|l| l.id));
        (found, due, list)
    }

    fn draw_chips(&self) {
        while let Some(child) = self.chips.first_child() {
            self.chips.remove(&child);
        }
        let (found, due, list) = self.entry_task();
        let today = self.state.borrow().today;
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
            &words::due_words(due, today),
        ));
        if let Some(at) = found.remind {
            self.chips.append(&chip(
                Some("alarm-symbolic"),
                None,
                &mailrs_client::clock_format::time_text(at),
            ));
        }
        let state = self.state.borrow();
        if let Some(list) = list.and_then(|id| state.lists.iter().find(|l| l.id == id)) {
            self.chips
                .append(&chip(None, Some(hue_of(&list.color)), &list.name));
        }
    }

    /// Makes the task the entry holds, then clears the entry.
    fn add_from_entry(self: &Rc<Self>) {
        let (found, due, list) = self.entry_task();
        if found.title.trim().is_empty() {
            return;
        }
        let mut task = Task::new(list.unwrap_or(0), &found.title, now_millis());
        task.due = due;
        task.remind = found.remind;
        self.entry.set_text("");
        self.make_task(task);
    }

    /// Saves a new task, in the first list when there is none, and offers Undo.
    pub(super) fn make_task(self: &Rc<Self>, task: Task) {
        let first = gettext("Tasks");
        let title = task.title.clone();
        self.run(
            move |c| {
                let mut task = task;
                // The first list is made when the first task is saved.
                if task.list_id == 0 || !store::lists(c)?.iter().any(|l| l.id == task.list_id) {
                    task.list_id = match store::lists(c)?.first() {
                        Some(list) => list.id,
                        None => store::save_list(
                            c,
                            &List {
                                id: 0,
                                name: first,
                                color: hue_color(0).to_string(),
                                position: 0,
                            },
                        )?,
                    };
                }
                store::save(c, &task)
            },
            move |this, id| {
                this.reload();
                this.tell(
                    &fill(&gettext("Added “{title}”"), &[("title", &title)]),
                    Some(Box::new(move |this| {
                        this.run(
                            move |c| store::delete(c, id).map(|_| ()),
                            |this, ()| this.reload(),
                        )
                    })),
                );
            },
        );
    }

    /// Saves `task` after a change, and offers Undo with `words` that put `before` back.
    pub(super) fn change_task(self: &Rc<Self>, before: Task, after: Task, words: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            if let Some(slot) = state.tasks.iter_mut().find(|t| t.id == after.id) {
                *slot = after.clone();
            }
        }
        // Only the fields that changed are written, and only those are put
        // back, so a note typed or a tick made since is never lost.
        let (id, forward, back) = (
            after.id,
            store::diff(&before, &after),
            store::diff(&after, &before),
        );
        self.run(
            move |c| store::set(c, id, &forward),
            move |this, ()| {
                this.reload();
                if let Some(words) = words {
                    this.tell(
                        &words,
                        Some(Box::new(move |this| {
                            this.run(
                                move |c| store::set(c, id, &back),
                                |this, ()| {
                                    this.reload();
                                    this.sync_pane_force();
                                },
                            )
                        })),
                    );
                }
            },
        );
    }

    pub(super) fn task(&self, id: i64) -> Option<Task> {
        self.state
            .borrow()
            .tasks
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    /// Ticks a task, or opens it again. The circle fills at once and the row
    /// leaves after a moment; a repeating task makes its next copy.
    pub(super) fn tick(self: &Rc<Self>, id: i64) {
        let Some(task) = self.task(id) else { return };
        if task.is_done() {
            return self.untick_done(task);
        }
        // A tick already on its way is not sent twice.
        if self.state.borrow().leaving.contains(&id) {
            return;
        }
        let (today, now) = (self.state.borrow().today, now_millis());
        let next = repeat::next_copy(&task, today);
        {
            let mut state = self.state.borrow_mut();
            state.leaving.insert(id);
            if let Some(slot) = state.tasks.iter_mut().find(|t| t.id == id) {
                slot.done_at = Some(now);
            }
        }
        self.mark_row(id);
        let token = self.leave_later(id);
        self.run(
            move |c| store::tick(c, id, now, next),
            move |this, ticked| {
                let (title, repeats) = (task.title.clone(), ticked.next.clone());
                let words = fill(&gettext("Done: “{title}”"), &[("title", &title)]);
                this.tell(
                    &words,
                    Some(Box::new(move |this| {
                        // The fade and the closing up stop; the row comes back whole.
                        {
                            let mut state = this.state.borrow_mut();
                            state.leaving.remove(&id);
                            state.fade.remove(&id);
                            if let Some(slot) = state.tasks.iter_mut().find(|t| t.id == id) {
                                slot.done_at = None;
                            }
                        }
                        this.mark_row(id);
                        this.run(
                            move |c| store::untick(c, id, repeats.as_ref()),
                            |this, ()| this.reload(),
                        );
                    })),
                );
                let _ = token;
                // The next copy shows once the ticked row has gone.
                if ticked.next.is_some() {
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
                            state.leaving.remove(&id);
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
        let Some(before) = self.task(id) else { return };
        let mut after = before.clone();
        after.due = due;
        after.reminded = None;
        let today = self.state.borrow().today;
        let words = words::moved_words(&before.title, due, today);
        self.change_task(before, after, Some(words));
    }

    /// Moves every overdue task in view to today.
    pub(super) fn overdue_to_today(self: &Rc<Self>) {
        let today = self.state.borrow().today;
        let before: Vec<Task> = self
            .state
            .borrow()
            .rows
            .iter()
            .filter(|r| r.task.due.is_some_and(|d| d < today) && !r.task.is_done())
            .map(|r| r.task.clone())
            .collect();
        if before.is_empty() {
            return;
        }
        let count = before.len();
        let forward: Vec<(i64, Option<NaiveDate>)> =
            before.iter().map(|t| (t.id, Some(today))).collect();
        let back: Vec<(i64, Option<NaiveDate>)> = before.iter().map(|t| (t.id, t.due)).collect();
        let write = |changes: Vec<(i64, Option<NaiveDate>)>| {
            move |c: &rusqlite::Connection| {
                changes
                    .iter()
                    .try_for_each(|(id, due)| store::set(c, *id, &[store::Field::Due(*due)]))
            }
        };
        self.run(write(forward), move |this, ()| {
            this.reload();
            this.tell(
                &fill_plural(
                    "Moved {count} task to today",
                    "Moved {count} tasks to today",
                    count,
                    &[("count", &count.to_string())],
                ),
                Some(Box::new(move |this| {
                    this.run(write(back), |this, ()| this.reload())
                })),
            );
        });
    }

    pub(super) fn delete_task(self: &Rc<Self>, id: i64) {
        let Some(task) = self.task(id) else { return };
        if self.state.borrow().open == Some(id) {
            self.close_pane(None);
        }
        let title = task.title;
        self.run(
            move |c| store::delete(c, id),
            move |this, removed: Removed| {
                this.reload();
                this.tell(
                    &fill(&gettext("Deleted “{title}”"), &[("title", &title)]),
                    Some(Box::new(move |this| {
                        this.run(
                            move |c| store::restore(c, removed),
                            |this, ()| this.reload(),
                        )
                    })),
                );
            },
        );
    }

    /// Shows one of the task views or a list.
    pub(super) fn show_filter(self: &Rc<Self>, filter: Filter) {
        {
            let mut state = self.state.borrow_mut();
            state.filter = filter;
            state.query = None;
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
            self.state.borrow_mut().today = today;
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
                let today = self.state.borrow().today;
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
                let first = self.state.borrow().lists.first().map(|l| l.id);
                if let (Some(id), Some(anchor)) = (first, buttons.get(5)) {
                    self.list_menu(id, anchor);
                }
            }
            _ => {}
        }
        if mode == "repeat" {
            let id = self.state.borrow().open;
            if let Some(id) = id {
                self.demo_repeat(id);
            }
        }
    }
}

/// The group heading's words.
pub(super) fn group_words(group: Group) -> String {
    match group {
        Group::Overdue => gettext("Overdue"),
        Group::Today => gettext("Today"),
        Group::Tomorrow => gettext("Tomorrow"),
        Group::ThisWeek => gettext("This week"),
        Group::Later => gettext("Later"),
        Group::NoDate => gettext("No date"),
    }
}

/// The tasks a view shows, in the order the rows take them.
pub(super) fn visible(state: &State) -> Vec<(Option<Group>, Task)> {
    let today = state.today;
    let fits = |t: &Task| match state.filter {
        Filter::Today => !t.is_done() && t.due.is_some_and(|d| d <= today),
        Filter::Upcoming => !t.is_done() && t.due.is_some_and(|d| d > today),
        Filter::All => !t.is_done(),
        Filter::FromMail => !t.is_done() && t.link.is_some(),
        Filter::Done => t.is_done(),
        Filter::List(id) => !t.is_done() && t.list_id == id,
    };
    if let Some(query) = state.query.as_deref().filter(|q| !q.is_empty()) {
        let needle = entry::fold(query);
        let mut found: Vec<Task> = state
            .tasks
            .iter()
            .filter(|t| {
                let from = t.link.as_ref().map_or(String::new(), |l| {
                    format!("{} {}", words::party_words(l), l.from.email)
                });
                entry::fold(&format!("{} {}", t.title, from)).contains(&needle)
            })
            .cloned()
            .collect();
        found.sort_by_key(|t| (t.is_done(), t.due, t.created_at));
        return found.into_iter().map(|t| (None, t)).collect();
    }
    let mine: Vec<Task> = state
        .tasks
        .iter()
        .filter(|t| fits(t) || state.leaving.contains(&t.id))
        .cloned()
        .collect();
    if state.filter == Filter::Done {
        let mut done = mine;
        done.sort_by_key(|t| std::cmp::Reverse(t.done_at));
        return done.into_iter().map(|t| (None, t)).collect();
    }
    groups(&mine, today)
        .into_iter()
        .flat_map(|(group, tasks)| tasks.into_iter().map(move |t| (Some(group), t)))
        .collect()
}

/// The strip above a conversation's first message for one open task: its
/// circle, name, due day and list, and Show Task.
pub(super) fn strip(
    tasks: &Rc<Tasks>,
    win: &Rc<crate::ui::window::MainWindow>,
    task: &Task,
    list: Option<&List>,
    today: NaiveDate,
) -> gtk::Box {
    let hue = list.map_or(0, |l| hue_of(&l.color));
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
            .label(&task.title)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["tk-name"])
            .build(),
    );
    let due = match task.due {
        Some(_) => fill(
            &gettext("Due {day}"),
            &[("day", &words::due_words(task.due, today))],
        ),
        None => gettext("No date"),
    };
    let sub = match list {
        Some(l) => format!("{due} \u{b7} {}", l.name),
        None => due,
    };
    text.append(
        &gtk::Label::builder()
            .label(sub)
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
