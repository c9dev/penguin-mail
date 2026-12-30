//! The calendar page. Split so every decision that does not need a
//! widget lives in a plain module with its own tests, and a widget only
//! places what that module worked out.
//!
//! [`CalendarView`] is the page itself: a header with the range's title,
//! Today, the arrows and the view switch; a card holding the grids; and
//! the sidebar content the window swaps in for the mailbox list. Every
//! read of the local copy goes through the calendar run ([`run`]), which
//! decides whether an answer still belongs on screen; this module keeps
//! the widgets and draws what the run hands it. The grids hold only the
//! ranges they show: the one on screen and one either side, which an
//! `adw::Carousel` slides between, so a swipe follows the fingers and
//! settles on a neighbour.

// windows-gnu's clippy misses that the initializer is already const.
#![cfg_attr(windows, allow(clippy::missing_const_for_thread_local))]

use crate::ui::safe_popover::safe_popup;
use mailrs_client::calendar::quick as quick_rules;
pub use mailrs_client::calendar::{
    bar, changes, core_calendar, holding, holidays, kinds, next, range, run, shown,
};
use mailrs_client::calendar_words as words;
pub mod agenda;
pub mod attachments;
pub mod block;
#[cfg(test)]
pub(crate) mod checks;
pub mod draft;
pub mod drag;
pub mod editor;
pub mod header;
pub mod headings;
mod manage;
pub mod month;
pub(crate) mod pager;
pub mod popover;
mod ports;
mod print;
pub mod quick;
pub mod scope;
pub mod sidebar;
mod task_lane;
pub mod time_grid;
pub mod tint;
mod view_choices;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::{Datelike, Days, NaiveDate};
use gtk::{gdk, gio, glib};
use mailrs_domain::calendar::series::RepeatScope;
use mailrs_domain::calendar::{Access, Calendar, Event, Occurrence};
use mailrs_domain::invitation::Answer;
use mailrs_domain::translate::{date_locale, fill_plural, gettext, with_reason};
use mailrs_domain::{Account, AccountId, EpochMillis, Provider};
use mailrs_sync::Permitted;
use mailrs_sync::calendar_copy::Held;
use mailrs_sync::calendar_copy::Listed;
use mailrs_sync::calendar_copy::event_change::{Ask, Changed, EventChange};
use mailrs_sync::{Offers, SyncError, Withheld};

use crate::ui::autocomplete::Contacts;
use agenda::Agenda;
use block::{EventKey, key_of};
use core_calendar::CoreCalendar;
use draft::Draft;
use header::{Extra, HeaderRoom};
use holding::Holding;
use mailrs_client::core::Core;
use mailrs_client::permission::Permission;
use mailrs_client::settings::{Change, Settings, day_count};
use month::MonthGrid;
use popover::EventPopover;
use quick::Quick;
use range::{Range, ViewKind};
use run::{CalendarRun, Outcome, PageId, date_of, day_span};
use shown::{Refocus, Showing};
use sidebar::{CalendarSidebar, ListChange};
use time_grid::{AllDayStrip, GUTTER, TimeGrid};
use view_choices::ViewChoices;

/// The window's side of the view: what the view cannot do on its own.
pub struct Hooks {
    /// Shows a toast, with a button such as Undo or without.
    pub toast: Box<dyn Fn(adw::Toast)>,
    /// Saves a settings change.
    pub change: Box<dyn Fn(Change)>,
    /// Asks the account for the permissions it left out.
    pub grant: Box<dyn Fn(AccountId)>,
    /// Opens the page that adds a calendar account.
    pub add_calendar: Box<dyn Fn()>,
    /// Explains that what the person did needs a permission the account
    /// withheld, and offers to ask for it, as every other refusal of that
    /// kind does before a browser opens: the calendar permission for an
    /// event change or an answer, the management one for the calendar
    /// list, Drive for a file from this computer.
    pub ask_permission: Box<dyn Fn(AccountId, Permission)>,
    /// The suggestions the guests field completes from.
    pub contacts: Box<dyn Fn() -> Contacts>,
    /// Sends the account's queued calendar changes now, then reloads.
    pub push: Box<dyn Fn(AccountId)>,
    /// Opens the mail that carries an invitation, switching away from the
    /// calendar to it: the "Waiting for your answer" card's "Open mail"
    /// door and the event popover's "Open the invitation in Mail" link
    /// both call this.
    pub open_mail: Box<dyn Fn(AccountId, String)>,
    /// Starts a calendar sync for every account now, the same pass the
    /// timer runs every 15 seconds. The Refresh action's own trigger.
    pub refresh: Box<dyn Fn()>,
    /// Asks the organizer of an event the account is a guest of for
    /// another time, through the invitation card's own Propose New Time.
    pub propose: Box<dyn Fn(AccountId, Occurrence)>,
    /// Redraws the next-event card at the foot of the mail sidebar, after
    /// a calendar's colour or whether it shows changed.
    pub next_event: Box<dyn Fn()>,
    /// Hears how many invitations "Waiting for your answer" lists, each
    /// time it is read again, for the Calendar toggle's badge.
    pub waiting: Box<dyn Fn(usize)>,
    /// Opens a task on the Tasks page.
    pub open_task: Box<dyn Fn(i64)>,
    /// Ticks a task done, from its ring in the Tasks row.
    pub tick_task: Box<dyn Fn(i64)>,
}

/// An account as the calendar reads it: who it is, what its provider
/// offers, and what its consent withheld.
pub use mailrs_client::calendar::bar::CalendarAccount;

type Calendars = HashMap<(AccountId, String), Calendar>;

/// One range's grid, as a page of the carousel.
enum PageView {
    Grid(GridPage),
    Month(Rc<MonthGrid>),
}

/// A day or week: the day headings and the all-day row above a scrolled
/// 24-hour grid.
struct GridPage {
    root: gtk::Box,
    headings: headings::DayHeadings,
    tasks: task_lane::TaskLane,
    /// What the Tasks row's rings and titles call; the row holds it weakly.
    doors: Rc<task_lane::Doors>,
    strip: AllDayStrip,
    scroller: gtk::ScrolledWindow,
    grid: TimeGrid,
}

/// One page of the carousel and the range it shows.
struct Page {
    /// The number the calendar run knows the page by.
    id: PageId,
    holder: adw::Bin,
    range: Cell<Range>,
    view: RefCell<PageView>,
}

/// Lends the preferences to the callback, which must not keep them.
type SettingsSource = Box<dyn Fn(&mut dyn FnMut(&Settings))>;

pub struct CalendarView {
    /// The page the window puts beside the sidebar.
    pub page: adw::ToolbarView,
    /// What the sidebar shows while the calendar is on screen.
    pub sidebar: gtk::Box,
    /// Shows the sidebar when the window is too narrow to keep it open.
    pub sidebar_button: gtk::ToggleButton,
    /// Opens or closes the assistant beside the mail (R12). The window
    /// binds it to the assistant panel's own toggle path.
    pub assistant_toggle: gtk::ToggleButton,
    core: Rc<Core>,
    settings: SettingsSource,
    hooks: Hooks,
    calendar_sidebar: Rc<CalendarSidebar>,
    title_bold: gtk::Label,
    title_dim: gtk::Label,
    title_week: gtk::Label,
    today_button: gtk::Button,
    arrows: gtk::Box,
    previous: gtk::Button,
    next: gtk::Button,
    switch: adw::ToggleGroup,
    /// The toggle of the view of days, and the words on it.
    days_button: gtk::Widget,
    days_text: gtk::Label,
    /// The menu of counts under that toggle.
    days_choices: ViewChoices,
    /// The count the view of days shows, or showed last.
    days: Cell<u8>,
    /// Set from the toggle becoming the chosen one until the click that
    /// chose it arrives, so only a click on the chosen toggle opens the
    /// menu.
    chose_days: Cell<bool>,
    /// The switch folded into one button, for a header without room for
    /// its toggles and for a narrow window's bottom bar: it names the view
    /// on screen and lists the others.
    view_menu: gtk::MenuButton,
    view_choices: ViewChoices,
    /// The date the view last saw, to notice midnight passing.
    today: Cell<NaiveDate>,
    /// Holds the switch and the drop-down in the header, one at a time.
    switch_slot: gtk::Box,
    /// Holds the header bar and decides which of its extras fit.
    header_room: HeaderRoom,
    /// The bar under a narrow window's view: Today, the arrows, the
    /// switch and New Event.
    bottom_row: gtk::Box,
    header: adw::HeaderBar,
    /// New Event and its split twin, which move to the bottom bar on a
    /// narrow window ([`crate::ui::narrow_header`]).
    new_slot: gtk::Box,
    /// The orange "+" button: the editor on a new event at the slot.
    /// Insensitive while no calendar takes new events. Shown while no
    /// calendar takes another type; `new_split` stands in for it then.
    new_event: gtk::Button,
    /// New Event with a menu of the types some calendar takes: Event,
    /// Focus Time, Out of Office. Its main part does what `new_event`
    /// does.
    new_split: adw::SplitButton,
    /// The types `new_split`'s menu lists now.
    new_types: RefCell<Vec<draft::TypeChoice>>,
    search_bar: gtk::SearchBar,
    search_entry: gtk::SearchEntry,
    views: gtk::Stack,
    /// Over the views while no account reaches a calendar: connect one,
    /// add one, or subscribe to a link, which needs none.
    empty: adw::StatusPage,
    /// The quiet pill over the bottom of the grid or list that says older
    /// events are loading, or cannot load while offline.
    older_note: gtk::Box,
    older_spinner: gtk::Spinner,
    older_label: gtk::Label,
    carousel: adw::Carousel,
    /// The wait for the carousel's width before it goes to its middle
    /// page, while one runs.
    laid_out: pager::LaidOut,
    pages: RefCell<Vec<Rc<Page>>>,
    list: Rc<Agenda>,
    results: Rc<Agenda>,
    popover: Rc<EventPopover>,
    /// When the editor last opened. The release of a double click's
    /// second press still fires the block's own click, which would open
    /// the popover again beside the editor; a click within the double
    /// click time of this is that release.
    editor_opened: Cell<Option<std::time::Instant>>,
    more: gtk::Popover,
    more_list: Rc<Agenda>,
    /// The popover N and a press on empty time open: the time, a title
    /// field, the calendar, and More Details for the editor.
    quick: Rc<Quick>,
    /// What the "N more" popover was opened from, for the event popover
    /// that replaces it.
    more_anchor: RefCell<Option<gtk::Widget>>,
    /// Watches GNOME's `clock-format` for as long as the page lives;
    /// `None` where its schema is not installed.
    clock_watch: RefCell<Option<gtk::gio::Settings>>,
    /// The day the view is on; every range is the one around it.
    day: Cell<NaiveDate>,
    kind: Cell<ViewKind>,
    /// The week or month the person had before Day, which the "list"
    /// toggle stands for in a narrow window.
    before_day: Cell<ViewKind>,
    narrow: Cell<bool>,
    accounts: RefCell<Vec<CalendarAccount>>,
    /// A read came while the page was hidden; it runs once the page maps.
    stale: Cell<bool>,
    calendars: RefCell<Calendars>,
    /// The calendars the person took off the sidebar's list, by account
    /// and id, which the pickers for a new event leave out.
    hidden: RefCell<HashSet<(AccountId, String)>>,
    /// Every read the view makes, and the rule for an answer that comes
    /// back after the person moved on.
    run: Rc<CalendarRun>,
    /// Set while the view changes its own switch, so the switch's signal
    /// does not echo the change back.
    switching: Cell<bool>,
    /// Set while the view adds, removes or reorders carousel pages
    /// itself: the carousel reports a page change for those too, and
    /// only a swipe or an arrow's slide moves the day.
    arranging: Cell<bool>,
    /// Set when the view took away the page that held the keyboard
    /// focus, so the page that replaces it takes the focus once its
    /// events arrive.
    refocus_owed: Cell<bool>,
    /// The one change waiting on its Undo toast, if any.
    holding: RefCell<Holding<Held>>,
    /// The toast that change's Undo is on, so a new one can dismiss it
    /// and its own watcher can tell it apart from a later toast.
    toast_up: RefCell<Option<adw::Toast>>,
    /// While a card removes several events: the toast words and the held
    /// changes so far, which share one Undo toast instead of one each.
    batch: RefCell<Option<(String, Vec<u64>)>>,
    /// The held changes that share a toast, with what Undo does besides
    /// taking them back.
    groups: RefCell<holding::Groups<Rc<dyn Fn()>>>,
    /// Whether the last calendar sync attempt came back with an error,
    /// for the offline line under the mini month.
    sync_failed: Cell<bool>,
    /// The clock time of the last calendar sync that succeeded, for the
    /// offline line's own "last updated" time. `None` before the first
    /// one this run.
    last_synced: Cell<Option<chrono::NaiveTime>>,
}

impl CalendarView {
    /// Keeps adjoining toolbar containers at the same height as their bars change.
    pub(crate) fn group_toolbar_height(&self, group: &gtk::SizeGroup) {
        if let Some(bar) = crate::ui::top_bar(&self.header) {
            group.add_widget(&bar);
        }
    }

    /// The assistant takes the main window controls while it occupies the outer edge.
    pub(crate) fn set_assistant_docked(&self, docked: bool) {
        self.header.set_show_end_title_buttons(!docked);
    }

    pub fn new(
        core: Rc<Core>,
        settings: impl Fn(&mut dyn FnMut(&Settings)) + 'static,
        hooks: Hooks,
    ) -> Rc<CalendarView> {
        let mut kind = ViewKind::default();
        let mut days = 0;
        settings(&mut |s| {
            kind = s.calendar_view;
            // A file edited by hand may name a count in the view alone.
            days = match kind {
                ViewKind::Days(count) => day_count(count),
                _ => day_count(s.calendar_days),
            };
        });
        let today = chrono::Local::now().date_naive();

        let title_bold = gtk::Label::builder()
            .css_classes(["bold"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let title_dim = gtk::Label::builder().css_classes(["dim"]).build();
        let title_week = gtk::Label::builder()
            .css_classes(["week"])
            .valign(gtk::Align::Baseline)
            .build();
        let title = gtk::Box::builder()
            .spacing(8)
            .css_classes(["range-title"])
            .valign(gtk::Align::Center)
            .build();
        title.append(&title_bold);
        title.append(&title_dim);
        title.append(&title_week);

        let today_button = gtk::Button::builder()
            .label(gettext("Today"))
            .css_classes(["calendar-today"])
            .valign(gtk::Align::Center)
            .build();
        let previous = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .css_classes(["flat"])
            .build();
        let next = gtk::Button::builder()
            .icon_name("go-next-symbolic")
            .css_classes(["flat"])
            .build();
        // One pill holding both arrows with a hairline between them, as
        // the mockup draws them.
        let arrows = gtk::Box::builder()
            .css_classes(["calendar-arrows"])
            .valign(gtk::Align::Center)
            .margin_start(4)
            .build();
        arrows.append(&previous);
        arrows.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        arrows.append(&next);

        let switch = adw::ToggleGroup::builder()
            .css_classes(["round", "view-switch"])
            .valign(gtk::Align::Center)
            .build();
        crate::ui::name(&switch, &gettext("View"));
        // The view of days reads "3 Days" with an arrow, which says the
        // chosen toggle opens a menu.
        let days_text = gtk::Label::new(None);
        let days_face = gtk::Box::builder()
            .spacing(4)
            .css_classes(["days-toggle"])
            .build();
        days_face.append(&days_text);
        days_face.append(
            &gtk::Image::builder()
                .icon_name("pan-down-symbolic")
                .pixel_size(12)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        for name in shown::SWITCH {
            let toggle = adw::Toggle::builder().name(name).build();
            match name {
                "days" => toggle.set_child(Some(&days_face)),
                _ => toggle.set_label(Some(&shown::toggle_label(name))),
            }
            switch.add(toggle);
        }
        // The group draws one button for each toggle, a separator between.
        let days_button = std::iter::successors(switch.first_child(), |w| w.next_sibling())
            .filter(|w| w.accessible_role() == gtk::AccessibleRole::Radio)
            .nth(1)
            .expect("the switch draws a button for each toggle");
        let view_menu = gtk::MenuButton::builder()
            .always_show_arrow(true)
            .tooltip_text(gettext("View"))
            .css_classes(["view-menu"])
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        let switch_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        switch_slot.append(&switch);
        switch_slot.append(&view_menu);

        let new_event = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .css_classes(["suggested-action", "circular", "new-event"])
            .valign(gtk::Align::Center)
            .build();
        crate::ui::name_with_shortcut(&new_event, &gettext("New Event (N)"));
        let new_split = adw::SplitButton::builder()
            .icon_name("list-add-symbolic")
            .css_classes(["suggested-action", "new-event-split"])
            .valign(gtk::Align::Center)
            .dropdown_tooltip(gettext("New Focus Time or Out of Office"))
            .visible(false)
            .build();
        crate::ui::name_with_shortcut(&new_split, &gettext("New Event (N)"));
        let new_slot = gtk::Box::builder().valign(gtk::Align::Center).build();
        new_slot.append(&new_event);
        new_slot.append(&new_split);
        let search_button = gtk::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text(gettext("Search the Calendar (Ctrl+F)"))
            .build();
        crate::ui::name_with_shortcut(&search_button, &gettext("Search the Calendar (Ctrl+F)"));
        let sidebar_button = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(gettext("Show Calendars"))
            .visible(false)
            .build();
        crate::ui::name(&sidebar_button, &gettext("Show Calendars"));
        // The window binds this to the assistant panel's own open state
        // (R12); it starts hidden until the window says the assistant is
        // on.
        let assistant_toggle = gtk::ToggleButton::builder()
            .icon_name("penguin-mail-sparkle-symbolic")
            .tooltip_text(gettext("Assistant (Ctrl+J)"))
            .css_classes(["flat", "assistant-toggle"])
            .visible(false)
            .build();
        crate::ui::name_with_shortcut(&assistant_toggle, &gettext("Assistant (Ctrl+J)"));

        // No centred title: the range's title sits at the start, and
        // without a centre the bar's natural width is its two sides, the
        // width HeaderRoom weighs the view switch against.
        let header = adw::HeaderBar::builder()
            .show_title(false)
            .css_classes(["calendar-header"])
            .build();
        header.pack_start(&sidebar_button);
        header.pack_start(&title);
        header.pack_start(&today_button);
        header.pack_start(&arrows);
        // The assistant toggle sits at the header's outer right edge.
        header.pack_end(&assistant_toggle);
        header.pack_end(&search_button);
        header.pack_end(&new_slot);
        header.pack_end(&switch_slot);
        // When the room runs short the header drops its extras, and then
        // folds the view switch into its drop-down, rather than lose New
        // Event, Search or the window's buttons. The title's parts sit
        // 8 px apart; the switch and the drop-down share one slot.
        let header_room = HeaderRoom::new(
            &header,
            [
                (title_week.clone().upcast(), 8, None),
                (title_dim.clone().upcast(), 8, None),
                (switch.clone().upcast(), 0, Some(view_menu.clone().upcast())),
            ],
        );

        let search_entry = gtk::SearchEntry::builder()
            .hexpand(true)
            .placeholder_text(gettext("Search the Calendar"))
            .build();
        crate::ui::name(&search_entry, &gettext("Search the Calendar"));
        let search_bar = gtk::SearchBar::builder()
            .child(
                &adw::Clamp::builder()
                    .maximum_size(480)
                    .child(&search_entry)
                    .build(),
            )
            .build();
        search_bar.connect_entry(&search_entry);
        search_button
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        let carousel = adw::Carousel::builder()
            .allow_long_swipes(false)
            .allow_mouse_drag(false)
            .allow_scroll_wheel(false)
            .vexpand(true)
            .hexpand(true)
            .build();
        carousel.set_scroll_params(&adw::SpringParams::new(1.0, 1.0, 400.0));
        let list = Agenda::new();
        let results = Agenda::new();
        // Only the view on screen sets the width, so the list is not held
        // to the seven columns of a week it does not show.
        let views = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .hhomogeneous(false)
            .build();
        for agenda in [&list, &results] {
            agenda.widget.set_margin_start(12);
            agenda.widget.set_margin_end(12);
        }
        views.add_named(&carousel, Some("grid"));
        views.add_named(&list.widget, Some("list"));
        views.add_named(&results.widget, Some("search"));

        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["calendar-card"])
            .margin_start(10)
            .margin_end(10)
            // The header bar stands 3 px taller than the mockup's 48, so
            // the card keeps 5 px under it where the mockup keeps 8, and
            // its top edge lands at the mockup's 56.
            .margin_top(5)
            .margin_bottom(10)
            .overflow(gtk::Overflow::Hidden)
            .build();
        let older_spinner = gtk::Spinner::new();
        let older_label = gtk::Label::new(None);
        let older_note = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["older-note"])
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(14)
            .can_target(false)
            .visible(false)
            .build();
        older_note.append(&older_spinner);
        older_note.append(&older_label);
        crate::ui::name(&older_spinner, &gettext("Loading older events"));
        let over_views = gtk::Overlay::builder().child(&views).build();
        over_views.add_overlay(&older_note);
        let empty = adw::StatusPage::builder()
            .icon_name("penguin-mail-calendar-symbolic")
            .css_classes(["calendar-empty", "compact"])
            .visible(false)
            .build();
        over_views.add_overlay(&empty);
        card.append(&over_views);

        let bin = adw::Bin::builder()
            .child(&card)
            .width_request(300)
            .height_request(240)
            .build();

        let bottom_slot = adw::Bin::builder()
            .halign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .build();

        let page = adw::ToolbarView::new();
        page.add_top_bar(&header_room);
        page.add_top_bar(&search_bar);
        page.set_content(Some(&bin));
        // 6 px apart: with New Event beside Today, the arrows and the
        // switch, a phone has no room for more.
        let bottom_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        bottom_slot.set_child(Some(&bottom_row));
        page.add_bottom_bar(&bottom_slot);
        page.set_reveal_bottom_bars(false);

        let popover = EventPopover::new(&card, &today_button);
        let more_list = Agenda::new();
        more_list.scrolled.set_propagate_natural_height(true);
        // A ScrolledWindow keeps its minimum width unless told to grow
        // with its rows, so a long title fell back to that minimum and
        // ellipsized after about a dozen characters. Growing with the
        // rows, up to a sensible width, lets a title use the room
        // before it ellipsizes.
        more_list.scrolled.set_propagate_natural_width(true);
        more_list.scrolled.set_min_content_width(280);
        more_list.scrolled.set_max_content_width(420);
        more_list.scrolled.set_max_content_height(360);
        let more = gtk::Popover::builder().child(&more_list.widget).build();
        more.set_parent(&card);
        let quick = Quick::new(&card);

        let view = Rc::new_cyclic(|weak: &Weak<CalendarView>| {
            let (on_date, on_change, on_grant, on_open_waiting, on_open_mail) = (
                weak.clone(),
                weak.clone(),
                weak.clone(),
                weak.clone(),
                weak.clone(),
            );
            let calendar_sidebar = CalendarSidebar::new(
                move |day| {
                    if let Some(view) = on_date.upgrade() {
                        view.go_to(day);
                    }
                },
                move |change| {
                    if let Some(view) = on_change.upgrade() {
                        view.list_changed(change);
                    }
                },
                move |account| {
                    if let Some(view) = on_grant.upgrade() {
                        (view.hooks.grant)(account);
                    }
                },
                move |account_id, calendar, id, start| {
                    if let Some(view) = on_open_waiting.upgrade() {
                        view.open(account_id, &calendar, &id, start);
                    }
                },
                move |account_id, thread_id| {
                    if let Some(view) = on_open_mail.upgrade() {
                        (view.hooks.open_mail)(account_id, thread_id);
                    }
                },
            );
            let sidebar = calendar_sidebar.widget.clone();
            let picked = weak.clone();
            let days_choices = ViewChoices::new(move |name| {
                if let Some(view) = picked.upgrade() {
                    view.pick(name);
                }
            });
            days_choices.set_names(&shown::DAY_NAMES);
            days_choices.popover.set_parent(&switch_slot);
            days_choices.popover.set_position(gtk::PositionType::Bottom);
            days_choices.popover.set_offset(0, 8);
            let picked = weak.clone();
            let view_choices = ViewChoices::new(move |name| {
                if let Some(view) = picked.upgrade() {
                    view.pick(name);
                }
            });
            view_choices.set_names(&shown::offered(false));
            view_menu.set_popover(Some(&view_choices.popover));
            CalendarView {
                page,
                sidebar,
                sidebar_button,
                assistant_toggle,
                core,
                settings: Box::new(settings),
                hooks,
                calendar_sidebar,
                title_bold,
                title_dim,
                title_week,
                today_button: today_button.clone(),
                arrows,
                previous,
                next,
                switch,
                days_button,
                days_text,
                days_choices,
                days: Cell::new(days),
                chose_days: Cell::new(false),
                view_menu,
                view_choices,
                today: Cell::new(today),
                switch_slot,
                header_room: header_room.clone(),
                bottom_row,
                header: header.clone(),
                new_slot: new_slot.clone(),
                new_event: new_event.clone(),
                new_split: new_split.clone(),
                new_types: RefCell::new(Vec::new()),
                search_bar,
                search_entry,
                views,
                empty,
                older_note,
                older_spinner,
                older_label,
                carousel,
                laid_out: pager::LaidOut::default(),
                pages: RefCell::new(Vec::new()),
                list,
                results,
                popover,
                editor_opened: Cell::new(None),
                more,
                more_list,
                quick,
                more_anchor: RefCell::new(None),
                clock_watch: RefCell::new(None),
                day: Cell::new(today),
                kind: Cell::new(kind),
                before_day: Cell::new(match kind {
                    ViewKind::Day | ViewKind::Days(_) | ViewKind::Agenda => ViewKind::Week,
                    other => other,
                }),
                narrow: Cell::new(false),
                accounts: RefCell::new(Vec::new()),
                stale: Cell::new(false),
                calendars: RefCell::new(HashMap::new()),
                hidden: RefCell::new(HashSet::new()),
                run: {
                    let ports = Rc::new(ports::Ports(weak.clone()));
                    Rc::new(CalendarRun::new(ports.clone(), ports))
                },
                switching: Cell::new(false),
                arranging: Cell::new(false),
                refocus_owed: Cell::new(false),
                holding: RefCell::new(Holding::new()),
                toast_up: RefCell::new(None),
                batch: RefCell::new(None),
                groups: RefCell::new(holding::Groups::new()),
                sync_failed: Cell::new(false),
                last_synced: Cell::new(None),
            }
        });

        let ticker = Rc::downgrade(&view);
        task_lane::set_tick(Rc::new(move |id| {
            if let Some(view) = ticker.upgrade() {
                (view.hooks.tick_task)(id);
            }
        }));
        let weak = Rc::downgrade(&view);
        new_event.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.new_event();
            }
        });
        let weak = Rc::downgrade(&view);
        new_split.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.new_event();
            }
        });
        // The split button's menu picks a type by name: "event", "focus"
        // or "away".
        let new_as = gio::SimpleAction::new("as", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(&view);
        new_as.connect_activate(move |_, target| {
            let Some(view) = weak.upgrade() else { return };
            let choice = match target.and_then(|t| t.str()) {
                Some("focus") => draft::TypeChoice::Focus,
                Some("away") => draft::TypeChoice::OutOfOffice,
                _ => draft::TypeChoice::Event,
            };
            view.new_event_as(choice);
        });
        let new_actions = gio::SimpleActionGroup::new();
        new_actions.add_action(&new_as);
        new_slot.insert_action_group("new", Some(&new_actions));
        let weak = Rc::downgrade(&view);
        view.quick.popover.connect_closed(move |_| {
            if let Some(view) = weak.upgrade() {
                view.clear_ghost();
            }
        });

        let weak = Rc::downgrade(&view);
        today_button.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.today();
            }
        });
        for (button, by) in [(&view.previous, -1), (&view.next, 1)] {
            let weak = Rc::downgrade(&view);
            button.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.step(by);
                }
            });
        }
        view.connect_switch();
        let weak = Rc::downgrade(&view);
        view.page.connect_map(move |_| {
            if let Some(view) = weak.upgrade()
                && view.stale.replace(false)
            {
                view.run.read_sidebar(true);
            }
        });
        let weak = Rc::downgrade(&view);
        view.carousel.connect_map(move |carousel| {
            // A mapped carousel is not laid out yet, and the middle page
            // needs a width.
            let Some(view) = weak.upgrade() else { return };
            let weak = weak.clone();
            view.laid_out.then(carousel, move || {
                if let Some(view) = weak.upgrade() {
                    view.center();
                }
            });
        });
        let weak = Rc::downgrade(&view);
        view.carousel.connect_unmap(move |_| {
            if let Some(view) = weak.upgrade() {
                view.laid_out.stop();
            }
        });
        let weak = Rc::downgrade(&view);
        view.carousel.connect_page_changed(move |_, index| {
            if let Some(view) = weak.upgrade() {
                view.settled_on(index);
            }
        });
        // The tints are stronger in dark mode (tint.rs), against the
        // `app-dark` class the toplevel window carries
        // (`ui::window::track_dark_class`), which reaches this page
        // whichever window it sits in.
        // Redraws in the new clock as soon as the person flips GNOME's own
        // setting, not only the next time they navigate. Kept in
        // `clock_watch` for as long as the view lives, which is what
        // keeps the watch itself alive.
        let weak = Rc::downgrade(&view);
        *view.clock_watch.borrow_mut() = crate::clock_format::watch(move || {
            if let Some(view) = weak.upgrade() {
                view.clock_format_changed();
            }
        });
        let weak = Rc::downgrade(&view);
        view.more.connect_closed(move |_| {
            let Some(view) = weak.upgrade() else { return };
            let anchor = view.more_anchor.borrow().clone();
            let back = match shown::after_popover(anchor.as_ref().is_some_and(|a| a.is_mapped())) {
                Refocus::Anchor => anchor.is_some_and(|a| a.grab_focus()),
                _ => false,
            };
            if !back {
                view.take_focus();
            }
        });
        view.connect_search();
        view.connect_lists();
        let weak = Rc::downgrade(&view);
        view.header_room.connect_change(move || {
            if let Some(view) = weak.upgrade() {
                view.show_extras();
            }
        });
        view.calendar_sidebar.set_folded(
            view.settings_with(|s| s.folded_calendar_accounts.iter().cloned().collect()),
        );

        view.calendar_sidebar
            .set_muted(view.settings_with(|s| s.muted_calendars.iter().cloned().collect()));
        view.rebuild_pages();
        view.show_range();
        view
    }

    /// The switch and the view of days' own menu: a click picks a view,
    /// and on the days already chosen opens the counts. So do Enter and
    /// Space, which click, and Alt+Down.
    fn connect_switch(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.switch.connect_active_name_notify(move |switch| {
            let Some(view) = weak.upgrade() else { return };
            if view.switching.get() {
                return;
            }
            let Some(name) = switch.active_name() else {
                return;
            };
            if name == "days" {
                view.chose_days.set(true);
                // A change with no click, such as from the keyboard's
                // arrows, must not eat the next one.
                let later = Rc::downgrade(&view);
                glib::idle_add_local_once(move || {
                    if let Some(view) = later.upgrade() {
                        view.chose_days.set(false);
                    }
                });
                view.set_kind(ViewKind::Days(view.days.get()));
            } else {
                view.pick(&name);
            }
        });
        if let Some(button) = self.days_button.downcast_ref::<gtk::Button>() {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                let Some(view) = weak.upgrade() else { return };
                if !view.chose_days.replace(false) && view.active_toggle() == "days" {
                    view.open_days_menu();
                }
            });
        }
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let alt_down = key == gdk::Key::Down && modifiers.contains(gdk::ModifierType::ALT_MASK);
            match weak.upgrade() {
                Some(view) if alt_down && view.active_toggle() == "days" => {
                    view.open_days_menu();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.days_button.add_controller(keys);
        let weak = Rc::downgrade(self);
        self.days_choices.popover.connect_closed(move |_| {
            if let Some(view) = weak.upgrade()
                && view.days_button.is_mapped()
            {
                view.days_button.grab_focus();
            }
        });
    }

    /// Shows the menu of counts under the view of days' toggle.
    fn open_days_menu(&self) {
        let Some(bounds) = self.days_button.compute_bounds(&self.switch_slot) else {
            return;
        };
        self.days_choices
            .popover
            .set_pointing_to(Some(&gdk::Rectangle::new(
                bounds.x() as i32,
                bounds.y() as i32,
                bounds.width() as i32,
                bounds.height() as i32,
            )));
        let _ = safe_popup(&self.days_choices.popover);
    }

    /// Shows the view an entry of either menu names.
    fn pick(self: &Rc<Self>, name: &str) {
        if let Some(kind) = shown::kind_for(name, self.before_day.get()) {
            self.set_kind(kind);
        }
    }

    /// Moves a view of days that starts on today to the new today once the
    /// date changes. It waits while the person is in the middle of
    /// something, and leaves a view they moved elsewhere.
    pub(super) fn date_turned(self: &Rc<Self>, today: NaiveDate) {
        let was = self.today.get();
        if today == was || self.busy() {
            return;
        }
        self.today.set(today);
        if matches!(self.kind.get(), ViewKind::Days(_)) && self.day.get() == was {
            self.go_to(today);
        }
    }

    /// Whether a drag, the editor, quick create or a popover is open, or
    /// the person is typing in a field.
    fn busy(&self) -> bool {
        !crate::ui::letters_free(self.page.root())
            || [
                &self.more,
                &self.quick.popover,
                &self.days_choices.popover,
                &self.view_choices.popover,
            ]
            .iter()
            .any(|popover| popover.is_visible())
            || self.popover.is_open()
            || self.pages.borrow().iter().any(|page| {
                matches!(&*page.view.borrow(), PageView::Grid(grid)
                    if grid.grid.is_moving() || grid.strip.is_moving())
            })
    }

    /// Reads the calendars and the ranges on screen again, as after the
    /// copy changed. A hidden calendar reads only what shows beside the
    /// mail, the count of events waiting for an answer, and the rest when
    /// it next shows.
    pub fn reload(self: &Rc<Self>) {
        // A computer that changed zone while this ran expands repeats in
        // the zone it is in now.
        mailrs_domain::calendar::local::refresh();
        if self.page.is_mapped() {
            self.run.reload();
        } else {
            self.stale.set(true);
            self.run.refresh_waiting();
        }
    }

    /// Redraws the grids and the mini month after the week start or
    /// time format changes, so an open calendar reflects it
    /// at once rather than at the next navigation.
    pub fn preferences_changed(self: &Rc<Self>) {
        self.calendar_sidebar.week_start_changed();
        self.calendar_sidebar
            .set_birthdays(self.settings_with(|s| s.show_contact_birthdays));
        self.calendar_sidebar.set_tasks(
            self.settings_with(|s| s.tasks_enabled),
            self.settings_with(|s| s.show_tasks_in_calendar),
        );
        self.rebuild_pages();
        self.show_range();
        self.run.fill_all();
        self.run.read_sidebar(true);
        self.run.search(self.search_entry.text().trim());
    }

    /// Redraws everything that shows a time after GNOME's clock format
    /// changes: the header, the grids' hour labels, which a grid builds
    /// once, and the times on the cards and in the list, which come from
    /// the last fill.
    fn clock_format_changed(self: &Rc<Self>) {
        self.rebuild_pages();
        self.show_range();
        self.run.fill_all();
    }

    /// The Refresh action: starts a calendar sync for every account,
    /// unless one it started is still running.
    pub fn refresh_now(self: &Rc<Self>) {
        self.run.refresh_now();
    }

    /// What `App::refresh_calendars` calls once its pass over every
    /// account ends, whatever it found, so the next press can start
    /// another one.
    pub fn refresh_done(&self) {
        self.run.refresh_done();
    }

    /// What a calendar sync attempt found, for the offline line: `ok`
    /// clears any earlier failure and remembers when it succeeded; a
    /// failure marks the last attempt as failed without losing the
    /// earlier time.
    pub fn synced(&self, ok: bool) {
        self.sync_failed.set(!ok);
        if ok {
            self.last_synced.set(Some(chrono::Local::now().time()));
        }
        self.show_offline_line();
    }

    /// Redraws the offline line after the computer's own network state
    /// changes, without waiting for the next sync attempt.
    pub fn network_changed(&self) {
        self.show_offline_line();
    }

    /// Says `text` in a toast.
    fn say(&self, text: &str) {
        (self.hooks.toast)(
            adw::Toast::builder()
                .title(crate::ui::window::toast_title(text))
                .timeout(4)
                .build(),
        );
    }

    /// Asks for the permission what the person did needs.
    fn needs(&self, permission: Permission, account_id: AccountId) {
        (self.hooks.ask_permission)(account_id, permission);
    }

    /// Shows or hides "Offline, last updated 14:32" under the mini
    /// month: nothing while the account is online and its last sync
    /// succeeded, [`words::offline_line`] decides the rest.
    fn show_offline_line(&self) {
        let last = self
            .last_synced
            .get()
            .map(mailrs_client::clock_format::time_text);
        let text =
            words::offline_line(self.core.network(), self.sync_failed.get(), last.as_deref());
        self.calendar_sidebar.set_offline_line(text.as_deref());
    }

    /// Reads "Waiting for your answer" again, and nothing else: after an
    /// invitation's message is saved, which may give a card its "Open
    /// mail" door, and after an answer. It leaves the pages and the
    /// open popover alone, so it can run while the view opens an event.
    pub fn refresh_waiting(self: &Rc<Self>) {
        self.run.refresh_waiting();
    }

    /// Moves the view to the range around `day`.
    pub fn go_to(self: &Rc<Self>, day: NaiveDate) {
        self.day.set(day);
        self.place_ranges();
        self.show_range();
        self.run.range_moved();
    }

    /// The start of what the view shows now, which the copy has to reach:
    /// the range's first day, or for the list its first day.
    fn wanted_from(&self) -> EpochMillis {
        let day = match self.showing() {
            Showing::Agenda => range::agenda_window(self.day.get()).0,
            _ => {
                return Range::around(self.effective_kind(), self.day.get())
                    .span(&chrono::Local)
                    .0;
            }
        };
        day_span(day, day).0
    }

    /// Shows a day, a week or a month, around the day the view is on.
    pub fn set_kind(self: &Rc<Self>, kind: ViewKind) {
        if matches!(kind, ViewKind::Week | ViewKind::Month) {
            self.before_day.set(kind);
        }
        if kind == self.kind.get() {
            self.show_range();
            return;
        }
        if let ViewKind::Days(count) = kind {
            self.days.set(count);
            // Picked from another view it starts today; a new count keeps
            // the first day.
            if !matches!(self.kind.get(), ViewKind::Days(_)) {
                self.day.set(chrono::Local::now().date_naive());
            }
        }
        self.kind.set(kind);
        (self.hooks.change)(Change::CalendarView(kind));
        self.rebuild_pages();
        self.show_range();
        self.run.fill_all();
        self.run.reach_current();
        // The mini month's band follows the grid: a week, a month, or
        // none for a single day.
        self.run.read_sidebar(false);
    }

    pub fn today(self: &Rc<Self>) {
        self.go_to(chrono::Local::now().date_naive());
    }

    /// A small date picker, for G: jumps to the day chosen and closes.
    pub fn go_to_date(self: &Rc<Self>) {
        let picker = gtk::Calendar::new();
        crate::ui::set_calendar_date(&picker, &editor::day_to_glib(self.day.get()));
        crate::ui::name(&picker, &gettext("Go to date"));
        let popover = crate::ui::passing_popover(&self.today_button, &picker);
        let weak = Rc::downgrade(self);
        let closing = popover.clone();
        picker.connect_day_selected(move |picker| {
            let Some(this) = weak.upgrade() else { return };
            let picked = picker.date();
            if let Some(day) = NaiveDate::from_ymd_opt(
                picked.year(),
                picked.month() as u32,
                picked.day_of_month() as u32,
            ) {
                this.go_to(day);
            }
            closing.popdown();
        });
        let _ = safe_popup(&popover);
    }

    /// Moves `by` ranges forward, or back when negative. One step slides
    /// the carousel to its neighbour page along the same spring a swipe
    /// settles with; the page change then brings the pages round.
    pub fn step(self: &Rc<Self>, by: i32) {
        if self.showing() == Showing::Agenda {
            self.go_to(shown::stepped(ViewKind::Month, self.day.get(), by));
            return;
        }
        let target = match by {
            1 => self.pages.borrow().get(2).map(|p| p.holder.clone()),
            -1 => self.pages.borrow().first().map(|p| p.holder.clone()),
            _ => None,
        };
        match target {
            Some(holder) => self.carousel.scroll_to(&holder, true),
            None => self.go_to(shown::stepped(self.effective_kind(), self.day.get(), by)),
        }
    }

    /// Goes to the day `start` falls on and opens that occurrence's
    /// popover once the range has drawn, as the toast about a change the
    /// provider turned down does. `start` is the occurrence's own start,
    /// not the series' first one: an invitation to next Tuesday's design
    /// review names that Tuesday, not the series' beginning. Nothing
    /// happens when the store no longer has the event.
    pub fn open(
        self: &Rc<Self>,
        account_id: AccountId,
        calendar: &str,
        id: &str,
        start: EpochMillis,
    ) {
        self.run
            .open((account_id, calendar.to_string(), id.to_string()), start);
    }

    /// Answers the window's narrow breakpoint: a list in place of Week
    /// and Month, and the view switch in a bar at the bottom where the
    /// header has no room for it.
    pub fn set_narrow(self: &Rc<Self>, narrow: bool) {
        if narrow == self.narrow.get() {
            return;
        }
        self.narrow.set(narrow);
        // A phone's header keeps its title, Search and the window's
        // buttons; Today, the arrows and New Event go down beside the
        // switch.
        let layout = crate::ui::narrow_header::header_layout(narrow);
        if narrow {
            // The drop-down stands for the switch down there, which a
            // phone has no room for.
            self.switch_slot.remove(&self.view_menu);
            self.header.remove(&self.today_button);
            self.header.remove(&self.arrows);
            self.bottom_row.append(&self.today_button);
            self.bottom_row.append(&self.arrows);
            self.bottom_row.append(&self.view_menu);
            if layout.new_below {
                self.header.remove(&self.new_slot);
                self.bottom_row.append(&self.new_slot);
            }
        } else {
            for widget in [
                self.today_button.upcast_ref::<gtk::Widget>(),
                self.arrows.upcast_ref(),
                self.view_menu.upcast_ref(),
            ] {
                self.bottom_row.remove(widget);
            }
            self.switch_slot.append(&self.view_menu);
            self.header.pack_start(&self.today_button);
            self.header.pack_start(&self.arrows);
            if self
                .new_slot
                .parent()
                .is_some_and(|p| p == *self.bottom_row.upcast_ref::<gtk::Widget>())
            {
                // New Event goes back between the switch and Search, so
                // the switch comes off and follows it.
                self.bottom_row.remove(&self.new_slot);
                self.header.remove(&self.switch_slot);
                self.header.pack_end(&self.new_slot);
                self.header.pack_end(&self.switch_slot);
            }
        }
        self.switch_slot.set_visible(!narrow);
        self.header_room.want(Extra::Switch, !narrow);
        self.page.set_reveal_bottom_bars(narrow);
        match narrow {
            true => self.page.add_css_class("calendar-narrow"),
            false => self.page.remove_css_class("calendar-narrow"),
        }
        self.days_choices.popover.popdown();
        self.view_choices.set_names(&shown::offered(narrow));
        // In the bottom bar it opens upward, keeping the button's own
        // down arrow.
        self.view_choices.popover.set_position(match narrow {
            true => gtk::PositionType::Top,
            false => gtk::PositionType::Bottom,
        });
        self.show_range();
        self.show_extras();
        match self.showing() {
            Showing::Agenda => self.run.fill_list(),
            // Narrow columns stack their headings.
            Showing::Days(_) => self.run.fill_all(),
            _ => {}
        }
        self.run.reach_current();
    }

    /// Puts the focus in the page, on Today, so the calendar's keys
    /// answer after the window switches to it.
    pub fn take_focus(&self) {
        self.today_button.grab_focus();
    }

    /// The narrowest the calendar can go, the header with its extras
    /// gone or the card with the view it shows, whichever is wider, and
    /// then the window's buttons in the header (`ui::header_least`).
    pub fn least_width(&self) -> (i32, i32) {
        let (header, buttons) = crate::ui::header_least(&self.header_room);
        let card = self
            .page
            .content()
            .map_or(0, |c| c.measure(gtk::Orientation::Horizontal, -1).0);
        (header.max(card), buttons)
    }

    /// Opens the search and puts the cursor in it.
    pub fn focus_search(&self) {
        self.search_bar.set_search_mode(true);
        self.search_entry.grab_focus();
    }

    /// The accounts the calendar reads, read again whenever the window
    /// reads its accounts, which it does when one starts: an account's
    /// reason line, such as a provider with no calendar yet, arrives
    /// then. A Gmail account with no calendar token says "Not connected"
    /// and offers Connect instead of a reason.
    pub fn set_accounts(self: &Rc<Self>, accounts: Vec<CalendarAccount>) {
        self.accounts.replace(accounts);
        self.show_empty();
        self.reload();
    }

    /// Fills the page that stands in for the grid while no account
    /// reaches a calendar, or hides it.
    fn show_empty(self: &Rc<Self>) {
        let page = sidebar::empty_page(&self.accounts.borrow());
        self.empty.set_visible(page.is_some());
        let Some(page) = page else { return };
        self.empty.set_title(&page.title);
        self.empty.set_description(Some(&page.body));
        let buttons = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        let button = |label: String, suggested: bool| {
            let button = gtk::Button::builder()
                .label(label)
                .css_classes(["pill"])
                .build();
            if suggested {
                button.add_css_class("suggested-action");
            }
            buttons.append(&button);
            button
        };
        for offer in page.connect {
            let hooks = Rc::downgrade(self);
            button(offer.title, true).connect_clicked(move |_| {
                if let Some(view) = hooks.upgrade() {
                    (view.hooks.grant)(offer.account);
                }
            });
        }
        let weak = Rc::downgrade(self);
        button(page.link, page.link_suggested).connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.list_changed(ListChange::Link);
            }
        });
        let weak = Rc::downgrade(self);
        button(page.add, false).connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                (view.hooks.add_calendar)();
            }
        });
        self.empty.set_child(Some(&buttons));
    }

    /// What `read` makes of the preferences, without copying them all.
    fn settings_with<R>(&self, read: impl FnOnce(&Settings) -> R) -> R {
        let (mut read, mut out) = (Some(read), None);
        (self.settings)(&mut |s| out = read.take().map(|read| read(s)));
        out.expect("the settings source calls back once")
    }

    /// What the view shows now.
    fn showing(&self) -> Showing {
        shown::showing(self.kind.get(), self.narrow.get())
    }

    /// The name of the switch entry that marks what is on screen.
    fn active_toggle(&self) -> &'static str {
        shown::active_toggle(self.kind.get(), self.narrow.get())
    }

    /// The grid actually on screen: the kind the person picked, unless
    /// the breakpoint replaced it. The narrow agenda draws Month's grid
    /// behind its own page (unused while the agenda is on screen, but
    /// built all the same). Every page built from the current range, and anything
    /// that steps by or matches against it, follows this rather than the
    /// raw [`kind`](Self::kind), so what such code does lines up with
    /// what the reader sees.
    fn effective_kind(&self) -> ViewKind {
        match self.showing() {
            Showing::Day => ViewKind::Day,
            Showing::Week => ViewKind::Week,
            Showing::Days(count) => ViewKind::Days(count),
            Showing::Month | Showing::Agenda => ViewKind::Month,
        }
    }

    fn account_ids(&self) -> Vec<AccountId> {
        self.accounts
            .borrow()
            .iter()
            .map(|(a, _, _)| a.id)
            .collect()
    }

    /// The page the run knows by `id`, while the carousel holds it.
    fn page_by_id(&self, id: PageId) -> Option<Rc<Page>> {
        self.pages
            .borrow()
            .iter()
            .find(|page| page.id == id)
            .cloned()
    }

    // ---- The header -----------------------------------------------------

    /// Puts the count on the view of days' toggle, and in the name a
    /// screen reader says.
    fn show_days_toggle(&self) {
        let count = self.days.get();
        self.days_text.set_label(&shown::days_label(count));
        // The group names each button by its content, which GTK reads
        // before a label set here.
        self.days_button
            .reset_relation(gtk::AccessibleRelation::LabelledBy);
        self.days_button.update_property(&[
            gtk::accessible::Property::Label(&fill_plural(
                "{count} Day, opens a menu",
                "{count} Days, opens a menu",
                usize::from(count),
                &[("count", &count.to_string())],
            )),
            gtk::accessible::Property::HasPopup(true),
        ]);
    }

    /// Shows the header's extras it has room for and hides the rest.
    fn show_extras(&self) {
        let room = &self.header_room;
        // A phone drops the year and the week whatever the room.
        let subtitle = crate::ui::narrow_header::header_layout(self.narrow.get()).subtitle;
        self.title_dim
            .set_visible(subtitle && room.keeps(Extra::Year));
        self.title_week.set_visible(
            subtitle && !self.title_week.label().is_empty() && room.keeps(Extra::Week),
        );
        let whole = room.keeps(Extra::Switch);
        self.switch.set_visible(whole);
        self.view_menu.set_visible(!whole || self.narrow.get());
        if !whole {
            self.days_choices.popover.popdown();
        }
    }

    /// Brings the header and the visible view in line with the range.
    fn show_range(&self) {
        let showing = self.showing();
        self.switching.set(true);
        self.switch.set_active_name(Some(self.active_toggle()));
        self.switching.set(false);
        let choice = shown::choice_name(self.kind.get(), self.narrow.get());
        self.days_choices.mark(choice);
        self.view_choices.mark(choice);
        self.view_menu.set_label(&shown::toggle_label(choice));
        self.show_days_toggle();
        // The list names its month the way a month's title does. So does
        // a narrow window's Day, whose heading under the header already
        // names the day.
        let titled = match (showing, self.narrow.get()) {
            (Showing::Day, true) => ViewKind::Month,
            _ => self.effective_kind(),
        };
        let range = Range::around(titled, self.day.get());
        let (bold, dim, week) = range.title();
        self.title_bold.set_label(&bold);
        self.title_dim.set_label(&dim);
        self.title_week.set_label(&week);
        self.header_room.want(Extra::Week, !week.is_empty());
        self.show_extras();
        let (back, forward) = shown::arrow_names(showing);
        crate::ui::name(&self.previous, &back);
        crate::ui::name(&self.next, &forward);
        self.previous.set_tooltip_text(Some(&back));
        self.next.set_tooltip_text(Some(&forward));
        // The list loads its earlier days as it scrolls, so it has no
        // arrows of its own.
        self.arrows.set_visible(showing != Showing::Agenda);
        if !self.search_open() {
            self.views.set_visible_child_name(match showing {
                Showing::Agenda => "list",
                _ => "grid",
            });
        }
    }

    // ---- The pages ------------------------------------------------------

    /// Builds the three pages for the current kind, around the current
    /// day. A page's widgets go when it is replaced, so at most three
    /// ranges' worth of blocks exist at a time.
    fn rebuild_pages(self: &Rc<Self>) {
        self.popover.hide();
        self.more.popdown();
        self.quick.hide();
        self.clear_ghost();
        let had_focus = self.pages.borrow().iter().any(|p| self.holds_focus(p));
        if had_focus {
            self.refocus_owed.set(true);
        }
        self.arranging.set(true);
        let old: Vec<Rc<Page>> = self.pages.replace(Vec::new());
        self.run.forget_pages(old.iter().map(|page| page.id));
        let current = Range::around(self.effective_kind(), self.day.get());
        let ranges = [current.previous(), current, current.next()];
        let views = ranges.map(|_| self.page_view());
        let holders = pager::show_views(
            &self.carousel,
            old.iter().map(|page| page.holder.clone()).collect(),
            views.each_ref().map(PageView::widget),
        );
        let pages: Vec<Rc<Page>> = holders
            .into_iter()
            .zip(ranges)
            .zip(views)
            .map(|((holder, range), view)| {
                Rc::new(Page {
                    id: self.run.new_page(),
                    holder,
                    range: Cell::new(range),
                    view: RefCell::new(view),
                })
            })
            .collect();
        self.pages.replace(pages);
        self.arranging.set(false);
        self.mark_reachable();
    }

    /// Lets Tab and a screen reader into the middle page only: the pages
    /// either side are off screen until a swipe brings one in.
    fn mark_reachable(&self) {
        for (position, page) in self.pages.borrow().iter().enumerate() {
            let reachable = shown::reachable(position);
            page.holder.set_can_focus(reachable);
            page.holder
                .upcast_ref::<gtk::Widget>()
                .update_state(&[gtk::accessible::State::Hidden(!reachable)]);
        }
    }

    /// Whether the keyboard focus is somewhere inside `page`.
    fn holds_focus(&self, page: &Page) -> bool {
        self.page
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&page.holder))
    }

    /// Clears the ghost span quick create's popover marks, on whichever
    /// page is on screen: the only one it can be showing on.
    fn clear_ghost(&self) {
        self.show_ghost(None);
    }

    /// Marks `span` on the time grid now on screen with a ghost card, or
    /// takes the ghost away.
    fn show_ghost(&self, span: Option<(EpochMillis, EpochMillis)>) {
        if let Some(page) = self.pages.borrow().get(1)
            && let PageView::Grid(grid) = &*page.view.borrow()
        {
            grid.grid.show_ghost(span);
        }
    }

    /// Puts the focus on `key`'s block in `page` when it has one, else
    /// wherever [`shown::refocus`] sends focus the page took away.
    fn refocus(&self, page: &Page, key: Option<EventKey>) {
        let view = page.view.borrow();
        if let Some(block) = key.and_then(|key| view.block_of(&key)) {
            block.grab_focus();
            return;
        }
        let first = view.first_block();
        match (shown::refocus(true, first.is_some()), first) {
            (Some(Refocus::FirstEvent), Some(first)) => {
                first.grab_focus();
            }
            (Some(_), _) => self.take_focus(),
            (None, _) => {}
        }
    }

    /// Puts the carousel on its middle page, the range on screen.
    fn center(&self) {
        let middle = self.pages.borrow().get(1).map(|p| p.holder.clone());
        if let Some(middle) = middle {
            self.arranging.set(true);
            self.carousel.scroll_to(&middle, false);
            self.arranging.set(false);
        }
    }

    /// Gives the three pages the ranges around the current day, without
    /// building their widgets again.
    fn place_ranges(self: &Rc<Self>) {
        self.popover.hide();
        self.more.popdown();
        self.quick.hide();
        self.clear_ghost();
        let current = Range::around(self.effective_kind(), self.day.get());
        let pages = self.pages.borrow().clone();
        for (page, range) in pages
            .iter()
            .zip([current.previous(), current, current.next()])
        {
            page.range.set(range);
        }
        if let Some(middle) = pages.get(1) {
            self.arranging.set(true);
            self.carousel.scroll_to(&middle.holder, false);
            self.arranging.set(false);
        }
    }

    // ---- Moving events ---------------------------------------------------

    /// A drag, or a run of keyboard nudges once the keyboard rests, moved
    /// or resized `o`, in the time grid, the all-day row or Month, to
    /// `landing`, which may also make it all-day or timed. The move is
    /// confirmed first, in one dialog that also asks which occurrences of
    /// a series it covers and whether the guests get an update. The write
    /// goes through the draft, so a weekly series moved to another day
    /// moves its day in the rule. The card stays where it landed until
    /// the write is held; a Cancel or a failed write runs `spring_back`,
    /// which the view the drag happened in hands over holding that view
    /// weakly, so it acts only while the view is still on screen.
    pub(super) fn moved(
        self: &Rc<Self>,
        spring_back: Rc<dyn Fn()>,
        o: &Occurrence,
        landing: drag::Landing,
    ) {
        let this = Rc::clone(self);
        let o = o.clone();
        glib::spawn_future_local(async move {
            let rules = this.series_rules(&o).await;
            let changing = changes::moving(&o, &rules, landing, draft::local_zone());
            match this.run.change(changing).await {
                // A drop from the all-day row marked its hour in the grid,
                // which a refill keeps for quick create.
                Outcome::Done => this.clear_ghost(),
                Outcome::Canceled | Outcome::NeedsPermission | Outcome::Failed => spring_back(),
            }
        });
    }

    /// What the person chose about `change`: the calendar copy's question
    /// shown over the page about `shown`, with `when` naming a new time,
    /// or what the copy settles on when nothing needs asking. `None` for
    /// Cancel.
    async fn choose(
        &self,
        account_id: AccountId,
        change: &EventChange,
        shown: &Event,
        when: Option<&str>,
    ) -> Result<Option<scope::Answer>, SyncError> {
        Ok(
            match self.core.calendar_copy().ask_before(account_id, change)? {
                Ask::Question(question) => scope::ask(&self.page, &question, shown, when).await,
                Ask::Settled(choice) => Some(choice.into()),
            },
        )
    }

    /// The rules of the series `o` belongs to: its own, or for a changed
    /// occurrence the series row's.
    pub(super) async fn series_rules(&self, o: &Occurrence) -> Vec<String> {
        CoreCalendar(Rc::clone(&self.core)).series_rules(o).await
    }

    /// Whether a drag may move `o`: its calendar must be one the
    /// account can write to, the account must offer a calendar and not
    /// have withheld it, and the event itself must allow it (not a
    /// guest's own event, not on its way out).
    fn can_move(&self, o: &Occurrence) -> bool {
        let access = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .map_or(Access::Reader, |c| c.access);
        let (offers, withheld) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == o.account_id)
            .map_or((false, true), |(_, offers, withheld)| {
                (offers.calendar, withheld.calendar)
            });
        drag::can_move(o, access, offers, withheld)
    }

    /// A page's widgets for the grid actually on screen.
    fn page_view(self: &Rc<Self>) -> PageView {
        match self.effective_kind() {
            ViewKind::Month | ViewKind::Agenda => {
                let month = MonthGrid::new();
                let weak = Rc::downgrade(self);
                month.connect_day_activated(move |day| {
                    if let Some(view) = weak.upgrade() {
                        view.open_day(day);
                    }
                });
                let weak = Rc::downgrade(self);
                month.connect_day_clicked(move |day| {
                    if let Some(view) = weak.upgrade() {
                        view.quick_create_on_day(day);
                    }
                });
                let weak = Rc::downgrade(self);
                month.connect_event_activated(move |_, o, anchor| {
                    if let Some(view) = weak.upgrade() {
                        view.show_event(anchor, o);
                    }
                });
                let weak = Rc::downgrade(self);
                month.connect_event_edited(move |month, o| {
                    if let Some(view) = weak.upgrade() {
                        view.edit_or_show(o, month.block_at(&key_of(o), o.start).as_ref());
                    }
                });
                let weak = Rc::downgrade(self);
                month.connect_more_clicked(move |_, day, anchor| {
                    if let Some(view) = weak.upgrade() {
                        view.show_more(anchor, day);
                    }
                });
                let weak = Rc::downgrade(self);
                let month_weak = Rc::downgrade(&month);
                month.connect_moved(move |_, o, landing| {
                    let Some(view) = weak.upgrade() else { return };
                    let month = month_weak.clone();
                    let spring_back = Rc::new(move || {
                        if let Some(month) = month.upgrade() {
                            month.spring_back();
                        }
                    });
                    view.moved(spring_back, o, landing);
                });
                let weak = Rc::downgrade(self);
                month.set_can_move(move |o| weak.upgrade().is_some_and(|view| view.can_move(o)));
                let carousel = self.carousel.clone();
                month.connect_carousel_interactive(move |on| carousel.set_interactive(on));
                PageView::Month(month)
            }
            ViewKind::Day | ViewKind::Week | ViewKind::Days(_) => PageView::Grid(self.grid_page()),
        }
    }

    fn grid_page(self: &Rc<Self>) -> GridPage {
        let headings = headings::DayHeadings::new();
        headings.set_margin_start(GUTTER as i32);
        headings.set_margin_top(11);
        headings.set_margin_bottom(10);
        let strip = AllDayStrip::new();
        crate::ui::name(&strip, &gettext("All-day events"));
        let all_day = gtk::Label::builder()
            .label(gettext("All-day"))
            .css_classes(["all-day-label"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .xalign(1.0)
            .width_request(GUTTER as i32 - 10)
            .can_target(false)
            .build();
        let strip_row = gtk::Overlay::builder().child(&strip).build();
        strip_row.add_overlay(&all_day);
        let tasks = task_lane::TaskLane::new(GUTTER as i32);
        let grid = TimeGrid::new();
        let weak = Rc::downgrade(self);
        grid.connect_minute(move || {
            let weak = weak.clone();
            // The grid also ticks while GTK maps it, too early to move.
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade() {
                    view.date_turned(chrono::Local::now().date_naive());
                }
            });
        });
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .css_classes(["time-scroller"])
            .child(&grid)
            .build();
        let label_edge = grid.clone();
        scroller
            .vadjustment()
            .connect_value_changed(move |a| label_edge.set_view(a.value(), a.page_size()));
        let label_edge = grid.clone();
        scroller
            .vadjustment()
            .connect_changed(move |a| label_edge.set_view(a.value(), a.page_size()));
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        root.append(&headings);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&tasks.root);
        root.append(&tasks.rule);
        root.append(&strip_row);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&scroller);
        // A desktop with overlay scrollbars off, as Cinnamon ships, gives
        // the grid a scrollbar of its own width, which the headings and
        // the all-day strip above it lack. Their columns would then sit a
        // scrollbar's width wide of the grid's, so they keep that width
        // free at their end. The horizontal adjustment's page is the
        // grid's width, set at every allocation, and the scrolled window
        // keeps the rest. (The bar's own `visible` never changes: the
        // scrolled window shows and hides it as a child.)
        let keep_columns = {
            let (scroller, headings, strip_row, lane) = (
                scroller.downgrade(),
                headings.clone(),
                strip_row.clone(),
                tasks.root.clone(),
            );
            move |page: &gtk::Adjustment| {
                let Some(scroller) = scroller.upgrade() else {
                    return;
                };
                let bar = (f64::from(scroller.width()) - page.page_size()).round() as i32;
                headings.set_margin_end(bar.max(0));
                strip_row.set_margin_end(bar.max(0));
                lane.set_margin_end(bar.max(0));
            }
        };
        scroller.hadjustment().connect_changed(keep_columns);

        let weak = Rc::downgrade(self);
        grid.connect_event_activated(move |_, o, anchor| {
            if let Some(view) = weak.upgrade() {
                view.show_event(anchor, o);
            }
        });
        let weak = Rc::downgrade(self);
        grid.connect_event_edited(move |grid, o| {
            if let Some(view) = weak.upgrade() {
                view.edit_or_show(o, grid.block_at(&key_of(o), o.start).as_ref());
            }
        });
        let weak = Rc::downgrade(self);
        grid.connect_more_clicked(move |_, hidden, anchor| {
            if let Some(view) = weak.upgrade() {
                view.show_more(anchor, hidden);
            }
        });
        let weak = Rc::downgrade(self);
        strip.connect_event_activated(move |_, o, anchor| {
            if let Some(view) = weak.upgrade() {
                view.show_event(anchor, o);
            }
        });
        let weak = Rc::downgrade(self);
        strip.connect_event_edited(move |strip, o| {
            if let Some(view) = weak.upgrade() {
                view.edit_or_show(o, strip.block_at(&key_of(o), o.start).as_ref());
            }
        });
        let weak = Rc::downgrade(self);
        strip.connect_more_clicked(move |_, hidden, anchor| {
            if let Some(view) = weak.upgrade() {
                view.show_more(anchor, hidden);
            }
        });
        let weak = Rc::downgrade(self);
        grid.connect_moved(move |grid, o, landing| {
            if let Some(view) = weak.upgrade() {
                let grid = grid.downgrade();
                let spring_back = Rc::new(move || {
                    if let Some(grid) = grid.upgrade() {
                        grid.spring_back();
                    }
                });
                view.moved(spring_back, o, landing);
            }
        });
        let weak = Rc::downgrade(self);
        grid.connect_selected(move |start, end| {
            if let Some(view) = weak.upgrade() {
                view.quick_create_at(start, end);
            }
        });
        let weak = Rc::downgrade(self);
        strip.connect_moved(move |strip, o, landing| {
            if let Some(view) = weak.upgrade() {
                let strip = strip.downgrade();
                let spring_back = Rc::new(move || {
                    if let Some(strip) = strip.upgrade() {
                        strip.spring_back();
                    }
                });
                view.moved(spring_back, o, landing);
            }
        });
        grid.set_strip(&strip);
        let weak = Rc::downgrade(self);
        strip.set_can_move(move |o| weak.upgrade().is_some_and(|view| view.can_move(o)));
        let weak = Rc::downgrade(self);
        grid.set_can_move(move |o| weak.upgrade().is_some_and(|view| view.can_move(o)));
        let weak = Rc::downgrade(self);
        grid.set_can_select(move || {
            weak.upgrade()
                .is_some_and(|view| !view.writable().is_empty())
        });
        let carousel = self.carousel.clone();
        grid.connect_carousel_interactive(move |on| carousel.set_interactive(on));
        let carousel = self.carousel.clone();
        strip.connect_carousel_interactive(move |on| carousel.set_interactive(on));
        let (open, tick) = (Rc::downgrade(self), Rc::downgrade(self));
        let doors = Rc::new(task_lane::Doors {
            open: Box::new(move |id| {
                if let Some(view) = open.upgrade() {
                    (view.hooks.open_task)(id);
                }
            }),
            tick: Box::new(move |id| {
                if let Some(view) = tick.upgrade() {
                    (view.hooks.tick_task)(id);
                }
            }),
        });
        GridPage {
            root,
            headings,
            tasks,
            doors,
            strip,
            scroller,
            grid,
        }
    }

    /// The carousel came to rest on page `index`. The middle page is the
    /// range on screen; landing on either end moves the day, and the page
    /// furthest away goes round to the other end for the next range.
    fn settled_on(self: &Rc<Self>, index: u32) {
        let pages = self.pages.borrow().clone();
        // A carousel with no width, off screen or not laid out yet, reports
        // its first page; it comes to rest on the middle once it has one.
        if self.arranging.get() || pages.len() != 3 || !pager::rests(&self.carousel) {
            return;
        }
        // Which of the view's pages the carousel landed on, by widget:
        // the index alone says nothing once pages have been reordered.
        let Some(landed) = (index < self.carousel.n_pages()).then(|| self.carousel.nth_page(index))
        else {
            return;
        };
        let by = if landed == pages[0].holder.clone().upcast::<gtk::Widget>() {
            -1
        } else if landed == pages[2].holder.clone().upcast::<gtk::Widget>() {
            1
        } else {
            return;
        };
        self.popover.hide();
        self.more.popdown();
        self.quick.hide();
        self.clear_ghost();
        let had_focus = self.holds_focus(&pages[1]);
        let arrived = &pages[if by < 0 { 0 } else { 2 }];
        self.day
            .set(shown::stepped(self.effective_kind(), self.day.get(), by));
        // Keep the day inside the range the carousel landed on, which a
        // month step with a clamped date can otherwise miss.
        let range = arrived.range.get();
        if !(range.first..range.first + Days::new(u64::from(range.days))).contains(&self.day.get())
        {
            self.day.set(match range.kind {
                ViewKind::Month => range.month(),
                _ => range.first,
            });
        }
        self.arranging.set(true);
        let order = shown::after_step(by);
        let reordered: Vec<Rc<Page>> = order.iter().map(|&old| Rc::clone(&pages[old])).collect();
        let recycled = Rc::clone(&reordered[if by < 0 { 0 } else { 2 }]);
        match by {
            1 => {
                self.carousel.reorder(&recycled.holder, -1);
                recycled.range.set(range.next());
            }
            _ => {
                self.carousel.reorder(&recycled.holder, 0);
                recycled.range.set(range.previous());
            }
        }
        self.pages.replace(reordered);
        self.carousel
            .scroll_to(&self.pages.borrow()[1].holder, false);
        self.arranging.set(false);
        self.mark_reachable();
        if had_focus {
            let middle = Rc::clone(&self.pages.borrow()[1]);
            let has_event = middle.view.borrow().first_block().is_some();
            if shown::owed_after_step(had_focus, has_event) {
                // The middle page's read has not answered yet: leave the
                // focus where it is rather than sending it to Today, and
                // `show_page` moves it once the read comes back.
                self.refocus_owed.set(true);
            } else {
                self.refocus(&middle, None);
            }
        }
        self.run.fill(recycled.id);
        self.show_range();
        self.run.read_sidebar(false);
        self.run.reach_current();
    }

    /// Draws `found` on `page`, keeping the keyboard focus on the event
    /// that had it. The run scrolls the hours and opens a popover after.
    fn draw_page(self: &Rc<Self>, page: &Rc<Page>, found: Vec<Occurrence>) {
        let (show_declined, working_hours) =
            self.settings_with(|s| (s.show_declined_events, s.working_hours));
        let pending = self.run.pending();
        let range = page.range.get();
        let days: Vec<NaiveDate> = (0..range.days)
            .map(|i| range.first + Days::new(u64::from(i)))
            .collect();
        // Working locations leave `found` below, so their words under each
        // day's heading come from the whole read.
        let places = kinds::workplaces(&found, &days, &chrono::Local);
        let found: Vec<Occurrence> = found
            .into_iter()
            .filter(|o| shown::keep(o, show_declined, pending.as_ref()))
            .collect();
        ensure_tints(found.iter().filter_map(|o| o.event.color.as_deref()));
        // A refill replaces every block; the one with the focus comes
        // back by its event.
        let had_focus = self.holds_focus(page);
        let focused = page.view.borrow().focused_key();
        let calendars = self.calendars.borrow().clone();
        let view = page.view.borrow();
        let hours = match &*view {
            PageView::Grid(grid) => {
                // The grid is a group, which a screen reader names by the
                // range it holds.
                let (bold, dim, week) = range.title();
                let title: Vec<&str> = [bold.as_str(), dim.as_str(), week.as_str()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect();
                crate::ui::name(&grid.grid, &title.join(" "));
                self.fill_headings(&grid.headings, &days, &places);
                // The Tasks row takes the tasks; the grid and the all-day
                // row draw the events.
                grid.tasks
                    .show(&days, &found, &grid.doors, self.stacked(&days));
                let found: Vec<Occurrence> = found
                    .iter()
                    .filter(|o| mailrs_client::tasks::calendar::task_of(o).is_none())
                    .cloned()
                    .collect();
                let stacked = self.stacked(&days);
                grid.strip.show(&days, &found, &calendars, stacked);
                let now = chrono::Local::now().timestamp_millis();
                grid.grid.show(
                    &days,
                    &found,
                    &calendars,
                    now,
                    &chrono::Local,
                    working_hours,
                    stacked,
                );
                Some(grid.scroller.clone())
            }
            PageView::Month(month) => {
                month.show(range, &found, &places, &calendars, working_hours);
                None
            }
        };
        let is_current = self
            .pages
            .borrow()
            .get(1)
            .is_some_and(|current| Rc::ptr_eq(current, page));
        drop(view);
        if is_current && (had_focus || self.refocus_owed.replace(false)) {
            // A refill asks no scroll of its own, so the hours stay where
            // the person left them; one that does ask scrolls after.
            match hours {
                Some(hours) => pager::refocus_in_place(&hours, || self.refocus(page, focused)),
                None => self.refocus(page, focused),
            }
        }
    }

    /// Whether a grid of `days` has columns too narrow for a line of
    /// words: a phone's, past three days.
    fn stacked(&self, days: &[NaiveDate]) -> bool {
        self.narrow.get() && days.len() > 3
    }

    /// The day headings over a grid: "MON 21", today's in a pill, and
    /// under it where the person works that day, from `places`, which
    /// runs parallel to `days`. Each opens its day.
    fn fill_headings(
        self: &Rc<Self>,
        headings: &headings::DayHeadings,
        days: &[NaiveDate],
        places: &[Option<String>],
    ) {
        let mut row = Vec::with_capacity(days.len());
        let today = chrono::Local::now().date_naive();
        let stacked = self.stacked(days);
        for (index, &day) in days.iter().enumerate() {
            let place = places.get(index).cloned().flatten();
            let weekday = gtk::Label::builder()
                .label(
                    day.format_localized(&gettext("%a"), date_locale())
                        .to_string(),
                )
                .css_classes(["weekday"])
                .build();
            let date = gtk::Label::builder()
                .label(day.day().to_string())
                .css_classes(["date"])
                .build();
            let inner = gtk::Box::builder().spacing(headings::SPACING).build();
            if stacked {
                inner.set_orientation(gtk::Orientation::Vertical);
                inner.set_spacing(0);
            }
            inner.append(&weekday);
            inner.append(&date);
            let place_shown = place.as_deref().filter(|_| !stacked).map(place_label);
            if let Some(label) = &place_shown {
                inner.append(label);
            }
            let button = gtk::Button::builder()
                .child(&inner)
                .css_classes(["flat", "day-heading"])
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build();
            if stacked {
                button.add_css_class("stacked");
            }
            if day == today {
                button.add_css_class("today");
            }
            crate::ui::name(
                &button,
                &kinds::heading_words(&words::full_date_words(day), place.as_deref()),
            );
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.open_day(day);
                }
            });
            row.push((button, place_shown));
        }
        headings.replace(row);
    }

    /// Shows `day` alone.
    fn open_day(self: &Rc<Self>, day: NaiveDate) {
        self.day.set(day);
        if self.kind.get() == ViewKind::Day {
            self.go_to(day);
        } else {
            self.set_kind(ViewKind::Day);
            self.run.read_sidebar(false);
        }
    }

    // ---- The list, the search and the popovers ---------------------------

    /// The list's events from `first` to `last`, without the declined
    /// ones the settings hide.
    fn agenda_events(
        &self,
        found: Vec<Occurrence>,
        first: NaiveDate,
        last: NaiveDate,
    ) -> Vec<Occurrence> {
        let show_declined = self.settings_with(|s| s.show_declined_events);
        keep_agenda_events(
            found,
            show_declined,
            self.run.pending().as_ref(),
            first,
            last,
        )
    }

    fn connect_lists(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.list.connect_near_end(400.0, move || {
            if let Some(view) = weak.upgrade() {
                view.run.load_later();
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_event_activated(move |o| {
            if let Some(view) = weak.upgrade() {
                let anchor = view.list.widget.clone().upcast::<gtk::Widget>();
                view.show_event(&anchor, o);
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_scrolled_to_top(move || {
            if let Some(view) = weak.upgrade() {
                view.run.load_earlier();
            }
        });
        let weak = Rc::downgrade(self);
        self.more_list.connect_event_activated(move |o| {
            let Some(view) = weak.upgrade() else { return };
            view.more.popdown();
            let anchor = view.more_anchor.borrow().clone();
            if let Some(anchor) = anchor {
                view.show_event(&anchor, o);
            }
        });
        let weak = Rc::downgrade(self);
        self.results.connect_event_activated(move |o| {
            let Some(view) = weak.upgrade() else { return };
            view.search_bar.set_search_mode(false);
            view.run.open_once_drawn(key_of(o), o.start);
            view.go_to(date_of(o.start, o.event.all_day));
        });
    }

    fn connect_search(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.search_entry.connect_search_changed(move |entry| {
            if let Some(view) = weak.upgrade() {
                view.search(entry.text().trim());
            }
        });
        let weak = Rc::downgrade(self);
        self.search_bar
            .connect_search_mode_enabled_notify(move |bar| {
                let Some(view) = weak.upgrade() else { return };
                if !bar.is_search_mode() {
                    view.search_entry.set_text("");
                    view.run.search("");
                    view.show_range();
                }
            });
    }

    fn search_open(&self) -> bool {
        self.search_bar.is_search_mode() && !self.search_entry.text().trim().is_empty()
    }

    /// Lists the events that mention `text`, soonest first.
    fn search(self: &Rc<Self>, text: &str) {
        self.run.search(text);
        if text.is_empty() {
            self.show_range();
        }
    }

    /// Opens the popover for `o`, pointed at `anchor`. Edit and Delete
    /// show for an event the account may change as a whole; a guest gets
    /// Edit, limited to their own parts, and Remove.
    fn show_event(self: &Rc<Self>, anchor: &gtk::Widget, o: &Occurrence) {
        if let Some(id) = mailrs_client::tasks::calendar::task_of(o) {
            (self.hooks.open_task)(id);
            return;
        }
        if self
            .editor_opened
            .get()
            .is_some_and(|at| within_double_click(at.elapsed()))
        {
            return;
        }
        let calendar = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .cloned()
            .unwrap_or_default();
        let weak = Rc::downgrade(self);
        let occurrence = o.clone();
        let buttons = self.editing(o).popover();
        let (edit_o, delete_o) = (o.clone(), o.clone());
        let edit_view = Rc::downgrade(self);
        let delete_view = Rc::downgrade(self);
        let on_edit: Option<Box<dyn Fn()>> = buttons.filter(|b| b.edit).map(|_| {
            Box::new(move || {
                if let Some(view) = edit_view.upgrade() {
                    view.open_editor(&edit_o);
                }
            }) as Box<dyn Fn()>
        });
        let on_delete = buttons.map(|b| {
            let run = Box::new(move || {
                if let Some(view) = delete_view.upgrade() {
                    view.delete(&delete_o);
                }
            }) as Box<dyn Fn()>;
            (b.removal, run)
        });
        let running = self.core.account(o.account_id);
        let services = running.as_deref().map(|sync| sync.services());
        let facts = mailrs_client::calendar::details::facts(
            o,
            self.calendars
                .borrow()
                .get(&(o.account_id, o.event.calendar.clone()))
                .map_or(Access::Reader, |c| c.access),
            self.offers_of(o.account_id).calendar,
            self.accounts
                .borrow()
                .iter()
                .find(|(a, _, _)| a.id == o.account_id)
                .is_none_or(|(_, _, withheld)| withheld.calendar),
            self.provider_of(o.account_id),
            services,
        );
        let proposable = facts.proposable;
        let propose_view = Rc::downgrade(self);
        let propose_o = o.clone();
        let on_propose = proposable.then(|| {
            Box::new(move || {
                if let Some(view) = propose_view.upgrade() {
                    (view.hooks.propose)(propose_o.account_id, propose_o.clone());
                }
            }) as Box<dyn Fn()>
        });
        self.popover.show(
            anchor,
            o,
            &calendar,
            facts.organizer_hears,
            move |answer, note| {
                if let Some(view) = weak.upgrade() {
                    view.answer(occurrence.clone(), answer, note);
                }
            },
            on_propose,
            on_edit,
            on_delete,
        );
        self.find_invitation_mail(o);
    }

    /// Looks for the mail that carries `o`'s invitation, and puts "Open
    /// the invitation in Mail" on the popover once found, if it is still
    /// open on this occurrence. An event with no uid, such as one
    /// made straight on the calendar, has no invitation to find.
    fn find_invitation_mail(self: &Rc<Self>, o: &Occurrence) {
        let uid = o.event.uid.clone();
        if uid.is_empty() {
            return;
        }
        let account_id = o.account_id;
        let weak = Rc::downgrade(self);
        let for_popover = uid.clone();
        let invitations = self.core.invitations();
        glib::spawn_future_local(async move {
            let Some(view) = weak.upgrade() else { return };
            let thread = view
                .core
                .call(async move { invitations.mail_thread(account_id, &uid).await })
                .await;
            let Ok(Some(thread_id)) = thread else { return };
            let open_view = Rc::downgrade(&view);
            view.popover.set_open_mail(
                account_id,
                &for_popover,
                Some(Box::new(move || {
                    if let Some(view) = open_view.upgrade() {
                        (view.hooks.open_mail)(account_id, thread_id.clone());
                    }
                })),
            );
        });
    }

    /// What the view lets a person do to `o`: see [`draft::editing`].
    /// Gates Edit and Delete in the popover, a double click or Enter
    /// opening the editor, and the Delete key.
    fn editing(&self, o: &Occurrence) -> draft::Editing {
        let access = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .map_or(Access::Reader, |c| c.access);
        let (offers, withheld) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == o.account_id)
            .map_or((false, true), |(_, offers, withheld)| {
                (offers.calendar, withheld.calendar)
            });
        draft::editing(&o.event, access, offers, withheld)
    }

    /// The Delete key: takes the focused event off the grid at once and
    /// offers Undo, for an event the account may change as a whole or a
    /// guest's own copy of an invitation, or asks for the calendar
    /// permission the account withheld.
    pub fn delete_focused(self: &Rc<Self>) {
        let Some(o) = self.focused() else { return };
        match self.editing(&o) {
            draft::Editing::Whole | draft::Editing::Guest => self.delete(&o),
            draft::Editing::NeedsPermission => self.needs(Permission::Calendar, o.account_id),
            draft::Editing::None => {}
        }
    }

    /// A double click or Enter on a block. The editor opens over the
    /// popover a single click already opened, limited to reminders,
    /// colour and busy on someone else's event. An account that
    /// withheld the calendar permission is asked for it instead, and
    /// an event nobody here may change opens its popover.
    fn edit_or_show(self: &Rc<Self>, o: &Occurrence, anchor: Option<&gtk::Widget>) {
        if let Some(id) = mailrs_client::tasks::calendar::task_of(o) {
            (self.hooks.open_task)(id);
            return;
        }
        match self.editing(o) {
            draft::Editing::Whole | draft::Editing::Guest => self.open_editor(o),
            draft::Editing::NeedsPermission => self.needs(Permission::Calendar, o.account_id),
            draft::Editing::None => {
                if let Some(anchor) = anchor {
                    self.show_event(anchor, o);
                }
            }
        }
    }

    /// Reads the series `o` belongs to, and asks the editor over it: its
    /// own rules, or a changed occurrence's series row's. Closes the
    /// event popover first, a no-op when it is not the popover's own
    /// Edit button asking (that already closed it), so a double click
    /// never leaves it open behind the editor.
    pub fn open_editor(self: &Rc<Self>, o: &Occurrence) {
        self.popover.hide();
        self.editor_opened.set(Some(std::time::Instant::now()));
        let this = Rc::clone(self);
        let o = o.clone();
        glib::spawn_future_local(async move {
            let rules = this.series_rules(&o).await;
            let draft = Draft::open(&o, &rules, draft::local_zone());
            this.edit(draft);
        });
    }

    /// Deletes `o` at once and offers Undo. An occurrence of a series asks
    /// which occurrences the delete covers first, and a meeting whether
    /// the guests get a cancellation, in one dialog; a delete still goes
    /// through Undo either way. A guest's delete removes only their own
    /// copy, never asks about the other guests, and is never offered
    /// "This and following", which would cut a series they do not run.
    pub fn delete(self: &Rc<Self>, o: &Occurrence) {
        let this = Rc::clone(self);
        let o = o.clone();
        glib::spawn_future_local(async move {
            this.remove(&o).await;
        });
    }

    async fn remove(self: &Rc<Self>, o: &Occurrence) -> Outcome {
        // The block leaves with the refill the change starts, so the
        // focus moves off it first.
        let key = key_of(o);
        let outcome = self
            .run
            .change(mailrs_client::calendar::changes::removing(o))
            .await;
        if outcome == Outcome::Done {
            self.focus_past(&key);
        }
        outcome
    }

    /// Deletes the events `ids` of the copy, for a card that put them
    /// there, under one Undo toast that brings every one back and then
    /// calls `on_undo`. Answers whether any change was written. An event
    /// the copy no longer holds, or the account may not change, is skipped.
    pub async fn delete_events(
        self: &Rc<Self>,
        account_id: AccountId,
        ids: &[String],
        on_undo: impl Fn() + 'static,
    ) -> bool {
        let mut gone = Vec::new();
        for id in ids {
            let wanted = id.clone();
            let found = self
                .core
                .read(move |c| mailrs_store::calendar::find_event(c, account_id, &wanted))
                .await;
            let Ok(Some(event)) = found else { continue };
            let (start, end) = (event.start, event.end);
            let o = Occurrence {
                account_id,
                event: std::sync::Arc::new(event),
                start,
                end,
            };
            match self.editing(&o) {
                draft::Editing::Whole | draft::Editing::Guest => gone.push(o),
                draft::Editing::NeedsPermission => self.needs(Permission::Calendar, account_id),
                draft::Editing::None => {}
            }
        }
        let Some(said) = mailrs_client::calendar::changes::removed_line(&gone) else {
            return false;
        };
        let written = CoreCalendar(Rc::clone(&self.core))
            .remove_all(account_id, gone)
            .await;
        match written {
            Ok(Permitted::Done(Changed::Held(held))) => {
                let id = self.holding.borrow_mut().hold(held);
                self.groups.borrow_mut().add(vec![id], Rc::new(on_undo));
                self.reload();
                self.offer_undo_for(said, vec![id]);
                true
            }
            Ok(Permitted::Done(Changed::Queued(_))) => {
                self.reload();
                true
            }
            Ok(Permitted::NeedsPermission) => {
                self.needs(Permission::Calendar, account_id);
                false
            }
            Err(err) => {
                self.say(&mailrs_client::calendar::changes::remove_failed(&err));
                false
            }
        }
    }

    /// Moves the keyboard focus off `key`'s block, which a delete is about
    /// to take away, onto the next event in Tab order, or the one before
    /// it for the last event. The reload that follows keeps the focus on
    /// that event by its key. A block without the focus is left alone.
    fn focus_past(&self, key: &EventKey) {
        let Some(root) = self.page.root() else { return };
        let Some(page) = self.pages.borrow().get(1).cloned() else {
            return;
        };
        let view = page.view.borrow();
        if view.focused_key().as_ref() != Some(key) {
            return;
        }
        let Some(block) = view.block_of(key) else {
            return;
        };
        for direction in [
            gtk::DirectionType::TabForward,
            gtk::DirectionType::TabBackward,
        ] {
            block.grab_focus();
            root.child_focus(direction);
            if view.focused_key().is_some_and(|k| k != *key) {
                return;
            }
        }
        block.grab_focus();
    }

    /// A 10-second toast with Undo for a held change. Undo puts the rows
    /// back; the toast closing any other way queues the change. Only one
    /// toast shows at a time, so two Undo offers never stack: holding
    /// another dismisses this one, whose own `dismissed` handler queues
    /// it.
    fn offer_undo(self: &Rc<Self>, said: String, ids: Vec<u64>) {
        // A card removing several events collects them into one toast.
        if let Some((words, held)) = self.batch.borrow_mut().as_mut() {
            *words = said;
            held.extend(ids);
            return;
        }
        self.offer_undo_for(said, ids);
    }

    fn offer_undo_for(self: &Rc<Self>, said: String, ids: Vec<u64>) {
        let Some(&id) = ids.first() else { return };
        // Take the toast out in a statement of its own: `dismiss` runs the
        // toast's dismissed handler at once, which borrows `toast_up`
        // again, and a borrow held across the call panics inside a GTK
        // signal handler, which aborts the app.
        let before = self.toast_up.borrow_mut().take();
        if let Some(toast) = before {
            toast.dismiss();
        }
        let toast = adw::Toast::builder()
            .title(crate::ui::window::toast_title(&said))
            .button_label(gettext("Undo"))
            .timeout(10)
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.undo_held(id);
            }
        });
        let (watched, ids) = (ids.clone(), ids);
        let weak = Rc::downgrade(self);
        toast.connect_dismissed(move |_| {
            if let Some(view) = weak.upgrade() {
                view.toast_up.borrow_mut().take();
                view.groups.borrow_mut().take(id);
                for id in &ids {
                    view.commit_held(*id);
                }
            }
        });
        self.toast_up.replace(Some(toast.clone()));
        (self.hooks.toast)(toast);
        self.watch_held(watched);
    }

    /// Polls whether `id` is still the copy's own waiting change, closing
    /// the toast at once if an assistant edit, made through `apply`,
    /// committed it first: an Undo that would do nothing is worse than
    /// none. Stops once the toast has gone, however it went.
    fn watch_held(self: &Rc<Self>, ids: Vec<u64>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let holding = view.holding.borrow();
            let held: Vec<_> = ids.iter().filter_map(|id| holding.peek(*id)).collect();
            if held.is_empty() {
                return glib::ControlFlow::Break;
            }
            if held
                .iter()
                .all(|h| view.core.calendar_copy().still_waiting(h))
            {
                return glib::ControlFlow::Continue;
            }
            drop(holding);
            // As in `offer_undo`: no borrow of `toast_up` may span the
            // dismissed handler that `dismiss` runs.
            let up = view.toast_up.borrow_mut().take();
            if let Some(toast) = up {
                toast.dismiss();
            }
            glib::ControlFlow::Break
        });
    }

    /// Undoes the change the Undo toast still offers, the same way its
    /// own button does: Ctrl+Z while the toast would still be up. Does
    /// nothing once it has gone, however it went.
    pub fn undo_last_held(self: &Rc<Self>) {
        // The borrow ends here: `undo_held` borrows `holding` to write.
        let last = self.holding.borrow().last_id();
        if let Some(id) = last {
            self.undo_held(id);
        }
    }

    fn undo_held(self: &Rc<Self>, id: u64) {
        // One toast may hold several changes: Undo takes them all back.
        let group = self.groups.borrow_mut().take(id);
        let (ids, after) = match group {
            Some((ids, after)) => (ids, Some(after)),
            None => (vec![id], None),
        };
        let held: Vec<_> = ids
            .into_iter()
            .filter_map(|id| self.holding.borrow_mut().take(id))
            .collect();
        if held.is_empty() {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            for one in held {
                let copy = this.core.calendar_copy();
                if let Err(err) = this.core.call(async move { copy.revert(one).await }).await {
                    tracing::warn!(%err, "could not take a calendar change back");
                    this.say(&words::undo_failed(&err));
                }
            }
            if let Some(after) = after {
                after();
            }
            this.reload();
        });
    }

    fn commit_held(self: &Rc<Self>, id: u64) {
        let Some(held) = self.holding.borrow_mut().take(id) else {
            return;
        };
        let account_id = held.account_id;
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let copy = this.core.calendar_copy();
            match this.core.call(async move { copy.commit(held).await }).await {
                Ok(()) => (this.hooks.push)(account_id),
                Err(err) => tracing::warn!(%err, "could not queue a calendar change"),
            }
        });
    }

    /// Queues every held change before the window closes or the app
    /// quits, so a delete or a move whose toast was still up is not
    /// lost. Blocks on the store: the main loop may not run again.
    pub fn commit_all_now(&self) {
        let held = self.holding.borrow_mut().drain();
        let copy = self.core.calendar_copy();
        for one in held {
            if let Err(err) = self.core.runtime().block_on(copy.commit(one)) {
                tracing::warn!(%err, "could not queue a calendar change on the way out");
            }
        }
    }

    /// Lists `occurrences` in a popover pointed at `anchor`: the events a
    /// crowded hour or day had no room for.
    fn show_more(self: &Rc<Self>, anchor: &gtk::Widget, occurrences: &[Occurrence]) {
        self.more_list
            .show(occurrences, &self.calendars.borrow(), &chrono::Local);
        self.more_anchor.replace(Some(anchor.clone()));
        if let Some(parent) = self.more.parent()
            && let Some(bounds) = anchor.compute_bounds(&parent)
        {
            let rect = gdk::Rectangle::new(
                bounds.x().round() as i32,
                bounds.y().round() as i32,
                bounds.width().round().max(1.0) as i32,
                bounds.height().round().max(1.0) as i32,
            );
            self.more.set_pointing_to(Some(&rect));
        }
        let _ = safe_popup(&self.more);
    }

    /// Sends a guest's answer, with `note` for the organizer. An
    /// occurrence of a series first asks whether the answer covers this
    /// event or all of them, as Google Calendar does. The answer goes into
    /// the calendar's queue, so the block shows it at once and it goes out
    /// now or once the network is back.
    fn answer(self: &Rc<Self>, o: Occurrence, answer: Answer, note: Option<String>) {
        let account_id = o.account_id;
        let invitations = self.core.invitations();
        let weak = Rc::downgrade(self);
        let core = Rc::clone(&self.core);
        let page = self.page.clone();
        glib::spawn_future_local(async move {
            let scope = match mailrs_client::calendar::changes::answer_question(&o) {
                Some(question) => match scope::ask(&page, &question, &o.event, None).await {
                    Some(picked) => picked.scope.unwrap_or(RepeatScope::All),
                    None => return,
                },
                None => RepeatScope::All,
            };
            let sent = core
                .call(async move {
                    invitations
                        .answer_event(account_id, &o, answer, scope, note)
                        .await
                })
                .await;
            let Some(view) = weak.upgrade() else { return };
            match sent {
                Ok(Permitted::Done(())) => {
                    view.reload();
                    (view.hooks.push)(account_id);
                }
                Ok(Permitted::NeedsPermission) => view.needs(Permission::Calendar, account_id),
                Err(err) => view.say(&with_reason(
                    &mailrs_client::calendar::changes::answer_failed(),
                    &err,
                    &[],
                )),
            }
        });
    }

    /// Sends the account's queued calendar changes now, for an answer the
    /// invitation card queued.
    pub fn push(&self, account_id: AccountId) {
        (self.hooks.push)(account_id);
    }

    // ---- Making events ---------------------------------------------------

    /// The calendars a new event may go on, each with its account's
    /// address, as the sidebar lists them: only for an account whose
    /// provider offers a calendar and has not withheld it, so an IMAP
    /// account or one waiting on the calendar permission offers neither.
    fn writable(&self) -> Vec<(AccountId, String, Calendar)> {
        bar::writable(&self.accounts.borrow(), &self.calendars.borrow())
    }

    /// [`Self::writable`] without the calendars the person took off the
    /// list, for quick create and the calendar a new event starts on.
    fn offered(&self) -> Vec<(AccountId, String, Calendar)> {
        bar::offered(
            &self.accounts.borrow(),
            &self.calendars.borrow(),
            &self.hidden.borrow(),
        )
    }

    /// Insensitive, with why, while no calendar takes new events: an
    /// IMAP-only setup, or every account still starting or waiting on
    /// the calendar permission.
    ///
    /// Where some calendar also takes focus time or out of office, the
    /// split button stands in for the plain one and its menu lists the
    /// types the calendars take (`draft::menu_types`).
    fn update_new_event(&self) {
        let offered = self.offered();
        let new = bar::new_event(&offered, |id| self.offers_of(id));
        self.new_event.set_sensitive(new.enabled);
        if new.enabled {
            crate::ui::name_with_shortcut(&self.new_event, &new.name);
        } else {
            crate::ui::name(&self.new_event, &new.name);
        }
        let types = new.types;
        let split = types.len() > 1;
        self.new_event.set_visible(!split);
        self.new_split.set_visible(split);
        if *self.new_types.borrow() != types {
            let menu = gio::Menu::new();
            for choice in &types {
                let target = match choice {
                    draft::TypeChoice::Event => "event",
                    draft::TypeChoice::Focus => "focus",
                    draft::TypeChoice::OutOfOffice => "away",
                };
                let label = draft::type_name(*choice);
                menu.append(Some(&label), Some(&format!("new.as::{target}")));
            }
            self.new_split.set_menu_model(Some(&menu));
            self.new_types.replace(types);
        }
    }

    /// Who serves `account_id`, when the calendar knows the account.
    fn provider_of(&self, account_id: AccountId) -> Option<Provider> {
        self.accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account_id)
            .map(|(a, _, _)| a.provider)
    }

    /// What `account_id`'s provider keeps, or what an account still
    /// starting is assumed to: no types beyond events.
    fn offers_of(&self, account_id: AccountId) -> Offers {
        bar::offers_of(&self.accounts.borrow(), account_id)
    }

    /// The draft for a new event from `start` to `end` on the default
    /// calendar, or `None` when no calendar takes new events.
    fn fresh_draft(&self, start: EpochMillis, end: EpochMillis) -> Option<Draft> {
        let offered = self.offered();
        self.settings_with(|settings| {
            quick_rules::fresh_draft(
                &offered,
                settings.preferred_account(mailrs_client::settings::AccountUse::Calendar),
                settings.last_calendar_account.as_deref(),
                start,
                end,
                draft::local_zone(),
            )
        })
    }

    /// The occurrence whose block has the keyboard focus, wherever it is
    /// shown now: the middle page's grid or month, or the narrow list.
    fn focused(&self) -> Option<Occurrence> {
        if self.showing() == Showing::Agenda {
            return self.list.focused();
        }
        let page = self.pages.borrow().get(1)?.clone();
        page.view.borrow().focused()
    }

    /// The focused day heading or card in the month page now on screen,
    /// for N to start a new event on.
    fn focused_day(&self) -> Option<NaiveDate> {
        let page = self.pages.borrow().get(1)?.clone();
        match &*page.view.borrow() {
            PageView::Month(month) => month.focused_day(),
            PageView::Grid(_) => None,
        }
    }

    /// The span N and the + button start from: after the focused event,
    /// else at the time last clicked, else near now, else the range's
    /// first morning.
    fn slot(&self) -> (EpochMillis, EpochMillis) {
        let focused = self.focused().map(|o| (o.start, o.end));
        let cursor = self
            .pages
            .borrow()
            .get(1)
            .and_then(|page| match &*page.view.borrow() {
                PageView::Grid(grid) => grid.grid.cursor(),
                PageView::Month(_) => None,
            });
        quick_rules::slot(
            self.effective_kind(),
            self.day.get(),
            focused,
            cursor,
            mailrs_sync::now_millis(),
            &chrono::Local,
        )
    }

    /// The + button: the editor on a new event at the slot.
    pub fn new_event(self: &Rc<Self>) {
        let (start, end) = self.slot();
        if let Some(draft) = self.fresh_draft(start, end) {
            self.edit(draft);
        }
    }

    /// The New Event menu: the editor on a new entry of type `choice` at
    /// the slot, with the type's defaults, on the default calendar when
    /// it takes the type, else on the first calendar that does.
    pub fn new_event_as(self: &Rc<Self>, choice: draft::TypeChoice) {
        let (start, end) = self.slot();
        let offered = self.offered();
        let Some(draft) = self.settings_with(|settings| {
            quick_rules::typed_draft(
                choice,
                &offered,
                |id| self.offers_of(id),
                settings.preferred_account(mailrs_client::settings::AccountUse::Calendar),
                settings.last_calendar_account.as_deref(),
                start,
                end,
                chrono::Local::now().date_naive(),
                draft::local_zone(),
            )
        }) else {
            return;
        };
        self.edit(draft);
    }

    /// N: the quick-create popover at the slot, in Day and Week, or on
    /// the focused day in Month. The narrow agenda has no grid to point
    /// at, so [`Self::quick_create_at`] opens the editor instead.
    pub fn quick_create(self: &Rc<Self>) {
        match self.effective_kind() {
            ViewKind::Month => {
                let day = self
                    .focused_day()
                    .unwrap_or_else(|| chrono::Local::now().date_naive());
                self.quick_create_on_day(day);
            }
            _ => {
                let (start, end) = self.slot();
                self.quick_create_at(start, end);
            }
        }
    }

    /// Quick create on `day` in Month view, at the same 09:00 default N
    /// opens: a click on a cell's own empty background and N on the
    /// focused day both land here, since a month cell has no time of day
    /// of its own to click.
    pub(super) fn quick_create_on_day(self: &Rc<Self>, day: NaiveDate) {
        let (start, end) = quick_rules::nine_on(day, &chrono::Local);
        self.quick_create_at(start, end);
    }

    /// The widget to point quick create's popover at, and the slot's
    /// bounds in that widget's own coordinates. `None` in a narrow
    /// window (the list has no grid to point at), for a month day off
    /// screen, or a grid range that does not hold `start`; the caller
    /// opens the editor instead.
    ///
    /// On the time grid, the grid first scrolls so the slot shows: an
    /// evening slot sits below the hours a page opens on. The rect is
    /// then given in the scrolled window's coordinates, which the
    /// scroll does not move, clamped to what shows, and the popover
    /// opens toward the wider side of the grid.
    fn quick_anchor(
        &self,
        start: EpochMillis,
        end: EpochMillis,
    ) -> Option<(gtk::Widget, gdk::Rectangle, gtk::PositionType)> {
        if self.narrow.get() {
            return None;
        }
        let page = self.pages.borrow().get(1)?.clone();
        let view = page.view.borrow();
        match &*view {
            PageView::Grid(grid) => {
                let rect = grid.grid.slot_rect(start, end)?;
                grid.grid.show_ghost(Some((start, end)));
                let adjustment = grid.scroller.vadjustment();
                let (top, height) = (f64::from(rect.y()), f64::from(rect.height()));
                let value = quick::reveal(
                    top,
                    top + height,
                    adjustment.value(),
                    adjustment.page_size(),
                    adjustment.upper(),
                );
                adjustment.set_value(value);
                let (y, height) = quick::clamp_span(top - value, height, adjustment.page_size());
                let shown = gdk::Rectangle::new(
                    rect.x(),
                    y.round() as i32,
                    rect.width(),
                    height.round().max(1.0) as i32,
                );
                let middle = f64::from(rect.x()) + f64::from(rect.width()) / 2.0;
                let side = quick::side(middle, f64::from(grid.grid.width()));
                Some((grid.scroller.clone().upcast(), shown, side))
            }
            PageView::Month(month) => {
                let rect = month.day_rect(date_of(start, false))?;
                let middle = f64::from(rect.x()) + f64::from(rect.width()) / 2.0;
                let side = quick::side(middle, f64::from(month.widget().width()));
                Some((month.widget(), rect, side))
            }
        }
    }

    /// Opens quick create for `start` to `end`, marking the span with a
    /// ghost card on the time grid when it points at one.
    pub(super) fn quick_create_at(self: &Rc<Self>, start: EpochMillis, end: EpochMillis) {
        let Some(draft) = self.fresh_draft(start, end) else {
            self.clear_ghost();
            return;
        };
        let Some((anchor, rect, side)) = self.quick_anchor(start, end) else {
            self.clear_ghost();
            return self.edit(draft);
        };
        let quick = Rc::new(quick_rules::Quick::new(draft, self.offered(), |id| {
            self.offers_of(id)
        }));
        let today = chrono::Local::now().date_naive();
        // The time line and the ghost card follow the type: focus time
        // runs two hours, out of office whole days, which the all-day row
        // shows rather than the grid.
        let marked = Rc::downgrade(self);
        let timing = Rc::clone(&quick);
        let when = move |choice| {
            let (words, ghost) = timing.when(choice, today, draft::local_zone());
            if let Some(view) = marked.upgrade() {
                view.show_ghost(ghost);
            }
            words
        };
        let (save_view, more_view) = (Rc::clone(self), Rc::clone(self));
        let (saving, more) = (Rc::clone(&quick), Rc::clone(&quick));
        self.quick.show(
            &anchor,
            &rect,
            side,
            when,
            quick.choices.clone(),
            quick.types.clone(),
            quick.current,
            move |title, index, choice| {
                save_view.save_draft(saving.drafted(
                    index,
                    title,
                    choice,
                    today,
                    draft::local_zone(),
                ))
            },
            move |title, index, choice| {
                more_view.edit(more.drafted(index, title, choice, today, draft::local_zone()))
            },
        );
    }

    /// The editor on `draft`.
    pub(super) fn edit(self: &Rc<Self>, draft: Draft) {
        let contacts = (self.hooks.contacts)();
        let teams_off = self.settings_with(|s| s.teams_disabled_by_default.clone());
        let choices = editor::Choices {
            teams_defaults: self
                .accounts
                .borrow()
                .iter()
                .filter(|(account, _, _)| !teams_off.contains(&account.email))
                .map(|(account, _, _)| account.id)
                .collect(),
            writable: self.writable(),
            hidden: self.hidden.borrow().clone(),
            calendars: self.calendars.borrow().clone(),
            attaching: Rc::new(self.attaching()),
            moving: self
                .accounts
                .borrow()
                .iter()
                .filter(|(_, offers, _)| offers.moves_events)
                .map(|(account, _, _)| account.id)
                .collect(),
            offers: self
                .accounts
                .borrow()
                .iter()
                .map(|(account, offers, _)| (account.id, *offers))
                .collect(),
        };
        let this = Rc::clone(self);
        editor::open(&self.page, draft, choices, contacts, move |draft| {
            this.save_draft(draft)
        });
    }

    /// What the editor's "Attach File…" works through: the account's
    /// Drive permission, the question that asks for it, and the upload on
    /// the sync runtime.
    fn attaching(self: &Rc<Self>) -> editor::Attaching {
        let (withheld_view, ask_view) = (Rc::downgrade(self), Rc::downgrade(self));
        let core = Rc::clone(&self.core);
        let offered_view = Rc::downgrade(self);
        editor::Attaching {
            offered: Box::new(move |account| {
                offered_view.upgrade().is_some_and(|view| {
                    view.accounts
                        .borrow()
                        .iter()
                        .any(|(a, offers, _)| a.id == account && offers.event_files)
                })
            }),
            withheld: Box::new(move |account| {
                withheld_view.upgrade().is_some_and(|view| {
                    view.accounts
                        .borrow()
                        .iter()
                        .any(|(a, _, withheld)| a.id == account && withheld.drive)
                })
            }),
            ask: Box::new(move |account| {
                if let Some(view) = ask_view.upgrade() {
                    view.needs(Permission::Drive, account);
                }
            }),
            upload: Box::new(move |account, file, sent| {
                let copy = core.calendar_copy();
                core.runtime().spawn(async move {
                    attachments::uploaded(copy.upload(account, file, sent).await)
                })
            }),
        }
    }

    /// Writes a new or changed event. A new time is confirmed first, and
    /// so is a change the guests of a meeting would see; a change to an
    /// occurrence of a series asks which occurrences it covers. All of it
    /// is one dialog, so the person answers at most once per Save. When
    /// the save moved the event and changed more, the dialog's Cancel
    /// turns only the new time down: the other edits go out at the old
    /// time.
    pub fn save_draft(self: &Rc<Self>, draft: Draft) {
        let run = Rc::clone(&self.run);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let account_id = draft.account_id;
            let changing = changes::saving(&draft, draft::local_zone());
            if run.change(changing).await == Outcome::Done
                && draft.is_new()
                && let Some(view) = weak.upgrade()
            {
                view.remember_account(account_id);
            }
        });
    }

    /// Remembers the account a new event went on, so the next one
    /// defaults to it.
    fn remember_account(&self, account_id: AccountId) {
        if let Some((account, _, _)) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account_id)
        {
            (self.hooks.change)(Change::LastCalendarAccount(account.email.clone()));
        }
    }

    // ---- The sidebar ----------------------------------------------------

    /// Does what the person chose in the calendar list. Ticking a
    /// calendar and folding an account stay on this computer; the rest
    /// go through the copy (`manage`), which sends them to the provider
    /// when the account allows it.
    fn list_changed(self: &Rc<Self>, change: ListChange) {
        match change {
            ListChange::Birthdays(on) => {
                if on != self.settings_with(|s| s.show_contact_birthdays) {
                    (self.hooks.change)(Change::ShowContactBirthdays(on));
                }
            }
            ListChange::Tasks(on) => {
                if on != self.settings_with(|s| s.show_tasks_in_calendar) {
                    (self.hooks.change)(Change::ShowTasksInCalendar(on));
                }
            }
            ListChange::Shown {
                account,
                calendar,
                shown,
            } => self.set_shown(account, calendar, shown),
            ListChange::Muted {
                account,
                calendar,
                muted,
            } => {
                (self.hooks.change)(Change::CalendarMuted {
                    account,
                    calendar,
                    muted,
                });
                self.calendar_sidebar
                    .set_muted(self.settings_with(|s| s.muted_calendars.iter().cloned().collect()));
            }
            ListChange::Folded { address, folded } => {
                (self.hooks.change)(Change::CalendarAccountFolded {
                    email: address,
                    folded,
                })
            }
            other => self.manage(other),
        }
    }

    /// Shows or hides one calendar, then reads the ranges again.
    fn set_shown(self: &Rc<Self>, account_id: AccountId, calendar: String, shown: bool) {
        self.calendar_sidebar
            .note_shown(account_id, &calendar, shown);
        if let Some(entry) = self
            .calendars
            .borrow_mut()
            .get_mut(&(account_id, calendar.clone()))
        {
            entry.shown = shown;
        }
        let weak = Rc::downgrade(self);
        let core = Rc::clone(&self.core);
        let copy = self.core.calendar_copy();
        glib::spawn_future_local(async move {
            let saved = core
                .call(async move { copy.show_calendar(account_id, &calendar, shown).await })
                .await;
            let Some(view) = weak.upgrade() else { return };
            match saved {
                Ok(()) => {
                    view.reload();
                    (view.hooks.next_event)();
                }
                Err(err) => tracing::warn!(%err, "could not show or hide the calendar"),
            }
        });
    }

    fn birthday_accounts(&self) -> Vec<AccountId> {
        self.settings_with(|settings| {
            core_calendar::birthday_accounts(
                settings,
                self.accounts.borrow().iter().map(|(account, _, _)| account),
                self.core.demo,
            )
        })
    }

    pub fn contacts_changed(self: &Rc<Self>) {
        if self.settings_with(|s| s.show_contact_birthdays) {
            self.preferences_changed();
        }
    }

    /// Redraws the calendar list and the mini month from what the copy
    /// lists and the busy days of the month `mini`.
    fn show_sidebar(&self, listed: Vec<Listed>, busy: &[Occurrence], mini: Range) {
        let mut by_key: Calendars = HashMap::new();
        for one in &listed {
            for calendar in &one.calendars {
                by_key.insert((one.account_id, calendar.id.clone()), calendar.clone());
            }
        }
        for account in self.birthday_accounts() {
            let calendar = mailrs_sync::calendar_copy::birthdays::calendar();
            by_key.insert((account, calendar.id.clone()), calendar);
        }
        self.calendar_sidebar
            .set_birthdays(self.settings_with(|s| s.show_contact_birthdays));
        self.calendar_sidebar.set_tasks(
            self.settings_with(|s| s.tasks_enabled),
            self.settings_with(|s| s.show_tasks_in_calendar),
        );
        ensure_tints(by_key.values().map(|c| c.color.as_str()));
        self.calendars.replace(by_key);
        let rows: Vec<(Account, Offers, Withheld, Vec<Calendar>)> = self
            .accounts
            .borrow()
            .iter()
            .map(|(account, offers, withheld)| {
                let list = listed
                    .iter()
                    .find(|one| one.account_id == account.id)
                    .map(|one| one.calendars.clone())
                    .unwrap_or_default();
                (account.clone(), *offers, *withheld, list)
            })
            .collect();
        let show_declined = self.settings_with(|s| s.show_declined_events);
        let pending = self.run.pending();
        let kept: Vec<Occurrence> = busy
            .iter()
            .filter(|o| shown::keep(o, show_declined, pending.as_ref()))
            .cloned()
            .collect();
        let busy_days = shown::busy_days(&kept, mini.first, mini.days, &chrono::Local);
        let today = chrono::Local::now().date_naive();
        let problems: HashMap<AccountId, HashMap<String, String>> = listed
            .iter()
            .map(|one| (one.account_id, one.problems.clone()))
            .collect();
        let unlisted = listed
            .into_iter()
            .map(|one| (one.account_id, one.unlisted.into_iter().collect()))
            .collect();
        let accounts = sidebar::with_problems(
            sidebar::sidebar_accounts(&rows, |id| {
                self.core.missed(id, mailrs_sync::Missing::Calendar)
            }),
            &problems,
        );
        let accounts = sidebar::take_off_the_list(accounts, &unlisted);
        self.hidden.replace(
            accounts
                .iter()
                .flat_map(|a| a.hidden.iter().map(|c| (a.id, c.id.clone())))
                .collect(),
        );
        self.update_new_event();
        let day = self.day.get();
        let band = match self.showing() {
            Showing::Agenda => None,
            _ => sidebar::in_view(self.effective_kind(), day),
        };
        self.calendar_sidebar
            .show(day, band, today, &busy_days, &accounts);
    }
}

impl PageView {
    fn block_of(&self, key: &EventKey) -> Option<gtk::Widget> {
        match self {
            PageView::Grid(grid) => grid.grid.block_of(key).or_else(|| grid.strip.block_of(key)),
            PageView::Month(month) => month.block_of(key),
        }
    }

    /// The first event Tab reaches: the all-day row comes before the
    /// hours.
    fn first_block(&self) -> Option<gtk::Widget> {
        match self {
            PageView::Grid(grid) => grid.strip.first_block().or_else(|| grid.grid.first_block()),
            PageView::Month(month) => month.first_block(),
        }
    }

    fn focused_key(&self) -> Option<EventKey> {
        match self {
            PageView::Grid(grid) => grid.grid.focused_key().or_else(|| grid.strip.focused_key()),
            PageView::Month(month) => month.focused_key(),
        }
    }

    /// The occurrence of the block that has the keyboard focus, for the
    /// Delete key.
    fn focused(&self) -> Option<Occurrence> {
        match self {
            PageView::Grid(grid) => grid.grid.focused().or_else(|| grid.strip.focused()),
            PageView::Month(month) => month.focused(),
        }
    }

    fn widget(&self) -> gtk::Widget {
        match self {
            PageView::Grid(grid) => grid.root.clone().upcast(),
            PageView::Month(month) => {
                let root = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .build();
                root.append(&weekday_row());
                root.append(&month.widget);
                month.widget.set_vexpand(true);
                root.upcast()
            }
        }
    }
}

/// The word under a day's heading that says where the person works:
/// "Home", "Office", or the building's name, cut short with an ellipsis
/// in a narrow column. The heading's own name speaks it.
pub(crate) fn place_label(place: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(place)
        .css_classes(["day-place"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(12)
        .tooltip_text(place)
        .build()
}

/// [`agenda::keep_agenda_events`], and warms the tint stylesheet for any
/// colour among what is left.
fn keep_agenda_events(
    found: Vec<Occurrence>,
    show_declined: bool,
    pending: Option<&(AccountId, String, String, EpochMillis)>,
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<Occurrence> {
    let found = mailrs_client::calendar::agenda::keep_agenda_events(
        found,
        show_declined,
        pending,
        first,
        last,
    );
    ensure_tints(found.iter().filter_map(|o| o.event.color.as_deref()));
    found
}

/// "MON TUE WED …" over the month grid, starting on
/// [`mailrs_client::locale_time::week_start_weekday`].
fn weekday_row() -> gtk::Box {
    let row = gtk::Box::builder()
        .homogeneous(true)
        .margin_top(10)
        .margin_bottom(4)
        .css_classes(["day-heading"])
        .build();
    let monday = NaiveDate::from_ymd_opt(2024, 1, 1).expect("2024-01-01 is a Monday");
    for day in mailrs_domain::calendar::week::week_columns(
        mailrs_client::locale_time::week_start_weekday(),
    ) {
        let label = gtk::Label::builder()
            .label(
                (monday + Days::new(u64::from(day.num_days_from_monday())))
                    .format_localized(&gettext("%a"), date_locale())
                    .to_string(),
            )
            .css_classes(["weekday"])
            .build();
        row.append(&label);
    }
    row
}

/// Runs `f` once `widget` has been laid out after the change just made:
/// a frame's tick comes before its layout, so the second tick follows a
/// finished one.
fn after_layout(widget: &impl IsA<gtk::Widget>, f: impl FnOnce() + 'static) {
    let f = Cell::new(Some(f));
    let ticks = Cell::new(0);
    widget.add_tick_callback(move |_, _| {
        ticks.set(ticks.get() + 1);
        if ticks.get() < 2 {
            return glib::ControlFlow::Continue;
        }
        if let Some(f) = f.take() {
            f();
        }
        glib::ControlFlow::Break
    });
}

thread_local! {
    /// The one stylesheet of calendar colours for the run, and the
    /// colours it holds: rebuilt only when a colour it
    /// lacks turns up, and never one provider per reload or per window.
    static TINTS: RefCell<Option<(gtk::CssProvider, BTreeSet<String>)>> =
        const { RefCell::new(None) };
}

/// Makes sure the stylesheet has a rule for each of `colours`.
fn ensure_tints<'a>(colours: impl IntoIterator<Item = &'a str>) {
    TINTS.with(|slot| {
        let mut slot = slot.borrow_mut();
        let (provider, known) = slot.get_or_insert_with(|| {
            let provider = gtk::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(
                    &display,
                    &provider,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
            (provider, BTreeSet::new())
        });
        let before = known.len();
        known.extend(
            colours
                .into_iter()
                .filter(|c| !c.is_empty())
                .map(str::to_string),
        );
        if known.len() != before {
            let all: Vec<String> = known.iter().cloned().collect();
            provider.load_from_string(&tint::stylesheet(&all));
        }
    });
}

/// Whether `since`, the time since the editor opened, is short enough
/// for a click to be the release of the double click that opened it.
fn within_double_click(since: std::time::Duration) -> bool {
    let millis = gtk::Settings::default().map_or(400, |s| s.gtk_double_click_time());
    since.as_millis() <= millis.max(0) as u128
}
