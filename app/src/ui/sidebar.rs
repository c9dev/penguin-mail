//! Mailboxes: the unified views, then one section per account.

mod diff;
mod keys;
pub(crate) use mailrs_client::sidebar::{sections, tree};

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use crate::ui::safe_popover::{may_present, safe_popup_at};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{
    Account, AccountId, AccountState, FlagColor, Folder, Label, MailSet, Provider, Role,
};
use mailrs_sync::Offers;

use super::count_badge::CountBadge;
use super::{FolderLook, Mailbox, Standard, describe};
use keys::ListKey;
use mailrs_client::format::{LABEL_COLORS, label_color_name};
use mailrs_client::format::{PALETTE, account_color_index, account_label, palette_name};
use mailrs_client::offered::Filing;
use mailrs_client::settings::{SidebarLayout, Space};
use sections::{Place, Section};
use tree::label_rows;

struct Row {
    row: gtk::ListBoxRow,
    mailbox: Mailbox,
    /// The mailbox's name, kept so the spoken name can be built again
    /// whenever the count beside it changes.
    name: String,
    count: gtk::Label,
    /// How deep the row sits, which folding reads as nesting.
    depth: u32,
    /// The row's key when it can hold subfolders (`Sidebar::foldable`).
    key: Option<String>,
    /// The arrow that folds the subfolders; shown while there are some.
    arrow: Option<gtk::Image>,
}

struct Heading {
    row: gtk::ListBoxRow,
    account_id: AccountId,
    /// What the heading calls the account: its name, or its address.
    name: String,
    /// What a screen reader adds after the row's name.
    description: String,
    count: gtk::Label,
    /// The row's own Rules, Hide My Email and Automatic Reply actions,
    /// gated again by [`Sidebar::regate`] when the account starts.
    actions: gio::SimpleActionGroup,
}

/// Undo Send at the foot of the sidebar, while a message waits out its
/// delay. It slides up into place and back down, over 200 ms.
pub struct UndoPill {
    pub revealer: gtk::Revealer,
    pub button: gtk::Button,
    left: gtk::Label,
}

impl UndoPill {
    fn new() -> UndoPill {
        let left = gtk::Label::builder().css_classes(["undo-left"]).build();
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&gtk::Image::from_icon_name("edit-undo-symbolic"));
        content.append(
            &gtk::Label::builder()
                .label(gettext("Undo Send"))
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        content.append(&left);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["undo-pill"])
            .tooltip_text(gettext("Stop the message from going out"))
            .build();
        // The seconds change every second and the name stays put, so a
        // screen reader is not told each one.
        super::name(&button, &gettext("Undo Send"));
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(200)
            .child(&button)
            .build();
        UndoPill {
            revealer,
            button,
            left,
        }
    }

    /// Sets `left` ("0:07") at the pill's end. Private: go through
    /// `Sidebar::show_undo`, which opens it and keeps the shared foot in
    /// step.
    fn fill(&self, left: &str) {
        if self.left.label() != left {
            self.left.set_label(left);
        }
    }
}

/// The next event, at the foot of the mail sidebar above Undo Send. A
/// click opens it in the calendar.
pub struct NextEvent {
    pub revealer: gtk::Revealer,
    pub button: gtk::Button,
    /// The dressed-up penguin over the card's top edge, in season.
    pub corner: super::seasonal::Corner,
    bar: gtk::Box,
    when: gtk::Label,
    what: gtk::Label,
    /// The tint rule for the event's colour, which gives the bar its
    /// colour through `--cal-colour`.
    css: gtk::CssProvider,
    /// The colour `css` holds, so an unchanged one is not loaded again.
    colour: RefCell<String>,
}

impl NextEvent {
    fn new() -> NextEvent {
        let bar = gtk::Box::builder().css_classes(["bar"]).build();
        let when = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["when"])
            .build();
        let what = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["what"])
            .build();
        let lines = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        lines.append(&when);
        lines.append(&what);
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&bar);
        content.append(&lines);
        content.append(&gtk::Image::from_icon_name("x-office-calendar-symbolic"));
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["next-event"])
            .tooltip_text(gettext("Show in Calendar"))
            .build();
        let corner = super::seasonal::Corner::row();
        let stack = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        stack.append(&corner.widget);
        stack.append(&button);
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::Crossfade)
            .transition_duration(200)
            .child(&stack)
            .build();
        let css = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        NextEvent {
            revealer,
            button,
            corner,
            bar,
            when,
            what,
            css,
            colour: RefCell::default(),
        }
    }

    /// Sets the card's two lines and the event's colour. Private: go
    /// through `Sidebar::show_next`, which opens it and keeps the shared
    /// foot in step.
    fn fill(&self, words: &crate::ui::calendar::next::Words, colour: &str) {
        use crate::ui::calendar::{next, tint};
        if self.when.label() != words.when {
            self.when.set_label(&words.when);
        }
        if self.what.label() != words.what {
            self.what.set_label(&words.what);
        }
        // Loading a provider on the display restyles every widget in every
        // window, and this runs once a minute, so it loads only a new colour.
        if *self.colour.borrow() != colour {
            self.bar
                .set_css_classes(&["bar", tint::css_class(colour).as_str()]);
            self.css
                .load_from_string(&tint::stylesheet(&[colour.to_string()]));
            colour.clone_into(&mut self.colour.borrow_mut());
        }
        super::name(&self.button, &next::spoken(words));
    }
}

/// What one revealer in the foot is doing: `reveals` is where it is
/// headed, `revealed` whether its child is still on screen.
#[derive(Clone, Copy, Debug)]
struct Slot {
    reveals: bool,
    revealed: bool,
}

impl Slot {
    fn of(revealer: &gtk::Revealer) -> Slot {
        Slot {
            reveals: revealer.reveals_child(),
            revealed: revealer.is_child_revealed(),
        }
    }

    /// A closed revealer has no height but still takes the box's
    /// spacing, so it stays hidden unless it opens, shows or closes.
    fn takes_room(self) -> bool {
        self.reveals || self.revealed
    }
}

/// Which parts of the sidebar's foot are visible. Free of GTK state, so
/// a plain test can check the rule; `Sidebar::sync_foot` applies it.
#[derive(Debug)]
struct Foot {
    next: bool,
    undo: bool,
    /// The bar itself, with its padding: hidden while it holds neither.
    shown: bool,
}

impl Foot {
    /// `mail` is whether the Mail space shows: the next-event card
    /// belongs to it alone and goes at once when the calendar opens.
    fn of(mail: bool, next: Slot, undo: Slot) -> Foot {
        let next = mail && next.takes_room();
        let undo = undo.takes_room();
        Foot {
            next,
            undo,
            shown: next || undo,
        }
    }
}

#[cfg(test)]
mod foot_tests {
    use super::{Foot, Slot};

    const CLOSED: Slot = Slot {
        reveals: false,
        revealed: false,
    };
    const OPENING: Slot = Slot {
        reveals: true,
        revealed: false,
    };
    const OPEN: Slot = Slot {
        reveals: true,
        revealed: true,
    };
    const CLOSING: Slot = Slot {
        reveals: false,
        revealed: true,
    };

    #[test]
    fn a_revealer_takes_room_while_it_opens_shows_or_closes() {
        assert!(!CLOSED.takes_room());
        assert!(OPENING.takes_room());
        assert!(OPEN.takes_room());
        assert!(CLOSING.takes_room());
    }

    #[test]
    fn a_closed_revealer_is_hidden_so_the_foot_spacing_goes() {
        let foot = Foot::of(true, OPEN, CLOSED);
        assert_eq!((foot.next, foot.undo, foot.shown), (true, false, true));
        let foot = Foot::of(true, CLOSED, OPENING);
        assert_eq!((foot.next, foot.undo, foot.shown), (false, true, true));
    }

    #[test]
    fn the_foot_stays_until_a_closing_slide_ends() {
        assert!(Foot::of(true, CLOSING, CLOSED).shown);
        assert!(Foot::of(true, CLOSED, CLOSING).shown);
        assert!(!Foot::of(true, CLOSED, CLOSED).shown);
    }

    #[test]
    fn the_calendar_space_hides_the_next_event_at_once() {
        let foot = Foot::of(false, OPEN, CLOSED);
        assert_eq!((foot.next, foot.undo, foot.shown), (false, false, false));
        let foot = Foot::of(false, OPEN, OPEN);
        assert_eq!((foot.next, foot.undo, foot.shown), (false, true, true));
    }
}

pub struct Sidebar {
    pub page: adw::ToolbarView,
    /// The row above the sidebar: window buttons, the switch, the menu
    /// button. The window's main menu button is appended at its end.
    pub header: gtk::Box,
    /// The next event, above Undo Send at the foot of the card. Belongs
    /// to the Mail space only; hidden while the calendar shows.
    pub next: NextEvent,
    /// Undo Send, below the next-event card, at the foot of the card.
    /// Ruling R9 leaves Add Account out of it; the main menu and the
    /// welcome page still open the same picker.
    pub undo: UndoPill,
    /// The bottom bar `next` and `undo` sit in, shared by both spaces.
    /// `sync_foot` hides it whole while it holds neither.
    foot: gtk::Box,
    /// Whether the Mail space shows, which the next-event card needs.
    mail_showing: Cell<bool>,
    /// Whether the Contacts space shows.
    contacts_showing: Cell<bool>,
    /// Whether the Tasks space shows.
    tasks_showing: Cell<bool>,
    task_toggle: adw::Toggle,
    switch_bin: adw::BreakpointBin,
    switch_breakpoint: adw::Breakpoint,
    /// Open tasks due today or before.
    due: Cell<i64>,
    calendar_offered: Cell<bool>,
    /// Switches between the mail and the calendar. Its toggles are named
    /// `mail` and `calendar`; it hides while no account offers a
    /// calendar, and "Mailboxes" shows in its place, since a switch to a
    /// calendar that cannot show anything would only mislead. It hides
    /// too while no account has mail, and "Calendars" shows in its place.
    pub switch: adw::ToggleGroup,
    /// The badge on the Mail toggle and on the Calendar one.
    badges: [(Space, CountBadge); 4],
    /// Unread mail in the unified inbox, for the Mail toggle's badge.
    unread: Cell<i64>,
    /// The accounts whose server has a Junk mailbox, which Empty Junk needs.
    has_junk: RefCell<HashSet<AccountId>>,
    /// The accounts whose Inbox notifications are muted, which their Inbox\n    /// row's menu offers to undo.
    muted_inboxes: RefCell<HashSet<AccountId>>,
    /// The keys of the favorites, which each row's menu adds to or takes from.
    favorites: RefCell<HashSet<String>>,
    /// Invitations waiting for an answer, for the Calendar toggle's.
    waiting: Cell<i64>,
    /// "Mailboxes" or "Calendars" while the switch hides.
    title: gtk::Label,
    /// The mailbox list, or the calendar's own sidebar.
    content: gtk::Stack,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    /// Colours for label icons, rewritten on each rebuild.
    label_css: gtk::CssProvider,
    /// The row the arrow keys last moved the focus to (`mark_keyed`).
    keyed: RefCell<Option<gtk::ListBoxRow>>,
    rows: RefCell<Vec<Row>>,
    files_row: RefCell<Option<gtk::ListBoxRow>>,
    files_up: Cell<bool>,
    on_files: RefCell<Option<Rc<dyn Fn()>>>,
    headings: RefCell<Vec<Heading>>,
    /// What the rows were last built from, to see what a read changed.
    seen: RefCell<Option<diff::Seen>>,
    /// Where the next account row goes while a block is replaced in place.
    insert_at: Cell<Option<i32>>,
    /// Accounts whose sections the user expanded or collapsed.
    expanded: RefCell<HashMap<AccountId, bool>>,
    /// Folders folded shut, by key, as the settings keep them.
    collapsed: RefCell<Vec<String>>,
    /// Saves the folded folders after a change.
    on_fold: Rc<dyn Fn(Vec<String>)>,
    /// Whether sections start open. Unset means open only with one account.
    pub start_expanded: Cell<Option<bool>>,
    muted: Cell<bool>,
    /// Handles mail dropped on a mailbox; true when it was taken.
    on_drop: Rc<dyn Fn(Mailbox) -> bool>,
    /// Handles a label dropped on another label's row.
    on_label_drop: Rc<dyn Fn(LabelDrop)>,
    /// The label being dragged, while one is, so the rows it passes over
    /// can tell it from dragged mail.
    dragging: Rc<RefCell<Option<Dragged>>>,
    /// Drags resting on account headings, waiting to open them.
    holds: Rc<RefCell<Holds>>,
}

/// How long a drag rests on a closed account's heading before it opens.
const HOLD: Duration = Duration::from_millis(2000);

/// Drags resting on account headings, each with the beat after which its
/// account opens, the way Mac's Mail lets a held drop reach a folder that
/// is out of sight. Moving on cancels the beat, a beat that rang takes
/// itself away, and only one can wait because only one pointer exists.
#[derive(Default)]
struct Holds {
    pending: HashMap<AccountId, glib::JoinHandle<()>>,
}

impl Holds {
    /// A drag has come to rest on `account`'s heading: `open` runs after
    /// `after`, unless a `left` says the drag moved on first.
    fn arrived(
        holds: &Rc<RefCell<Self>>,
        context: &glib::MainContext,
        account: AccountId,
        after: Duration,
        open: impl FnOnce() + 'static,
    ) {
        let mut pending = holds.borrow_mut();
        pending.left_all();
        let rang = Rc::clone(holds);
        let handle = context.spawn_local(async move {
            glib::timeout_future(after).await;
            open();
            rang.borrow_mut().left(account);
        });
        pending.pending.insert(account, handle);
    }

    /// The drag left `account`'s heading before its beat was up, or the
    /// beat rang and is over.
    fn left(&mut self, account: AccountId) {
        if let Some(handle) = self.pending.remove(&account) {
            handle.abort();
        }
    }

    /// Only one drag rests anywhere at a time, and no beat outlives the
    /// rows it waited on: `rebuild` tears those down without a goodbye.
    fn left_all(&mut self) {
        for (_, handle) in self.pending.drain() {
            handle.abort();
        }
    }
}

/// A label on the move, by account and id.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dragged {
    account_id: AccountId,
    label_id: String,
}

/// A label dropped on a row of its own account's labels: which one, onto
/// which row, and on which part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelDrop {
    pub account_id: AccountId,
    pub dragged: String,
    pub target: String,
    pub zone: tree::Zone,
}

/// The switch between the spaces, its toggles' contents and the count
/// badge of each. Built once for the sidebar and once for
/// `measure_switch`, so the copy measures what the sidebar draws.
fn build_switch() -> (
    adw::ToggleGroup,
    Vec<adw::ButtonContent>,
    [(Space, CountBadge); 4],
) {
    let switch = adw::ToggleGroup::builder()
        .css_classes(["round", "space-switch"])
        .homogeneous(false)
        .build();
    let mut labels = Vec::new();
    let badges = [
        (Space::Mail, "mail", gettext("Mail"), "mail-unread-symbolic"),
        (
            Space::Calendar,
            "calendar",
            gettext("Calendar"),
            "x-office-calendar-symbolic",
        ),
        (
            Space::Tasks,
            "tasks",
            gettext("Tasks"),
            "penguin-mail-task-symbolic",
        ),
        (
            Space::Contacts,
            "contacts",
            gettext("Contacts"),
            "penguin-mail-ct-person-symbolic",
        ),
    ]
    .map(|(space, name, label, icon)| {
        let content = adw::ButtonContent::builder()
            .icon_name(icon)
            .label(&label)
            .build();
        content.set_halign(gtk::Align::Center);
        // Each toggle counts what waits in the other space, in a small
        // accent pill on the corner of its icon while that space is away,
        // so the count takes no width from the switch.
        let badge = glib::Object::builder::<CountBadge>()
            .property("css-classes", ["space-badge"].as_slice())
            .property("halign", gtk::Align::End)
            .property("valign", gtk::Align::Start)
            .property("can-target", false)
            .property("visible", false)
            .build();
        let child = gtk::Overlay::builder().child(&content).build();
        child.add_overlay(&badge);
        labels.push(content);
        let toggle = adw::Toggle::builder()
            .name(name)
            .label(&label)
            .child(&child)
            .build();
        switch.add(toggle);
        (space, badge)
    });
    switch.set_active_name(Some("mail"));
    (switch, labels, badges)
}

/// The switch's widest width with the longest name open, its height, and
/// its width with every name dropped. Each reading is of a fresh copy in
/// a window of its own: a switch whose open toggle changes answers with the
/// old widths until its next frame, and one outside a window with the
/// unstyled ones. Run again once the stylesheet applies.
fn measure_switch(tasks_enabled: bool) -> (i32, i32, i32) {
    let window = gtk::Window::new();
    let measure = |open: &str, dropped: bool| {
        let (switch, labels, _) = build_switch();
        if !tasks_enabled {
            switch.remove(&switch.toggle_by_name("tasks").unwrap());
        }
        switch.set_active_name(Some(open));
        if dropped {
            for content in &labels {
                content.set_label("");
            }
            switch.add_css_class("compact");
        }
        window.set_child(Some(&switch));
        let width = switch.measure(gtk::Orientation::Horizontal, -1).1;
        (width, switch.measure(gtk::Orientation::Vertical, -1).1)
    };
    // Only the space on screen shows its name, so the widest layout is
    // the one with the longest name open.
    let (mut wide, mut height) = (0, 0);
    for name in ["mail", "calendar", "tasks", "contacts"] {
        if name == "tasks" && !tasks_enabled {
            continue;
        }
        let (width, tall) = measure(name, false);
        (wide, height) = (wide.max(width), height.max(tall));
    }
    let (compact, _) = measure("mail", true);
    window.set_child(gtk::Widget::NONE);
    (wide, height, compact)
}

impl Sidebar {
    pub fn new(
        on_select: impl Fn(Mailbox) + 'static,
        on_drop: impl Fn(Mailbox) -> bool + 'static,
        on_label_drop: impl Fn(LabelDrop) + 'static,
        on_fold: impl Fn(Vec<String>) + 'static,
    ) -> Rc<Sidebar> {
        let list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar", "mailboxes"])
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let title = gtk::Label::builder()
            .label(gettext("Mailboxes"))
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["title"])
            .build();
        let (switch, labels, badges) = build_switch();
        switch.set_valign(gtk::Align::Center);
        switch.set_halign(gtk::Align::Center);
        switch.set_hexpand(true);
        switch.set_visible(false);
        switch.set_active_name(Some("mail"));
        let titles = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        titles.append(&title);
        titles.append(&switch);
        // The row is one box the width of the sidebar, not an
        // `adw::HeaderBar`: a header bar gives its title only what is left
        // on both sides of the centre, which never fits "Calendar" open
        // beside the menu button. The switch takes what is left between the
        // window buttons and the menu button instead.
        let header = gtk::Box::builder()
            .css_classes(["sidebar-bar"])
            .spacing(4)
            .build();
        // An empty set of window buttons would still take a gap.
        let controls = gtk::WindowControls::new(gtk::PackType::Start);
        controls
            .bind_property("empty", &controls, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        header.append(&controls);
        let (wide, height, compact) = measure_switch(true);
        let adaptive = adw::BreakpointBin::builder()
            .child(&titles)
            .width_request(compact)
            .height_request(height)
            .hexpand(true)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            f64::from(wide - 1),
            adw::LengthUnit::Px,
        ));
        for label in &labels {
            narrow.add_setter(label, "label", Some(&"".to_value()));
        }
        narrow.add_setter(
            &switch,
            "css-classes",
            Some(&["round", "space-switch", "compact"].to_value()),
        );
        // The stylesheet may not have applied when the widths above were
        // measured, so measure again once the switch is on screen.
        {
            let narrow = narrow.clone();
            let adaptive = adaptive.downgrade();
            switch.connect_map(move |switch| {
                let switch = switch.downgrade();
                let narrow = narrow.clone();
                let adaptive = adaptive.clone();
                glib::idle_add_local_once(move || {
                    let Some(adaptive) = adaptive.upgrade() else {
                        return;
                    };
                    let Some(switch) = switch.upgrade() else {
                        return;
                    };
                    let (wide, _, compact) =
                        measure_switch(switch.toggle_by_name("tasks").is_some());
                    narrow.set_condition(Some(&adw::BreakpointCondition::new_length(
                        adw::BreakpointConditionLengthType::MaxWidth,
                        f64::from(wide - 1),
                        adw::LengthUnit::Px,
                    )));
                    adaptive.set_width_request(compact);
                });
            });
        }
        adaptive.add_breakpoint(narrow.clone());
        header.append(&adaptive);
        let handle = gtk::WindowHandle::builder().child(&header).build();
        let content = gtk::Stack::builder()
            .hhomogeneous(false)
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .build();
        content.add_named(&scroller, Some("mail"));
        // The sidebar sits inside the window, 8 px from its top, bottom,
        // start and end edges, so the window's background shows round it.
        let page = adw::ToolbarView::builder()
            .css_classes(["sidebar-card"])
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(8)
            .margin_end(8)
            .build();
        page.add_top_bar(&handle);
        page.set_content(Some(&content));
        let next = NextEvent::new();
        let undo = UndoPill::new();
        let foot = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .css_classes(["sidebar-foot"])
            .build();
        foot.append(&next.revealer);
        foot.append(&undo.revealer);
        page.add_bottom_bar(&foot);

        let sidebar = Rc::new(Sidebar {
            page,
            header,
            next,
            undo,
            foot,
            mail_showing: Cell::new(true),
            contacts_showing: Cell::new(false),
            tasks_showing: Cell::new(false),
            task_toggle: switch.toggle_by_name("tasks").unwrap(),
            switch_bin: adaptive,
            switch_breakpoint: narrow,
            due: Cell::new(0),
            calendar_offered: Cell::new(false),
            switch,
            badges,
            unread: Cell::new(0),
            has_junk: RefCell::default(),
            seen: RefCell::default(),
            insert_at: Cell::default(),
            muted_inboxes: RefCell::default(),
            favorites: RefCell::default(),
            waiting: Cell::new(0),
            title,
            content,
            list,
            scroller: scroller.clone(),
            keyed: RefCell::new(None),
            label_css: {
                let css = gtk::CssProvider::new();
                if let Some(display) = gdk::Display::default() {
                    gtk::style_context_add_provider_for_display(
                        &display,
                        &css,
                        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                    );
                }
                css
            },
            rows: RefCell::new(Vec::new()),
            headings: RefCell::new(Vec::new()),
            files_row: RefCell::new(None),
            files_up: Cell::new(false),
            on_files: RefCell::new(None),
            expanded: RefCell::new(HashMap::new()),
            collapsed: RefCell::new(Vec::new()),
            on_fold: Rc::new(on_fold),
            start_expanded: Cell::new(None),
            muted: Cell::new(false),
            on_drop: Rc::new(on_drop),
            on_label_drop: Rc::new(on_label_drop),
            dragging: Rc::default(),
            holds: Rc::default(),
        });
        let weak = Rc::downgrade(&sidebar);
        sidebar.list.connect_row_selected(move |_, row| {
            let (Some(sidebar), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if sidebar.muted.get() {
                return;
            }
            if sidebar.files_row.borrow().as_ref() == Some(row) {
                let open = sidebar.on_files.borrow().clone();
                if let Some(open) = open {
                    open();
                }
                return;
            }
            let chosen = sidebar
                .rows
                .borrow()
                .iter()
                .find(|r| &r.row == row)
                .map(|r| r.mailbox.clone());
            if let Some(mailbox) = chosen {
                on_select(mailbox);
            }
        });
        let weak = Rc::downgrade(&sidebar);
        sidebar.list.connect_row_activated(move |_, row| {
            let Some(sidebar) = weak.upgrade() else {
                return;
            };
            let account = sidebar
                .headings
                .borrow()
                .iter()
                .find(|h| &h.row == row)
                .map(|h| h.account_id);
            if let Some(account_id) = account {
                let open = !sidebar.is_expanded(account_id);
                sidebar.expanded.borrow_mut().insert(account_id, open);
                sidebar.apply_expansion();
            }
        });
        // The list is one Tab stop and the arrows move inside it without
        // opening each mailbox they pass (keys.rs). Capture runs before
        // the list's own key bindings, which would select every row.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&sidebar);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(sidebar) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let focus = focus_at(sidebar.list.upcast_ref());
            let handled = match keys::route(key, state, focus) {
                Some(ListKey::Leave { forward }) => sidebar.leave_list(forward),
                Some(ListKey::Step(step)) => sidebar.step_focus(step),
                Some(ListKey::Open) => sidebar.open_focused(),
                Some(ListKey::Menu) => sidebar.open_options(),
                Some(ListKey::Fold(open)) => sidebar.fold_focused(open),
                None => false,
            };
            if handled {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        sidebar.list.add_controller(keys);
        // A press in the list puts the pointer in charge, so the keyboard's
        // ring goes.
        let press = gtk::GestureClick::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&sidebar);
        press.connect_pressed(move |_, _, _, _| {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.mark_keyed(None);
            }
        });
        sidebar.list.add_controller(press);
        // A slide that closes a revealer ends here, and only then may the
        // revealer and the foot go without cutting it short.
        for revealer in [&sidebar.next.revealer, &sidebar.undo.revealer] {
            let weak = Rc::downgrade(&sidebar);
            revealer.connect_child_revealed_notify(move |_| {
                if let Some(sidebar) = weak.upgrade() {
                    sidebar.sync_foot();
                }
            });
        }
        // Neither the next event nor Undo Send has anything to show yet.
        sidebar.sync_foot();
        sidebar
    }

    /// The list's rows in order.
    fn list_rows(&self) -> Vec<gtk::ListBoxRow> {
        let mut rows = Vec::new();
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
                rows.push(row);
            }
        }
        rows
    }

    /// The row the keyboard focus is on itself, not on a button inside it.
    fn focused_row(&self) -> Option<gtk::ListBoxRow> {
        let focus = self.list.root().and_then(|root| root.focus())?;
        focus
            .downcast::<gtk::ListBoxRow>()
            .ok()
            .filter(|row| row.parent().as_ref() == Some(self.list.upcast_ref()))
    }

    /// Moves the focus out of the list, to the next control after it or
    /// the one before. The list stops taking the focus while the window
    /// looks for that control, so the search passes over its rows.
    fn leave_list(&self, forward: bool) -> bool {
        let Some(root) = self.list.root() else {
            return false;
        };
        let direction = if forward {
            gtk::DirectionType::TabForward
        } else {
            gtk::DirectionType::TabBackward
        };
        self.list.set_can_focus(false);
        if !root.child_focus(direction) {
            // Past the window's last control: start again from its first,
            // as GTK's own Tab does.
            root.set_focus(None::<&gtk::Widget>);
            root.child_focus(direction);
        }
        self.list.set_can_focus(true);
        self.mark_keyed(None);
        true
    }

    /// Moves the focus `step` reachable rows down or up, without
    /// selecting, so nothing loads until Enter or Space.
    fn step_focus(&self, step: i32) -> bool {
        let rows = self.list_rows();
        let reachable: Vec<bool> = rows
            .iter()
            .map(|row| keys::reachable(row_keys(row)))
            .collect();
        let from = self
            .focused_row()
            .or_else(|| self.list.selected_row())
            .and_then(|row| rows.iter().position(|r| *r == row));
        let Some(from) = from else { return false };
        if let Some(to) = keys::step_to(&reachable, from, step) {
            self.mark_keyed(Some(&rows[to]));
            rows[to].grab_focus();
        }
        true
    }

    /// Puts the `keyed` class on the row the arrows moved the focus to,
    /// and takes it off the one before. A row focused by `grab_focus`
    /// carries GTK's focus-visible state, but GTK 4.22 drew libadwaita's
    /// ring only for a row Tab reached (checked 2026-10-05), so the
    /// stylesheet draws the same ring on `.keyed:focus`. A click clears
    /// it, and the ring needs the focus too, so it shows only where the
    /// keyboard is.
    fn mark_keyed(&self, row: Option<&gtk::ListBoxRow>) {
        if let Some(old) = self.keyed.replace(row.cloned()) {
            old.remove_css_class("keyed");
        }
        if let Some(row) = row {
            row.add_css_class("keyed");
        }
    }

    /// Opens the menu of the focused row's options button, the one an
    /// account heading or a label shows on hover. A row without one keeps
    /// the key for its own right-click menu (`context_menu`).
    fn open_options(&self) -> bool {
        let Some(row) = self.focused_row() else {
            return false;
        };
        let mut stack: Vec<gtk::Widget> = row.first_child().into_iter().collect();
        while let Some(widget) = stack.pop() {
            if let Some(button) = widget.downcast_ref::<gtk::MenuButton>() {
                if may_present(button) {
                    button.popup();
                }
                return true;
            }
            stack.extend(widget.next_sibling());
            stack.extend(widget.first_child());
        }
        false
    }

    /// Opens the mailbox under the focus, or opens or closes the account
    /// whose heading has it.
    fn open_focused(&self) -> bool {
        let Some(row) = self.focused_row() else {
            return false;
        };
        if keys::on_enter(row_keys(&row)) == Some(ListKey::Menu) {
            return self.open_options();
        }
        if row.is_selectable() {
            self.list.select_row(Some(&row));
        } else if row.is_activatable() {
            row.activate();
        }
        true
    }

    /// Shows the switch, or the name of the list in its place.
    pub fn set_switch_visible(&self, visible: bool) {
        self.switch.set_visible(visible);
        self.title.set_visible(!visible);
    }

    /// Shows or hides the Calendar toggle: no account offering a calendar
    /// leaves nothing for it to show.
    pub fn set_calendar_offered(&self, offered: bool) {
        self.calendar_offered.set(offered);
        if let Some(toggle) = self.switch.toggle_by_name("calendar") {
            toggle.set_enabled(offered);
        }
    }

    pub fn set_tasks_enabled(&self, enabled: bool) {
        if enabled == self.switch.toggle_by_name("tasks").is_some() {
            return;
        }
        {
            let _freeze = self.switch.freeze_notify();
            if enabled {
                let active = self.switch.active_name();
                let contacts = self.switch.toggle_by_name("contacts").unwrap();
                self.switch.remove(&contacts);
                self.switch.add(self.task_toggle.clone());
                self.switch.add(contacts);
                self.switch.set_active_name(active.as_deref());
            } else {
                self.switch.remove(&self.task_toggle);
            }
        }
        let (wide, _, compact) = measure_switch(enabled);
        self.switch_breakpoint
            .set_condition(Some(&adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                f64::from(wide - 1),
                adw::LengthUnit::Px,
            )));
        self.switch_bin.set_width_request(compact);
        self.sync_badges();
    }

    /// Whether some account offers a calendar.
    pub fn calendar_offered(&self) -> bool {
        self.calendar_offered.get()
    }

    /// Puts the contacts' own sidebar, `content`, in place of the
    /// mailbox list, with no next-event card, as the calendar has none.
    pub fn show_contacts(&self, content: &gtk::Widget) {
        if self.content.child_by_name("contacts").is_none() {
            self.content.add_named(content, Some("contacts"));
        }
        self.content.set_visible_child_name("contacts");
        self.contacts_showing.set(true);
        self.tasks_showing.set(false);
        self.mail_showing.set(false);
        self.title.set_label(&gettext("Contacts"));
        self.sync_foot();
        self.sync_badges();
    }

    /// Puts the tasks' own sidebar, `content`, in place of the mailbox list.
    pub fn show_tasks(&self, content: &gtk::Widget) {
        if self.content.child_by_name("tasks").is_none() {
            self.content.add_named(content, Some("tasks"));
        }
        self.content.set_visible_child_name("tasks");
        self.contacts_showing.set(false);
        self.tasks_showing.set(true);
        self.mail_showing.set(false);
        self.title.set_label(&gettext("Tasks"));
        self.sync_foot();
        self.sync_badges();
    }

    /// The number of open tasks due today or before changed.
    pub fn set_due(&self, count: i64) {
        self.due.set(count);
        self.sync_badges();
    }

    /// Puts the calendar's own sidebar, `content`, in place of the
    /// mailbox list. The foot, shared by both spaces, stays below it, but
    /// the next-event card belongs to Mail alone: the calendar shows the
    /// same event on its own page.
    pub fn show_calendar(&self, content: &gtk::Widget) {
        if self.content.child_by_name("calendar").is_none() {
            self.content.add_named(content, Some("calendar"));
        }
        self.content.set_visible_child_name("calendar");
        self.contacts_showing.set(false);
        self.tasks_showing.set(false);
        self.mail_showing.set(false);
        self.title.set_label(&gettext("Calendars"));
        self.sync_foot();
        self.sync_badges();
    }

    /// Puts the mailbox list back.
    pub fn show_mail(&self) {
        self.content.set_visible_child_name("mail");
        self.contacts_showing.set(false);
        self.tasks_showing.set(false);
        self.mail_showing.set(true);
        self.title.set_label(&gettext("Mailboxes"));
        self.sync_foot();
        self.sync_badges();
    }

    /// Unread mail in the unified inbox changed.
    pub fn set_unread(&self, count: i64) {
        self.unread.set(count);
        self.sync_badges();
    }

    /// The number of invitations waiting for an answer changed.
    pub fn set_waiting(&self, count: i64) {
        self.waiting.set(count);
        self.sync_badges();
    }

    /// Puts each toggle's count on its badge, and in its name, so a
    /// screen reader hears "Mail, 12 unread" where the eye sees the pill.
    fn sync_badges(&self) {
        let on_screen = if self.mail_showing.get() {
            Space::Mail
        } else if self.contacts_showing.get() {
            Space::Contacts
        } else if self.tasks_showing.get() {
            Space::Tasks
        } else {
            Space::Calendar
        };
        let badges = space_badges(
            on_screen,
            self.unread.get(),
            self.waiting.get(),
            self.due.get(),
        );
        // An `adw::Toggle` is not a widget, and the group points each of
        // its buttons' `LabelledBy` at the toggle's content, which wins
        // over a label set later. The buttons are the group's radio
        // children, in the toggles' own order.
        let buttons =
            std::iter::successors(self.switch.first_child(), |child| child.next_sibling())
                .filter(|child| child.accessible_role() == gtk::AccessibleRole::Radio);
        for ((space, badge), button) in self
            .badges
            .iter()
            .filter(|(space, _)| {
                *space != Space::Tasks || self.switch.toggle_by_name("tasks").is_some()
            })
            .zip(buttons)
        {
            let count = match space {
                Space::Mail => badges.mail,
                Space::Calendar => badges.calendar,
                Space::Tasks => badges.tasks,
                Space::Contacts => 0,
            };
            let text = badge_text(count);
            badge.set_label(text.as_deref().unwrap_or_default());
            badge.set_visible(text.is_some());
            button.reset_relation(gtk::AccessibleRelation::LabelledBy);
            let name = toggle_name(*space, count);
            super::name(&button, &name);
            button.set_tooltip_text(Some(&name));
        }
    }

    /// Shows the next-event card and keeps the shared foot in step.
    pub fn show_next(&self, words: &crate::ui::calendar::next::Words, colour: &str) {
        self.next.fill(words, colour);
        self.open(&self.next.revealer);
    }

    /// Takes the next-event card away. The foot follows once the card
    /// has faded out.
    pub fn hide_next(&self) {
        self.next.revealer.set_reveal_child(false);
        self.sync_foot();
    }

    /// Shows the Undo Send pill and keeps the shared foot in step.
    pub fn show_undo(&self, left: &str) {
        self.undo.fill(left);
        self.open(&self.undo.revealer);
    }

    /// Takes the Undo Send pill away. The foot follows once the pill has
    /// slid down.
    pub fn hide_undo(&self) {
        self.undo.revealer.set_reveal_child(false);
        self.sync_foot();
    }

    /// Makes room for `revealer` before telling it to open: a revealer
    /// that is not on screen jumps to open with no transition.
    fn open(&self, revealer: &gtk::Revealer) {
        if revealer.reveals_child() {
            return;
        }
        let opening = Slot {
            reveals: true,
            revealed: revealer.is_child_revealed(),
        };
        let slot = |r: &gtk::Revealer| if r == revealer { opening } else { Slot::of(r) };
        self.apply(Foot::of(
            self.mail_showing.get(),
            slot(&self.next.revealer),
            slot(&self.undo.revealer),
        ));
        revealer.set_reveal_child(true);
    }

    /// Shows the foot (the border and the padding round it, `.sidebar-foot`)
    /// and each revealer in it only while they have something on screen,
    /// so the box's spacing falls only between two that both show.
    fn sync_foot(&self) {
        self.apply(Foot::of(
            self.mail_showing.get(),
            Slot::of(&self.next.revealer),
            Slot::of(&self.undo.revealer),
        ));
    }

    fn apply(&self, foot: Foot) {
        self.next.revealer.set_visible(foot.next);
        self.undo.revealer.set_visible(foot.undo);
        self.foot.set_visible(foot.shown);
    }

    fn is_expanded(&self, account_id: AccountId) -> bool {
        let default = self
            .start_expanded
            .get()
            .unwrap_or(self.headings.borrow().len() <= 1);
        self.expanded
            .borrow()
            .get(&account_id)
            .copied()
            .unwrap_or(default)
    }

    /// Opens or closes the account or the folder under the focus, for
    /// Right and Left (the other way round in a right-to-left language).
    fn fold_focused(&self, open: bool) -> bool {
        let open = open != (self.list.direction() == gtk::TextDirection::Rtl);
        let Some(row) = self.focused_row() else {
            return false;
        };
        let heading = self
            .headings
            .borrow()
            .iter()
            .find(|h| h.row == row)
            .map(|h| h.account_id);
        if let Some(account_id) = heading {
            self.expanded.borrow_mut().insert(account_id, open);
            self.apply_expansion();
            return true;
        }
        let key = self
            .rows
            .borrow()
            .iter()
            .find(|r| r.row == row && r.arrow.as_ref().is_some_and(|a| a.can_target()))
            .and_then(|r| r.key.clone());
        let Some(key) = key else { return false };
        self.fold(&key, open);
        true
    }

    /// Opens (true) or folds the subfolders of the folder with `key`, and saves it.
    fn fold(&self, key: &str, open: bool) {
        let mut collapsed = self.collapsed.borrow().clone();
        collapsed.retain(|k| k != key);
        if !open {
            collapsed.push(key.to_string());
        }
        *self.collapsed.borrow_mut() = collapsed.clone();
        (self.on_fold)(collapsed);
        self.apply_expansion();
    }

    /// Lets the folder row `row` fold its subfolders: gives it a disclosure
    /// arrow in the gutter left of its icon. Call it last, since the arrow
    /// becomes the row's first child.
    fn foldable(self: &Rc<Self>, row: &gtk::ListBoxRow, key: String) {
        let Some(content) = row.child().and_downcast::<gtk::Box>() else {
            return;
        };
        // The 20 px arrow (`.fold-arrow`) and the 10 px spacing take the 30 px the indent gave the icon.
        content.set_margin_start(content.margin_start() - 30);
        let arrow = gtk::Image::builder()
            .icon_name("penguin-mail-chevron-down-symbolic")
            .css_classes(["fold-arrow"])
            .can_target(false)
            .opacity(0.0)
            .build();
        content.prepend(&arrow);
        let click = gtk::GestureClick::new();
        let (weak, at) = (Rc::downgrade(self), key.clone());
        click.connect_pressed(move |click, _, _, _| {
            click.set_state(gtk::EventSequenceState::Claimed);
            if let Some(sidebar) = weak.upgrade() {
                let open = sidebar.collapsed.borrow().contains(&at);
                sidebar.fold(&at, open);
            }
        });
        arrow.add_controller(click);
        if let Some(entry) = self.rows.borrow_mut().iter_mut().find(|r| &r.row == row) {
            entry.key = Some(key);
            entry.arrow = Some(arrow);
        }
    }

    /// Opens one account because a drag rested on its heading for a beat.
    /// An account that is open already keeps its peace.
    fn open_under_hold(&self, account_id: AccountId) {
        if self.is_expanded(account_id) {
            return;
        }
        self.expanded.borrow_mut().insert(account_id, true);
        self.apply_expansion();
    }

    /// Shows or hides each account's rows. The selected row always stays visible.
    fn apply_expansion(&self) {
        let selected = self.list.selected_row();
        // An open account's mailboxes run straight into the next heading,
        // so that heading gets space above it. Closed accounts stay flush,
        // on the same pitch as the mailboxes.
        let mut after_open = false;
        for heading in self.headings.borrow().iter() {
            let open = self.is_expanded(heading.account_id);
            if after_open {
                heading.row.add_css_class("after-open");
            } else {
                heading.row.remove_css_class("after-open");
            }
            after_open = open;
            heading
                .row
                .update_state(&[gtk::accessible::State::Expanded(Some(open))]);
            heading
                .count
                .set_visible(!open && heading.count.label() != "0");
            let rows = self.rows.borrow();
            let mine: Vec<&Row> = rows
                .iter()
                .filter(|r| {
                    r.mailbox.account() == Some(heading.account_id)
                        && r.row.index() > heading.row.index()
                })
                .collect();
            let shape: Vec<_> = mine.iter().map(|r| (r.depth, r.key.as_deref())).collect();
            let collapsed = self.collapsed.borrow();
            for (row, fold) in mine.iter().zip(tree::fold(&shape, &collapsed)) {
                row.row
                    .set_visible((open && !fold.hidden) || selected.as_ref() == Some(&row.row));
                let Some(arrow) = &row.arrow else { continue };
                let shut = row.key.as_ref().is_some_and(|k| collapsed.contains(k));
                // Hidden, not removed, so every icon in the column keeps its place.
                arrow.set_can_target(fold.parent);
                arrow.set_opacity(if fold.parent { 0.6 } else { 0.0 });
                arrow.set_icon_name(Some(match shut {
                    true => "penguin-mail-chevron-right-symbolic",
                    false => "penguin-mail-chevron-down-symbolic",
                }));
                let tip = match shut {
                    true => gettext("Show the folders in {folder}"),
                    false => gettext("Hide the folders in {folder}"),
                };
                arrow.set_tooltip_text(
                    fold.parent
                        .then(|| fill(&tip, &[("folder", &row.name)]))
                        .as_deref(),
                );
                row.row.update_state(&[gtk::accessible::State::Expanded(
                    fold.parent.then_some(!shut),
                )]);
            }
        }
    }

    /// Sets each account heading's own Rules, Hide My Email and Automatic
    /// Reply actions from what `offers` says now, without rebuilding
    /// anything else. `read_accounts` calls this every time, even while a
    /// search on screen skips the rest of a rebuild, so an account that
    /// starts mid-search does not leave its menu gated at "everything".
    pub fn regate(&self, offers: impl Fn(AccountId) -> Offers) {
        for heading in self.headings.borrow().iter() {
            for (name, enabled) in
                mailrs_client::offered::account_menu_actions(offers(heading.account_id))
            {
                if let Some(action) = heading
                    .actions
                    .lookup_action(name)
                    .and_downcast::<gio::SimpleAction>()
                {
                    action.set_enabled(enabled);
                }
            }
        }
    }

    /// Brings the rows in line with `accounts`: every row after a change
    /// outside the accounts, only the changed accounts' blocks after one
    /// inside them, and none when nothing changed. `selected` is kept
    /// selected when it still exists. `extras` holds the VIPs by address
    /// and name, and `offers` says what each account offers, which words
    /// its menu.
    pub fn rebuild(
        self: &Rc<Self>,
        accounts: &[(Account, Vec<Label>)],
        extras: &Extras,
        selected: &Mailbox,
        offers: impl Fn(AccountId) -> Offers,
    ) {
        let seen = diff::Seen::of(accounts, extras, &offers);
        let change = match self.seen.borrow().as_ref() {
            Some(old) => diff::diff(old, &seen),
            None => diff::Change::Everything,
        };
        *self.seen.borrow_mut() = Some(seen);
        *self.has_junk.borrow_mut() = accounts
            .iter()
            .filter(|(_, labels)| labels.iter().any(|l| l.role == Some(Role::Junk)))
            .map(|(account, _)| account.id)
            .collect();
        *self.muted_inboxes.borrow_mut() = extras.muted_inboxes.clone();
        *self.favorites.borrow_mut() = extras
            .sidebar
            .favorites()
            .into_iter()
            .map(|favorite| favorite.key)
            .collect();
        *self.collapsed.borrow_mut() = extras.sidebar.collapsed.clone();
        // Keep the scroll position.
        let scrolled = self.scroller.vadjustment().value();
        self.muted.set(true);
        match change {
            diff::Change::Nothing => {}
            diff::Change::Accounts(changed) => self.patch(accounts, extras, &changed, &offers),
            diff::Change::Everything => self.build_all(accounts, extras, &offers),
        }
        // Every label's colour, since a favorite wears it while the label's
        // own row or account is hidden.
        let colors: HashSet<String> = accounts
            .iter()
            .flat_map(|(_, labels)| labels)
            .filter_map(|label| css_hex(label.color.as_deref()?))
            .collect();
        let rules: String = colors
            .iter()
            .map(|color| format!(".label-color-{color} {{ color: #{color}; }}\n"))
            .collect();
        self.label_css.load_from_string(&rules);
        self.select(selected);
        self.apply_expansion();
        self.muted.set(false);
        // The new rows get their height, and selecting a row scrolls to it,
        // a moment later; put the view back once that has happened.
        let adjustment = self.scroller.vadjustment();
        glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
            adjustment.set_value(scrolled);
        });
    }

    /// Replaces the block of each account in `changed` where it stands.
    fn patch(
        self: &Rc<Self>,
        accounts: &[(Account, Vec<Label>)],
        extras: &Extras,
        changed: &[AccountId],
        offers: &impl Fn(AccountId) -> Offers,
    ) {
        for id in changed {
            self.holds.borrow_mut().left(*id);
            let Some(heading) = self
                .headings
                .borrow()
                .iter()
                .position(|h| h.account_id == *id)
            else {
                continue;
            };
            let start = self.headings.borrow()[heading].row.index();
            // A block runs to the next heading, or to the end of the list.
            let mut stale = Vec::new();
            let mut at = start;
            while let Some(row) = self.list.row_at_index(at) {
                if at > start && row.has_css_class("account-heading") {
                    break;
                }
                stale.push(row);
                at += 1;
            }
            for row in &stale {
                self.list.remove(row);
            }
            self.rows.borrow_mut().retain(|r| !stale.contains(&r.row));
            self.headings.borrow_mut().retain(|h| h.account_id != *id);
            let Some((account, labels)) = accounts.iter().find(|(a, _)| a.id == *id) else {
                continue;
            };
            self.insert_at.set(Some(start));
            self.add_account(account, labels, extras, offers(*id));
            self.insert_at.set(None);
        }
        // New rows came in at the end of the vectors, which follow the list.
        self.rows.borrow_mut().sort_by_key(|r| r.row.index());
        self.headings.borrow_mut().sort_by_key(|h| h.row.index());
    }

    /// Builds every row again.
    fn build_all(
        self: &Rc<Self>,
        accounts: &[(Account, Vec<Label>)],
        extras: &Extras,
        offers: &impl Fn(AccountId) -> Offers,
    ) {
        let vips = &extras.vips;
        // A beat waits on a heading row, and every one of those is about
        // to be torn down; a drag still resting on one gets no `leave`
        // from its own corpse, so its beat is cancelled here.
        self.holds.borrow_mut().left_all();
        self.list.remove_all();
        self.rows.borrow_mut().clear();
        self.headings.borrow_mut().clear();
        if extras.sidebar.visible("section:favorites", true) {
            let title = section_title(&Section::Favorites.title());
            self.list.append(&title);
            if let Some(favorites) = &extras.sidebar.favorites {
                let choices = mailbox_choices(accounts, &extras.smart, vips);
                for favorite in favorites {
                    if favorite.key == "vips" && favorite.name.is_empty() {
                        self.add_place(Place::Vips, vips);
                    } else if let Some(choice) =
                        choices.iter().find(|choice| choice.key == favorite.key)
                    {
                        let name = if favorite.name.is_empty() {
                            &choice.name
                        } else {
                            &favorite.name
                        };
                        let (icon, color) = favorite_look(choice, accounts, offers);
                        let row = self.add_mailbox(
                            choice.mailbox.clone(),
                            name,
                            icon,
                            0,
                            Some(&favorite.key),
                        );
                        if let Some(color) = color
                            && let Some(icon) = row.child().and_then(|c| c.first_child())
                        {
                            icon.add_css_class(&format!("label-color-{color}"));
                        }
                        // Two accounts each have a Sent, so the row says
                        // whose it is.
                        if accounts.len() > 1
                            && let Some(id) = choice.mailbox.account()
                        {
                            let label = account_label(id);
                            show_whose(&row, name, &label.short);
                            let whose = format!("{name}, {}", label.full);
                            row.set_tooltip_text(Some(&whose));
                            super::name(&row, &whose);
                            if let Some(row) = self.rows.borrow_mut().last_mut() {
                                row.name = whose;
                            }
                        }
                        if favorite.key == "all:flagged" {
                            self.add_place(Place::FlagColors, vips);
                        }
                    }
                }
            } else {
                for &place in sections::LAYOUT[0].1 {
                    self.add_place(place, vips);
                }
            }
            if self.rows.borrow().is_empty() {
                self.list.remove(&title);
            }
        }
        if extras.sidebar.visible("section:mailboxes", true) {
            self.list
                .append(&section_title(&Section::Mailboxes.title()));
            let mut places: Vec<Place> = [
                Place::Unified(Standard::Inbox),
                Place::Unified(Standard::Flagged),
                Place::FollowUp,
            ]
            .into_iter()
            .chain(sections::LAYOUT[1].1.iter().copied())
            .collect();
            places.sort_by_key(|place| {
                extras
                    .sidebar
                    .mailboxes
                    .iter()
                    .position(|key| key == &place.key())
            });
            for place in places {
                let by_default = !matches!(
                    place,
                    Place::Unified(Standard::Inbox | Standard::Flagged) | Place::FollowUp
                );
                if extras.sidebar.visible(&place.key(), by_default) {
                    self.add_place(place, vips);
                    if place == Place::Unified(Standard::Flagged) {
                        self.add_place(Place::FlagColors, vips);
                    }
                }
            }
        }
        // Not a mailbox, so hiding that section leaves it.
        self.add_files_row();
        if !extras.smart.is_empty() && extras.sidebar.visible("section:smart", true) {
            self.list.append(&section_title(&Section::Smart.title()));
            for smart in &extras.smart {
                let mailbox = Mailbox::Smart(smart.clone());
                let key = format!("smart:{}", smart.id);
                if extras.sidebar.visible(&key, true) {
                    let icon = "folder-saved-search-symbolic";
                    let row = self.add_mailbox(mailbox, &smart.name, icon, 0, None);
                    smart_menu(&row, &smart.id, &self.favorite_item(&key));
                }
            }
        }
        if !accounts.is_empty() && extras.sidebar.visible("section:accounts", true) {
            // The rows above list every account at once. This says what
            // the ones below are, rather than leaving a reader to work it
            // out from the addresses.
            self.list.append(&section_title(&Section::Accounts.title()));
        }
        let show_accounts = extras.sidebar.visible("section:accounts", true);
        for (account, labels) in accounts.iter().filter(|_| show_accounts) {
            self.add_account(account, labels, extras, offers(account.id));
        }
    }

    /// Adds a heading or mailbox row at the end of the list, or at the
    /// place a block being replaced came from.
    fn put(&self, row: &gtk::ListBoxRow) {
        match self.insert_at.get() {
            Some(at) => {
                self.list.insert(row, at);
                self.insert_at.set(Some(at + 1));
            }
            None => self.list.append(row),
        }
    }

    /// Adds one account's block: its heading, its mailboxes and its labels.
    fn add_account(
        self: &Rc<Self>,
        account: &Account,
        labels: &[Label],
        extras: &Extras,
        account_offers: Offers,
    ) {
        let root = format!("account:{}", account.key().to_ascii_lowercase());
        if !extras.sidebar.visible(&root, true) {
            return;
        }
        let shown = extras.names.get(&account.id);
        let (row, count, actions) = heading(
            account,
            shown,
            account_offers,
            extras.not_downloading.contains(&account.id),
            extras.switchable.contains(&account.id),
        );
        // A drag held on a closed heading opens the account after a
        // beat. The heading itself is not a mailbox, so releasing on
        // it never drops anything: the drop is left to the rows the
        // opening reveals, as in Mac's Mail. The target still says
        // MOVE on entry because refusing there would blind it to the
        // resting drag; the always-false drop below is the truer word.
        let (dragging, weak) = (Rc::clone(&self.dragging), Rc::downgrade(self));
        let account_id = account.id;
        let heading_drop = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let holds = Rc::clone(&self.holds);
        let enter_holds = Rc::clone(&holds);
        heading_drop.connect_enter(move |target, _, _| {
            if dragging.borrow().is_some()
                || !weak
                    .upgrade()
                    .is_some_and(|sidebar| !sidebar.is_expanded(account_id))
            {
                target.reject();
                return gdk::DragAction::empty();
            }
            let opener = weak.clone();
            Holds::arrived(
                &enter_holds,
                &glib::MainContext::default(),
                account_id,
                HOLD,
                move || {
                    if let Some(sidebar) = opener.upgrade() {
                        sidebar.open_under_hold(account_id);
                    }
                },
            );
            gdk::DragAction::MOVE
        });
        let (leave_holds, drop_holds) = (Rc::clone(&holds), holds);
        heading_drop.connect_leave(move |_| {
            leave_holds.borrow_mut().left(account_id);
        });
        heading_drop.connect_drop(move |_, _, _, _| {
            drop_holds.borrow_mut().left(account_id);
            false
        });
        row.add_controller(heading_drop);
        self.put(&row);
        self.headings.borrow_mut().push(Heading {
            row,
            account_id: account.id,
            name: shown.unwrap_or(&account.email).clone(),
            description: heading_description(account),
            count,
            actions,
        });
        let mut order = extras
            .label_order
            .get(&account.id)
            .cloned()
            .unwrap_or_default();
        if let Some(ids) = extras.sidebar.label_order.get(&root) {
            order = ids
                .iter()
                .enumerate()
                .map(|(position, id)| (id.clone(), position as i64))
                .collect();
        }
        let rows = label_rows(labels, &order);
        let add_labels = |under| {
            for entry in rows.iter().filter(|row| row.under == under) {
                let label = entry.label;
                if !extras
                    .sidebar
                    .visible(&format!("{root}:label:{}", label.id), true)
                {
                    continue;
                }
                let mailbox = Mailbox::Label {
                    account_id: account.id,
                    label_id: label.id.clone(),
                    name: label.name.replace('/', " › "),
                };
                let dest = mailbox.clone();
                let row = match entry.opens {
                    true => self.add_mailbox(
                        mailbox,
                        entry.leaf,
                        label_icon(account_offers),
                        entry.depth,
                        None,
                    ),
                    false => self.add_group(mailbox, entry.leaf, entry.depth),
                };
                if let Some(color) = label.color.as_deref().and_then(css_hex)
                    && let Some(icon) = row.child().and_then(|c| c.first_child())
                {
                    let class = format!("label-color-{color}");
                    icon.add_css_class(&class);
                }
                let moves = tree::moves(&rows, &label.id);
                let key = format!("{root}:label:{}", label.id);
                label_menu(
                    &row,
                    account.id,
                    label,
                    Filing::of([account_offers]),
                    moves,
                    account_offers.label_colors,
                    entry.opens.then(|| self.favorite_item(&key)),
                );
                self.label_drag(&row, account.id, &label.id, entry.opens.then_some(dest));
                self.foldable(&row, key);
            }
        };
        let mut roots: Vec<(String, Mailbox, String, &'static str, Option<Role>)> = Standard::ALL
            .into_iter()
            .map(|which| {
                let role = match which.set() {
                    MailSet::Role(role) => Some(role),
                    _ => None,
                };
                (
                    format!("{root}:{}", which.key()),
                    Mailbox::Standard {
                        account_id: account.id,
                        which,
                    },
                    which.name(),
                    which.icon(),
                    role,
                )
            })
            .chain(Folder::ALL.into_iter().map(|folder| {
                let role = match folder {
                    Folder::Archive => Role::Archive,
                    Folder::Junk => Role::Junk,
                    Folder::Trash => Role::Trash,
                    Folder::AllMail => Role::All,
                };
                (
                    format!("{root}:{folder:?}"),
                    Mailbox::Folder {
                        account_id: Some(account.id),
                        folder,
                    },
                    folder.name(),
                    folder.icon(),
                    Some(role),
                )
            }))
            .collect();
        if account.provider == Provider::Local {
            roots.retain(|(_, mailbox, _, _, _)| mailbox.holds_imported());
        }
        if let Some(order) = extras.sidebar.account_roots.get(&root) {
            roots.sort_by_key(|(key, _, _, _, _)| order.iter().position(|item| item == key));
        }
        for (key, mailbox, name, icon, role) in roots {
            if extras.sidebar.visible(&key, true) {
                let row = self.add_mailbox(mailbox, &name, icon, 1, Some(&key));
                if role.is_some() {
                    self.foldable(&row, key.clone());
                }
            }
            if let Some(role) = role {
                add_labels(Some(role));
            }
        }
        add_labels(None);
        // Tags follow the folders, flat, with no drag and only Favorites in
        // their menu: they cannot nest or move, and the person makes and
        // renames them in Outlook.
        for tag in tree::tag_rows(labels) {
            let key = format!("{root}:label:{}", tag.id);
            if !extras.sidebar.visible(&key, true) {
                continue;
            }
            let mailbox = Mailbox::Label {
                account_id: account.id,
                label_id: tag.id.clone(),
                name: tag.name.clone(),
            };
            let icon = "penguin-mail-tag-symbolic";
            let row = self.add_mailbox(mailbox, &tag.name, icon, 1, Some(&key));
            if let Some(color) = tag.color.as_deref().and_then(css_hex)
                && let Some(icon) = row.child().and_then(|c| c.first_child())
            {
                let class = format!("label-color-{color}");
                icon.add_css_class(&class);
            }
        }
    }

    /// Adds the row, or the run of rows, that one place in the layout
    /// stands for.
    fn add_place(&self, place: Place, vips: &[(String, String)]) {
        let key = place.key();
        let key = Some(key.as_str());
        match place {
            Place::Unified(which) => {
                self.add_mailbox(
                    Mailbox::Unified(which),
                    &which.unified_name(),
                    which.icon(),
                    0,
                    key,
                );
            }
            Place::Vips => {
                if vips.is_empty() {
                    return;
                }
                let everyone = Mailbox::Vips {
                    emails: vips.iter().map(|(e, _)| e.clone()).collect(),
                    name: gettext("VIPs"),
                };
                let row = self.add_mailbox(everyone, &gettext("VIPs"), "starred-symbolic", 0, None);
                if let Some(icon) = row.child().and_then(|c| c.first_child()) {
                    icon.add_css_class("sidebar-vip");
                }
                for (email, name) in vips {
                    let person = Mailbox::Vips {
                        emails: vec![email.clone()],
                        name: name.clone(),
                    };
                    let icon = "penguin-mail-ct-person-symbolic";
                    let row = self.add_mailbox(person, name, icon, 1, None);
                    let menu = gio::Menu::new();
                    let item = gio::MenuItem::new(Some(&gettext("Remove from VIPs")), None);
                    item.set_action_and_target_value(
                        Some("win.vip-remove"),
                        Some(&email.to_variant()),
                    );
                    menu.append_item(&item);
                    context_menu(&row, &menu);
                }
            }
            Place::FlagColors => {
                // One row per flag colour in use, as Apple Mail shows them.
                for color in FlagColor::ALL {
                    let row = self.add_mailbox(
                        Mailbox::Flag(color),
                        &color.name(),
                        "penguin-mail-flag-symbolic",
                        1,
                        None,
                    );
                    if let Some(icon) = row.child().and_then(|c| c.first_child()) {
                        icon.add_css_class(&format!("flag-{}", color.as_str()));
                    }
                }
            }
            Place::Outbox => {
                // Send Later has the tray with an arrow, which the mockup
                // pictures; the Outbox has a tray holding a letter, and
                // `set_counts` swaps in a warning while a send has failed.
                self.add_mailbox(
                    Mailbox::Outbox,
                    &gettext("Outbox"),
                    sections::outbox_icon(0),
                    0,
                    key,
                );
            }
            Place::Scheduled => {
                self.add_mailbox(
                    Mailbox::Scheduled,
                    &gettext("Send Later"),
                    "penguin-mail-outbox-symbolic",
                    0,
                    key,
                );
            }
            Place::Reminders => {
                self.add_mailbox(
                    Mailbox::Reminders,
                    &gettext("Remind Me"),
                    "alarm-symbolic",
                    0,
                    key,
                );
            }
            Place::FollowUp => {
                self.add_mailbox(
                    Mailbox::FollowUp,
                    &gettext("Follow Up"),
                    "appointment-soon-symbolic",
                    0,
                    key,
                );
            }
            Place::Folder(folder) => {
                let mailbox = Mailbox::Folder {
                    account_id: None,
                    folder,
                };
                self.add_mailbox(mailbox, &folder.name(), folder.icon(), 0, key);
            }
        }
    }

    /// Adds a mailbox row. `depth` indents it: 0 for the unified views, 1
    /// for an account's mailboxes, and one more per level of label nesting.
    /// `key` names it among the favorites, and is none for a row that cannot
    /// be one or whose own menu says so.
    fn add_mailbox(
        &self,
        mailbox: Mailbox,
        name: &str,
        icon: &str,
        depth: u32,
        key: Option<&str>,
    ) -> gtk::ListBoxRow {
        let empty_junk = match &mailbox {
            Mailbox::Folder {
                account_id: Some(id),
                folder: Folder::Junk,
            } => self.has_junk.borrow().contains(id),
            Mailbox::Folder {
                account_id: None,
                folder: Folder::Junk,
            } => !self.has_junk.borrow().is_empty(),
            _ => true,
        };
        let muted = inbox_is_muted(&mailbox, &self.muted_inboxes.borrow());
        let menu = folder_menu(&mailbox, empty_junk, muted);
        let flagged = mailbox == Mailbox::Unified(Standard::Flagged);
        let row = self.add_row(mailbox, name, icon, depth, true);
        if flagged && let Some(icon) = row.child().and_then(|c| c.first_child()) {
            // The Flagged row wears the same orange as each flag colour
            // under it, so the two read as one idea.
            icon.add_css_class("flag-orange");
        }
        if muted && let Some(content) = row.child().and_downcast::<gtk::Box>() {
            // Before the count, which `row_menu` moves to the row's end.
            let mark = gtk::Image::builder()
                .icon_name("notifications-disabled-symbolic")
                .css_classes(["muted-mark"])
                .tooltip_text(gettext("Notifications muted"))
                .build();
            super::name(&mark, &gettext("Notifications muted"));
            content.insert_child_after(
                &mark,
                content
                    .first_child()
                    .and_then(|i| i.next_sibling())
                    .as_ref(),
            );
        }
        let menu = match key {
            Some(key) => {
                let menu = menu.unwrap_or_default();
                favorite_section(&menu, &self.favorite_item(key));
                Some(menu)
            }
            None => menu,
        };
        if let Some(menu) = menu {
            row_menu(&row, &menu, Filing::Folders, name);
        }
        row
    }

    /// Add to Favorites for the mailbox `key`, or Remove from Favorites
    /// when it is one.
    fn favorite_item(&self, key: &str) -> gio::MenuItem {
        let add = !self.favorites.borrow().contains(key);
        let text = match add {
            true => gettext("Add to Favorites"),
            false => gettext("Remove from Favorites"),
        };
        let item = gio::MenuItem::new(Some(&text), None);
        item.set_action_and_target_value(Some("win.favorite"), Some(&(key, add).to_variant()));
        item
    }

    /// Adds a row for a group, a server folder that holds only other
    /// folders. It indents and closes with its account like a mailbox, so
    /// the folders under it nest, but nothing selects or opens it and it
    /// takes no dropped mail.
    fn add_group(&self, mailbox: Mailbox, name: &str, depth: u32) -> gtk::ListBoxRow {
        let row = self.add_row(mailbox, name, "folder-symbolic", depth, false);
        row.set_tooltip_text(Some(&gettext("Holds folders, not mail")));
        // The keys stop on it and Enter opens its menu (`row_keys`).
        row.add_css_class(GROUP_CLASS);
        // Grayed, as Thunderbird draws a folder that holds no mail.
        if let Some(content) = row.child() {
            content.add_css_class("dim-label");
        }
        row
    }

    /// Lets a label row be dragged within its account's labels, and take
    /// a dragged label before it, after it, or inside it. With `mail`, the
    /// mailbox the row opens, it takes dragged mail too, as every mailbox
    /// row does; a group opens none and takes none.
    fn label_drag(
        &self,
        row: &gtk::ListBoxRow,
        account_id: AccountId,
        label_id: &str,
        mail: Option<Mailbox>,
    ) {
        let here = Dragged {
            account_id,
            label_id: label_id.to_string(),
        };
        let source = gtk::DragSource::new();
        source.set_actions(gdk::DragAction::MOVE);
        source.connect_prepare(|_, _, _| {
            Some(gdk::ContentProvider::for_value(&DRAG_LABEL.to_value()))
        });
        let (dragging, dragged, weak) = (Rc::clone(&self.dragging), here.clone(), row.downgrade());
        source.connect_drag_begin(move |source, _| {
            *dragging.borrow_mut() = Some(dragged.clone());
            if let Some(row) = weak.upgrade() {
                source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), 0, 0);
            }
        });
        let dragging = Rc::clone(&self.dragging);
        source.connect_drag_end(move |_, _, _| {
            dragging.borrow_mut().take();
        });
        row.add_controller(source);

        // Some(true) for another label of this account, Some(false) for a
        // label that cannot land here, None for mail.
        let dragging = Rc::clone(&self.dragging);
        let label_over = move || -> Option<bool> {
            let dragging = dragging.borrow();
            let dragged = dragging.as_ref()?;
            Some(dragged.account_id == here.account_id && dragged.label_id != here.label_id)
        };
        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let (over, takes_mail) = (label_over.clone(), mail.is_some());
        target.connect_enter(move |target, _, _| match over().unwrap_or(takes_mail) {
            true => gdk::DragAction::MOVE,
            false => {
                target.reject();
                gdk::DragAction::empty()
            }
        });
        let weak = row.downgrade();
        target.connect_motion(move |_, _, y| {
            if let (Some(true), Some(row)) = (label_over(), weak.upgrade()) {
                show_zone(&row, Some(tree::zone(y, f64::from(row.height()))));
            }
            gdk::DragAction::MOVE
        });
        let weak = row.downgrade();
        target.connect_leave(move |_| {
            if let Some(row) = weak.upgrade() {
                show_zone(&row, None);
            }
        });
        let (dragging, weak) = (Rc::clone(&self.dragging), row.downgrade());
        let (on_label_drop, on_drop) = (Rc::clone(&self.on_label_drop), Rc::clone(&self.on_drop));
        let target_id = label_id.to_string();
        target.connect_drop(move |_, value, _, y| {
            let Some(row) = weak.upgrade() else {
                return false;
            };
            show_zone(&row, None);
            // Cloned out, so the callbacks below may start another drag.
            let dragged = dragging.borrow().clone();
            match (dragged, value.get::<String>().ok().as_deref()) {
                (Some(dragged), Some(DRAG_LABEL)) if dragged.account_id == account_id => {
                    on_label_drop(LabelDrop {
                        account_id,
                        dragged: dragged.label_id,
                        target: target_id.clone(),
                        zone: tree::zone(y, f64::from(row.height())),
                    });
                    true
                }
                (None, Some(DRAG_MAIL)) => mail.clone().is_some_and(|mailbox| on_drop(mailbox)),
                _ => false,
            }
        });
        row.add_controller(target);
    }

    /// Adds a row. `opens` is false for a row that only groups others.
    fn add_row(
        &self,
        mailbox: Mailbox,
        name: &str,
        icon: &str,
        depth: u32,
        opens: bool,
    ) -> gtk::ListBoxRow {
        // 12 px puts the icon inside the row's own left edge, which
        // `.mailboxes > row`'s 8 px margin already sets 8 px in from the
        // card; 10 px of spacing then lands the name 38 px into the row,
        // as the mockup draws both.
        let content = gtk::Box::builder()
            .spacing(10)
            .margin_start(12 + 18 * depth as i32)
            .css_classes(["mailbox-row"])
            .build();
        content.append(&gtk::Image::from_icon_name(icon));
        content.append(
            &gtk::Label::builder()
                .label(name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build(),
        );
        let count = gtk::Label::builder()
            .css_classes(["count"])
            .visible(false)
            .build();
        content.append(&count);
        let row = gtk::ListBoxRow::builder()
            .child(&content)
            .visible(!sections::hidden_until_used(&mailbox))
            .selectable(opens)
            .activatable(opens)
            .build();
        // A label row takes mail through `label_drag`, which also takes
        // dragged labels. Every other row turns a dragged label away.
        let label = matches!(mailbox, Mailbox::Label { .. });
        if opens && takes_mail(&mailbox) && !label {
            let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
            let dragging = Rc::clone(&self.dragging);
            target.connect_enter(move |target, _, _| match dragging.borrow().is_some() {
                true => {
                    target.reject();
                    gdk::DragAction::empty()
                }
                false => gdk::DragAction::MOVE,
            });
            let (on_drop, dest) = (Rc::clone(&self.on_drop), mailbox.clone());
            target.connect_drop(move |_, value, _, _| {
                value.get::<String>().is_ok_and(|v| v == DRAG_MAIL) && on_drop(dest.clone())
            });
            row.add_controller(target);
        }
        super::name(&row, name);
        self.put(&row);
        self.rows.borrow_mut().push(Row {
            row: row.clone(),
            mailbox,
            name: name.to_string(),
            count,
            depth,
            key: None,
            arrow: None,
        });
        row
    }

    /// The All Attachments line. It is not a mailbox, so it is not one of
    /// `rows`, and the Mac app, which has no such page, does not list it.
    fn add_files_row(&self) {
        let content = gtk::Box::builder()
            .spacing(10)
            .margin_start(12)
            .css_classes(["mailbox-row"])
            .build();
        content.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
        content.append(
            &gtk::Label::builder()
                .label(gettext("Attachments"))
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build(),
        );
        let row = gtk::ListBoxRow::builder().child(&content).build();
        super::name(&row, &gettext("Attachments"));
        self.put(&row);
        *self.files_row.borrow_mut() = Some(row);
    }

    #[cfg(test)]
    pub(super) fn files_line_listed(&self) -> bool {
        let row = self.files_row.borrow();
        row.as_ref().is_some_and(|row| row.parent().is_some())
    }

    #[cfg(test)]
    pub(super) fn files_line_selected(&self) -> bool {
        self.files_row.borrow().is_some() && self.list.selected_row() == *self.files_row.borrow()
    }

    /// What choosing the Attachments line does.
    pub fn connect_files(&self, open: impl Fn() + 'static) {
        *self.on_files.borrow_mut() = Some(Rc::new(open));
    }

    /// While the page is up its line stays selected, whatever mailbox the
    /// hidden list holds.
    pub fn set_files_up(&self, up: bool) {
        self.files_up.set(up);
        if up {
            let was_muted = self.muted.replace(true);
            let row = self.files_row.borrow().clone();
            self.list.select_row(row.as_ref());
            self.muted.set(was_muted);
        }
    }

    /// Selects `mailbox` without reporting it as a user choice.
    pub fn select(&self, mailbox: &Mailbox) {
        if self.files_up.get() {
            self.set_files_up(true);
            return;
        }
        let was_muted = self.muted.replace(true);
        let rows = self.rows.borrow();
        let row = rows.iter().find(|r| &r.mailbox == mailbox).or(rows.first());
        self.list.select_row(row.map(|r| &r.row));
        self.muted.set(was_muted);
    }

    /// Deselects everything, as when showing search results.
    pub fn clear_selection(&self) {
        if self.files_up.get() {
            return;
        }
        let was_muted = self.muted.replace(true);
        self.list.unselect_all();
        self.muted.set(was_muted);
    }

    pub fn mailboxes(&self) -> Vec<Mailbox> {
        self.rows
            .borrow()
            .iter()
            .map(|r| r.mailbox.clone())
            .collect()
    }

    /// The mailboxes whose rows the sidebar shows, in order. A flag color
    /// nobody uses has a row that stays hidden, and Ctrl and a number
    /// count only the rows a person sees.
    pub fn shown_mailboxes(&self) -> Vec<Mailbox> {
        self.rows
            .borrow()
            .iter()
            .filter(|r| r.row.is_visible())
            .map(|r| r.mailbox.clone())
            .collect()
    }

    /// Unread counts for mailboxes, totals for drafts and queued mail.
    pub fn set_counts(&self, result: &mailrs_sync::mailbox::Counts) {
        use mailrs_sync::mailbox::SmartCountState;
        let counts = &result.mailboxes;
        let selected = self.list.selected_row();
        for row in self.rows.borrow().iter() {
            let count = counts.get(&row.mailbox).copied().unwrap_or(0);
            if sections::hidden_until_used(&row.mailbox) {
                // Each flag colour shows only while in use.
                row.row
                    .set_visible(count > 0 || selected.as_ref() == Some(&row.row));
            }
            let is_drafts = row.mailbox.standard() == Some(Standard::Drafts)
                || matches!(
                    &row.mailbox,
                    Mailbox::Scheduled
                        | Mailbox::Outbox
                        | Mailbox::Reminders
                        | Mailbox::FollowUp
                        | Mailbox::Flag(_)
                );
            let shown = count > 0 && (row.mailbox.counts_unread() || is_drafts);
            if row.mailbox == Mailbox::Outbox
                && let Some(icon) = row
                    .row
                    .child()
                    .and_then(|c| c.first_child())
                    .and_downcast::<gtk::Image>()
            {
                icon.set_icon_name(Some(sections::outbox_icon(count)));
            }
            row.count.set_visible(shown);
            row.count.set_label(&count.to_string());
            if matches!(row.mailbox, Mailbox::Smart(_)) {
                let state = result.smart.get(&row.mailbox);
                let description = match state {
                    Some(SmartCountState::Local) => {
                        gettext("Approximate unread message count from downloaded mail")
                    }
                    Some(SmartCountState::Server) => {
                        gettext("Unread messages counted on the server")
                    }
                    Some(SmartCountState::Pending) => {
                        gettext("Counting unread messages on the server…")
                    }
                    Some(SmartCountState::Unavailable) => gettext(
                        "Unread count unavailable. The account may be offline or the server may not support these conditions.",
                    ),
                    None => String::new(),
                };
                row.count.set_tooltip_text(Some(&description));
                super::describe(&row.row, &row.name, &description);
                match state {
                    Some(SmartCountState::Pending) => {
                        row.count.set_label("…");
                        row.count.set_visible(true);
                    }
                    Some(SmartCountState::Unavailable) => {
                        row.count.set_label("?");
                        row.count.set_visible(true);
                    }
                    _ => {}
                }
            }
            super::name(
                &row.row,
                &mailbox_row_name(
                    &row.name,
                    if shown { count } else { 0 },
                    row.mailbox.counts_unread(),
                ),
            );
            if row.mailbox.counts_unread() {
                row.count.add_css_class("unread");
            } else {
                row.count.remove_css_class("unread");
            }
        }
        for heading in self.headings.borrow().iter() {
            let inbox = Mailbox::Standard {
                account_id: heading.account_id,
                which: Standard::Inbox,
            };
            let unread = counts.get(&inbox).copied().unwrap_or(0);
            heading.count.set_label(&unread.to_string());
            describe(
                &heading.row,
                &heading_row_name(&heading.name, unread),
                &heading.description,
            );
        }
        self.apply_expansion();
    }
}

/// What a dragged set of list rows carries. The rows themselves stay with
/// the thread list.
pub const DRAG_MAIL: &str = "mailrs-mail";

/// What a dragged label row carries. Which label it is waits in
/// `Sidebar::dragging`, since only the sidebar drags labels.
const DRAG_LABEL: &str = "mailrs-label";

/// Marks `row` with where a dragged label would land: a line above or
/// below it, or a tint for inside it. None clears the mark.
fn show_zone(row: &gtk::ListBoxRow, zone: Option<tree::Zone>) {
    for (class, shown) in [
        ("drop-before", tree::Zone::Before),
        ("drop-inside", tree::Zone::Inside),
        ("drop-after", tree::Zone::After),
    ] {
        match zone == Some(shown) {
            true => row.add_css_class(class),
            false => row.remove_css_class(class),
        }
    }
}

/// What a mailbox row says out loud. The badge at its end is a bare
/// number on screen, so the name takes it in and says what it counts. A
/// row whose badge is hidden says only its name.
fn mailbox_row_name(mailbox: &str, count: i64, unread: bool) -> String {
    if count <= 0 {
        return mailbox.to_string();
    }
    let number = count.to_string();
    let values = [("mailbox", mailbox), ("count", number.as_str())];
    match unread {
        true => fill_plural(
            "{mailbox}, {count} unread message",
            "{mailbox}, {count} unread messages",
            count as usize,
            &values,
        ),
        false => fill_plural(
            "{mailbox}, {count} message",
            "{mailbox}, {count} messages",
            count as usize,
            &values,
        ),
    }
}

pub use mailrs_client::calendar::spaces::{badge_text, space_badges, toggle_name};

/// What an account heading says out loud: the account, and the unread
/// mail behind it while the section is closed.
fn heading_row_name(account: &str, unread: i64) -> String {
    if unread <= 0 {
        return account.to_string();
    }
    let number = unread.to_string();
    fill_plural(
        "{account}, {count} unread message",
        "{account}, {count} unread messages",
        unread as usize,
        &[("account", account), ("count", number.as_str())],
    )
}

/// What the sidebar shows besides accounts and their labels.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    pub sidebar: SidebarLayout,
    /// VIPs as address and name.
    pub vips: Vec<(String, String)>,
    /// Smart mailboxes in the user's order.
    pub smart: Vec<mailrs_domain::SmartMailbox>,
    /// Names shown instead of account addresses.
    pub names: HashMap<AccountId, String>,
    /// Where the person put each account's labels among their siblings,
    /// by label id.
    pub label_order: HashMap<AccountId, HashMap<String, i64>>,
    /// Accounts with a message their POP3 server refused three times.
    pub not_downloading: HashSet<AccountId>,
    /// IMAP accounts whose server also speaks JMAP.
    pub switchable: HashSet<AccountId>,
    /// Accounts whose Inbox sends no notification for new mail.
    pub muted_inboxes: HashSet<AccountId>,
}

#[derive(Clone)]
pub struct MailboxChoice {
    pub key: String,
    pub mailbox: Mailbox,
    pub name: String,
    pub icon: &'static str,
}

/// Puts the account's name after the mailbox's, smaller and dimmer. One
/// label holds both, since GTK rounds the baselines of two labels apart.
fn show_whose(row: &gtk::ListBoxRow, name: &str, account: &str) {
    let label = row
        .child()
        .and_then(|content| content.first_child()?.next_sibling())
        .and_downcast::<gtk::Label>();
    let Some(label) = label else {
        return;
    };
    label.set_label(&format!("{name}\u{2002}{account}"));
    let start = name.len() as u32;
    let dim = move |label: &gtk::Label, alpha: f64| {
        let attributes = pango::AttrList::new();
        for mut attribute in [
            pango::Attribute::from(pango::AttrFloat::new_scale(0.9)),
            pango::AttrInt::new_weight(pango::Weight::Normal).into(),
            pango::AttrInt::new_foreground_alpha((alpha * f64::from(u16::MAX)) as u16).into(),
        ] {
            attribute.set_start_index(start);
            attributes.insert(attribute);
        }
        label.set_attributes(Some(&attributes));
    };
    dim(&label, 0.7);
    // The selected row's tint leaves too little contrast for dim text.
    let label = label.downgrade();
    row.connect_state_flags_changed(move |row, before| {
        let selected = row.state_flags().contains(gtk::StateFlags::SELECTED);
        if selected != before.contains(gtk::StateFlags::SELECTED)
            && let Some(label) = label.upgrade()
        {
            dim(&label, if selected { 1.0 } else { 0.7 });
        }
    });
}

/// The icon a favorite wears and its colour as a hex code. A label looks
/// as it does under its account.
fn favorite_look(
    choice: &MailboxChoice,
    accounts: &[(Account, Vec<Label>)],
    offers: impl Fn(AccountId) -> Offers,
) -> (&'static str, Option<String>) {
    let Mailbox::Label {
        account_id,
        label_id,
        ..
    } = &choice.mailbox
    else {
        return (choice.icon, None);
    };
    let label = accounts
        .iter()
        .filter(|(account, _)| account.id == *account_id)
        .find_map(|(_, labels)| labels.iter().find(|label| label.id == *label_id));
    let icon = match label {
        Some(label) if label.kind == mailrs_domain::LabelKind::Tag => "penguin-mail-tag-symbolic",
        _ => label_icon(offers(*account_id)),
    };
    let color = label.and_then(|label| css_hex(label.color.as_deref()?));
    (icon, color)
}

/// Every mailbox a person may put in Favorites. Account addresses make
/// keys stable even if the local numeric account ids change.
pub fn mailbox_choices(
    accounts: &[(Account, Vec<Label>)],
    smart: &[mailrs_domain::SmartMailbox],
    vips: &[(String, String)],
) -> Vec<MailboxChoice> {
    let mut choices = Vec::new();
    let mut add = |key: String, mailbox: Mailbox, name: String, icon: &'static str| {
        choices.push(MailboxChoice {
            key,
            mailbox,
            name,
            icon,
        });
    };
    for which in Standard::ALL {
        add(
            format!("all:{}", which.key()),
            Mailbox::Unified(which),
            which.unified_name(),
            which.icon(),
        );
    }
    for folder in Folder::ALL {
        add(
            format!("all:{folder:?}"),
            Mailbox::Folder {
                account_id: None,
                folder,
            },
            folder.name(),
            folder.icon(),
        );
    }
    for (key, mailbox, name, icon) in [
        (
            "outbox",
            Mailbox::Outbox,
            gettext("Outbox"),
            "penguin-mail-outgoing-symbolic",
        ),
        (
            "scheduled",
            Mailbox::Scheduled,
            gettext("Send Later"),
            "penguin-mail-outbox-symbolic",
        ),
        (
            "reminders",
            Mailbox::Reminders,
            gettext("Remind Me"),
            "alarm-symbolic",
        ),
        (
            "follow-up",
            Mailbox::FollowUp,
            gettext("Follow Up"),
            "appointment-soon-symbolic",
        ),
    ] {
        add(key.into(), mailbox, name, icon);
    }
    if !vips.is_empty() {
        add(
            "vips".into(),
            Mailbox::Vips {
                emails: vips.iter().map(|(email, _)| email.clone()).collect(),
                name: gettext("VIPs"),
            },
            gettext("VIPs"),
            "starred-symbolic",
        );
    }
    for folder in smart {
        add(
            format!("smart:{}", folder.id),
            Mailbox::Smart(folder.clone()),
            folder.name.clone(),
            "folder-saved-search-symbolic",
        );
    }
    for (account, labels) in accounts {
        let root = format!("account:{}", account.key().to_ascii_lowercase());
        for which in Standard::ALL {
            add(
                format!("{root}:{}", which.key()),
                Mailbox::Standard {
                    account_id: account.id,
                    which,
                },
                which.name(),
                which.icon(),
            );
        }
        for folder in Folder::ALL {
            add(
                format!("{root}:{folder:?}"),
                Mailbox::Folder {
                    account_id: Some(account.id),
                    folder,
                },
                folder.name(),
                folder.icon(),
            );
        }
        for label in labels.iter().filter(|label| {
            matches!(
                label.kind,
                mailrs_domain::LabelKind::User
                    | mailrs_domain::LabelKind::Group
                    | mailrs_domain::LabelKind::Tag
            )
        }) {
            add(
                format!("{root}:label:{}", label.id),
                Mailbox::Label {
                    account_id: account.id,
                    label_id: label.id.clone(),
                    name: label.name.replace('/', " › "),
                },
                label.name.replace('/', " › "),
                "folder-symbolic",
            );
        }
    }
    choices
}

/// A small heading between sections. It cannot be selected.
fn section_title(text: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::builder()
        .child(
            &gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .css_classes(["sidebar-section", "dim-label", "caption-heading"])
                .build(),
        )
        .selectable(false)
        .activatable(false)
        .build();
    // The list puts the label inside a row of its own, and the row is
    // what a screen reader reaches, so the words have to be on it too or
    // the section announces as nothing.
    row.set_accessible_role(gtk::AccessibleRole::RowHeader);
    crate::ui::name(&row, text);
    row
}

/// Puts Add to Favorites or Remove from Favorites after a menu's first
/// section, which holds what a person does with the mail in the row.
fn favorite_section(menu: &gio::Menu, favorite: &gio::MenuItem) {
    let section = gio::Menu::new();
    section.append_item(favorite);
    menu.insert_section(1, None, &section);
}

/// Edit, move, and delete on a right click or long press of a smart mailbox.
fn smart_menu(row: &gtk::ListBoxRow, id: &str, favorite: &gio::MenuItem) {
    let menu = gio::Menu::new();
    let target = id.to_variant();
    let item = |text: &str, action: &str| {
        let item = gio::MenuItem::new(Some(text), None);
        item.set_action_and_target_value(Some(action), Some(&target));
        item
    };
    menu.append_item(&item(&gettext("Edit…"), "win.smart-edit"));
    favorite_section(&menu, favorite);
    let order = gio::Menu::new();
    order.append_item(&item(&gettext("Move Up"), "win.smart-up"));
    order.append_item(&item(&gettext("Move Down"), "win.smart-down"));
    menu.append_section(None, &order);
    let danger = gio::Menu::new();
    danger.append_item(&item(&gettext("Delete…"), "win.smart-delete"));
    menu.append_section(None, &danger);
    context_menu(row, &menu);
}

/// `#rrggbb` as six lower-case hex digits, safe inside a CSS class name.
fn css_hex(color: &str) -> Option<String> {
    let hex = color.trim().trim_start_matches('#').to_lowercase();
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(hex)
}

/// A 10 px dot in a tag's colour, the one its icon wears in the sidebar,
/// for a list of tags such as the Tags popover. A tag with no colour
/// gets a dim dot in the text colour, so every name starts at the same
/// place.
pub(super) fn tag_dot(color: Option<&str>) -> gtk::DrawingArea {
    let fill = color
        .and_then(css_hex)
        .and_then(|hex| gdk::RGBA::parse(format!("#{hex}")).ok());
    let dot = gtk::DrawingArea::builder()
        .content_width(10)
        .content_height(10)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    dot.set_draw_func(move |area, cr, width, height| {
        let paint = fill.unwrap_or_else(|| {
            let mut dim = area.color();
            dim.set_alpha(dim.alpha() * 0.35);
            dim
        });
        let (width, height) = (f64::from(width), f64::from(height));
        cr.set_source_rgba(
            f64::from(paint.red()),
            f64::from(paint.green()),
            f64::from(paint.blue()),
            f64::from(paint.alpha()),
        );
        cr.arc(
            width / 2.0,
            height / 2.0,
            width.min(height) / 2.0,
            0.0,
            std::f64::consts::TAU,
        );
        // A failed fill leaves the dot out, which costs nothing but its
        // colour.
        let _ = cr.fill();
    });
    dot
}

/// The icon for a folder row a person can open: the tag Gmail's labels
/// wear, since mail there can carry several at once, or the plain folder
/// icon the sidebar gives a group once the account keeps mail in one
/// place at a time.
fn label_icon(offers: Offers) -> &'static str {
    if offers.labels {
        "penguin-mail-tag-symbolic"
    } else {
        "folder-symbolic"
    }
}

/// Mailboxes mail can be moved into.
fn takes_mail(mailbox: &Mailbox) -> bool {
    match mailbox {
        Mailbox::Unified(_) | Mailbox::Standard { .. } => true,
        Mailbox::Label { .. } => true,
        Mailbox::Folder { .. } => true,
        Mailbox::Flag(_) => true,
        Mailbox::Search { .. }
        | Mailbox::Scheduled
        | Mailbox::Outbox
        | Mailbox::Reminders
        | Mailbox::FollowUp
        | Mailbox::Vips { .. }
        | Mailbox::Set { .. }
        | Mailbox::Smart(_) => false,
    }
}

/// The items of a label's menu. The Color submenu shows only for an account
/// whose labels take a color. `favorite` is none for a group, which holds only
/// folders: there is no mail in it to mark, and nothing to open.
fn label_menu_model(
    account_id: AccountId,
    label: &Label,
    filing: &Filing,
    moves: tree::Moves,
    label_colors: bool,
    favorite: Option<gio::MenuItem>,
) -> gio::Menu {
    let menu = gio::Menu::new();
    if let Some(favorite) = favorite {
        if let Some(read) = read_item(Some(account_id), &MailSet::Mailbox(label.id.clone())) {
            let section = gio::Menu::new();
            section.append_item(&read);
            menu.append_section(None, &section);
        }
        favorite_section(&menu, &favorite);
    }
    let target = (account_id, label.id.clone()).to_variant();
    let item = |text: &str, action: &str| {
        let item = gio::MenuItem::new(Some(text), None);
        item.set_action_and_target_value(Some(action), Some(&target));
        item
    };
    let edit = gio::Menu::new();
    edit.append_item(&item(&gettext("Rename…"), "win.label-rename"));
    edit.append_item(&item(&filing.new_inside_item(), "win.label-new-inside"));
    let colors = gio::Menu::new();
    for index in 0..LABEL_COLORS.len() {
        let entry = gio::MenuItem::new(Some(&label_color_name(index)), None);
        entry.set_action_and_target_value(
            Some("win.label-color"),
            Some(&(account_id, label.id.clone(), index as i32).to_variant()),
        );
        colors.append_item(&entry);
    }
    if label_colors {
        edit.append_submenu(Some(&gettext("Color")), &colors);
    }
    menu.append_section(None, &edit);
    // Move Up and Move Down show only where they would move the label:
    // not up for the first among its siblings, not down for the last.
    let order = gio::Menu::new();
    if moves.up {
        order.append_item(&item(&gettext("Move Up"), "win.label-up"));
    }
    if moves.down {
        order.append_item(&item(&gettext("Move Down"), "win.label-down"));
    }
    if order.n_items() > 0 {
        menu.append_section(None, &order);
    }
    let danger = gio::Menu::new();
    danger.append_item(&item(&gettext("Delete…"), "win.label-delete"));
    menu.append_section(None, &danger);
    menu
}

/// A label row's menu, on a right click or long press and on the button
/// at the row's end, which shows while the pointer or the keyboard is on
/// the row.
fn label_menu(
    row: &gtk::ListBoxRow,
    account_id: AccountId,
    label: &Label,
    filing: Filing,
    moves: tree::Moves,
    label_colors: bool,
    favorite: Option<gio::MenuItem>,
) {
    let menu = label_menu_model(account_id, label, &filing, moves, label_colors, favorite);
    row_menu(row, &menu, filing, &label.name.replace('/', " › "));
}

/// The menu action's name for a server folder, which `folder_of` reads back.
/// Only roles and server mailboxes list on a server, so only they have one.
fn folder_token(set: &MailSet) -> Option<String> {
    match set {
        MailSet::Role(role) => Some(format!("role:{}", role.as_str())),
        MailSet::Mailbox(id) => Some(format!("mailbox:{id}")),
        _ => None,
    }
}

pub(super) fn folder_of(token: &str) -> Option<MailSet> {
    match token.split_once(':')? {
        ("role", role) => role.parse().ok().map(MailSet::Role),
        ("mailbox", id) => Some(MailSet::Mailbox(id.to_string())),
        _ => None,
    }
}

/// Mark All as Read for `set` in `account`, or in every account for `None`.
fn read_item(account: Option<AccountId>, set: &MailSet) -> Option<gio::MenuItem> {
    let item = gio::MenuItem::new(Some(&gettext("Mark All as Read")), None);
    item.set_action_and_target_value(
        Some("win.folder-read"),
        Some(&(account, folder_token(set)?).to_variant()),
    );
    Some(item)
}

/// Whether `mailbox` is the Inbox of an account whose notifications are muted.
fn inbox_is_muted(mailbox: &Mailbox, muted: &HashSet<AccountId>) -> bool {
    matches!(mailbox, Mailbox::Standard { account_id, which: Standard::Inbox }
        if muted.contains(account_id))
}

/// The menu of a standard or role mailbox row: Mark All as Read, and Empty
/// Trash or Empty Junk on those two. An account's own Inbox also offers to
/// mute its notifications, or to turn them back on when `muted`. Marks,
/// searches and saved views list no one folder, so they have none; labels
/// have their own menu.
fn folder_menu(mailbox: &Mailbox, empty_junk: bool, muted: bool) -> Option<gio::Menu> {
    if !matches!(
        mailbox,
        Mailbox::Unified(_) | Mailbox::Standard { .. } | Mailbox::Folder { .. }
    ) {
        return None;
    }
    let (account, set) = mailbox.read_all_scope()?;
    let menu = gio::Menu::new();
    let read = gio::Menu::new();
    read.append_item(&read_item(account, &set)?);
    if let Mailbox::Standard {
        account_id,
        which: Standard::Inbox,
    } = mailbox
    {
        let text = match muted {
            true => gettext("Unmute Notifications"),
            false => gettext("Mute Notifications"),
        };
        let item = gio::MenuItem::new(Some(&text), None);
        item.set_action_and_target_value(
            Some("win.inbox-mute"),
            Some(&(*account_id, !muted).to_variant()),
        );
        read.append_item(&item);
    }
    menu.append_section(None, &read);
    if let Mailbox::Folder { account_id, folder } = mailbox {
        let (text, action) = match folder {
            Folder::Trash => (gettext("Empty Trash…"), "win.empty-trash"),
            Folder::Junk if empty_junk => (gettext("Empty Junk…"), "win.empty-junk"),
            _ => return Some(menu),
        };
        let item = gio::MenuItem::new(Some(&text), None);
        item.set_action_and_target_value(Some(action), Some(&account_id.to_variant()));
        let danger = gio::Menu::new();
        danger.append_item(&item);
        menu.append_section(None, &danger);
    }
    Some(menu)
}

fn row_menu(row: &gtk::ListBoxRow, menu: &gio::Menu, filing: Filing, name: &str) {
    context_menu(row, menu);
    let Some(content) = row.child().and_downcast::<gtk::Box>() else {
        return;
    };
    let options = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .css_classes(["flat", "circular", "label-options"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::End)
        .tooltip_text(filing.options_tooltip())
        .build();
    // The button gets its menu when it first opens, for the reason
    // `context_menu` gives.
    let model = menu.clone();
    options.set_create_popup_func(move |options| {
        if options.menu_model().is_none() {
            options.set_menu_model(Some(&model));
        }
    });
    super::name(&options, &filing.options_name(name));
    super::name_menu_items_of(&options);
    // `.options-open` keeps the count hidden while the menu is open and
    // the pointer has left the row.
    let weak = row.downgrade();
    options.connect_active_notify(move |options| {
        if let Some(row) = weak.upgrade() {
            match options.is_active() {
                true => row.add_css_class("options-open"),
                false => row.remove_css_class("options-open"),
            }
        }
    });
    // The sidebar has no room for the count and the button side by side,
    // so the button lies over the count and takes its place on hover or
    // focus, as in Gmail.
    let end = gtk::Overlay::builder().css_classes(["label-end"]).build();
    if let Some(count) = content.last_child() {
        content.remove(&count);
        count.set_halign(gtk::Align::End);
        end.set_child(Some(&count));
    }
    end.add_overlay(&options);
    end.set_measure_overlay(&options, true);
    content.append(&end);
}

/// Opens `menu` at the pointer on a right click or long press of `row`.
///
/// The popover is built the first time it opens. GTK builds every item of a
/// menu as soon as it has its model, and an account with 807 folders spent
/// 285 MB of memory on menus nobody had opened.
fn context_menu(row: &gtk::ListBoxRow, menu: &gio::Menu) {
    let popover: Rc<std::cell::OnceCell<gtk::PopoverMenu>> = Rc::default();
    let show = {
        let (popover, menu, row) = (Rc::clone(&popover), menu.clone(), row.downgrade());
        move |x: f64, y: f64| {
            let Some(row) = row.upgrade() else {
                return;
            };
            let popover = popover.get_or_init(|| context_popover(&row, &menu));
            let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
            let _ = safe_popup_at(popover, &rect);
        }
    };
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let open = show.clone();
    click.connect_pressed(move |_, _, x, y| open(x, y));
    row.add_controller(click);
    // Touch only: a mouse has the right click, and a held mouse button is
    // how a label drag starts.
    let press = gtk::GestureLongPress::builder().touch_only(true).build();
    let held = show.clone();
    press.connect_pressed(move |_, x, y| held(x, y));
    row.add_controller(press);
    // The keyboard's way in: the Menu key or Shift+F10 on the focused
    // row, which the list leaves to the row (`Sidebar::open_options`).
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |controller, key, _, state| {
        let focus = controller
            .widget()
            .map_or(keys::Focus::InList, |row| focus_at(&row));
        if keys::route(key, state, focus) != Some(ListKey::Menu) {
            return glib::Propagation::Proceed;
        }
        let Some(row) = controller.widget() else {
            return glib::Propagation::Proceed;
        };
        show(f64::from(row.width()) / 2.0, f64::from(row.height()) / 2.0);
        glib::Propagation::Stop
    });
    row.add_controller(keys);
    row.connect_destroy(move |_| {
        if let Some(popover) = popover.get() {
            popover.unparent();
        }
    });
}

/// The right-click menu of `row`, built when it first opens.
fn context_popover(row: &gtk::ListBoxRow, menu: &gio::Menu) -> gtk::PopoverMenu {
    let popover = gtk::PopoverMenu::from_model(Some(menu));
    super::name_menu_items(&popover);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_parent(row);
    popover
}

/// The class on a group row, a server folder that holds only folders.
const GROUP_CLASS: &str = "mailbox-group";

/// What the keys need to know of `row`.
fn row_keys(row: &gtk::ListBoxRow) -> keys::Row {
    keys::Row {
        shown: row.is_visible(),
        sensitive: row.is_sensitive(),
        opens: row.is_selectable() || row.is_activatable(),
        group: row.has_css_class(GROUP_CLASS),
    }
}

/// Where the keyboard focus sits relative to `within`, a widget that
/// holds menus: inside one of its popovers, or anywhere else. The walk
/// goes from the focused widget up its parents and stops at `within`.
fn focus_at(within: &gtk::Widget) -> keys::Focus {
    let mut at = within.root().and_then(|root| root.focus());
    while let Some(widget) = at {
        if &widget == within {
            break;
        }
        if widget.is::<gtk::Popover>() {
            return keys::Focus::InPopover;
        }
        at = widget.parent();
    }
    keys::Focus::InList
}

/// The settings section of an account's menu, as words and actions. Every
/// setting is listed; the ones a server may lack are the account's own
/// actions under the `account` prefix, which `heading` turns off from
/// what the account `offers`, and their items hide while they are off.
fn account_settings(offers: Offers) -> Vec<(String, &'static str)> {
    vec![
        (gettext("Automatic Reply…"), "account.vacation"),
        (gettext("Signature…"), "win.account-signature"),
        (gettext("Rules…"), "account.rules"),
        (gettext("Hide My Email…"), "account.hide-my-email"),
        (Filing::of([offers]).new_item(), "win.account-new-label"),
    ]
}

/// The account row's tooltip: the address, and for an account whose mail
/// lives only here, a second line that says so.
fn heading_tooltip(account: &Account) -> String {
    match account.provider {
        Provider::Pop3 => format!("{}\n{}", account.email, gettext("On this computer")),
        _ => account.email.clone(),
    }
}

/// What a screen reader adds after the account row's name.
fn heading_description(account: &Account) -> String {
    match account.provider {
        Provider::Pop3 => gettext("On this computer. Show or hide this account's mailboxes"),
        _ => gettext("Show or hide this account's mailboxes"),
    }
}

fn heading(
    account: &Account,
    name: Option<&String>,
    offers: Offers,
    not_downloading: bool,
    switchable: bool,
) -> (gtk::ListBoxRow, gtk::Label, gio::SimpleActionGroup) {
    let content = gtk::Box::builder()
        .spacing(6)
        .css_classes(["sidebar-heading"])
        .build();
    // Ruling R3: the mockup's account row has no chevron, only a colour
    // dot and the address. `apply_expansion` tells assistive technology
    // whether the account is open.
    let dot = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes([
            "account-dot",
            &format!("account-{}", account_color_index(account.id)),
        ])
        .build();
    content.append(&dot);
    content.append(
        &gtk::Label::builder()
            .label(name.map_or(account.email.as_str(), String::as_str))
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .css_classes(["email"])
            .tooltip_text(heading_tooltip(account))
            .build(),
    );
    let status = status_of(account);
    let count = gtk::Label::builder()
        .css_classes(["count", "unread"])
        .visible(false)
        .build();
    content.append(&count);
    if let Some((icon, tip)) = status {
        let image = gtk::Image::builder()
            .icon_name(icon)
            .tooltip_text(&tip)
            .build();
        super::name(&image, &tip);
        if matches!(
            account.state,
            AccountState::NeedsReauth | AccountState::Stopped | AccountState::NeedsCertificate
        ) {
            image.add_css_class("warning");
        } else {
            image.add_css_class("dim-label");
        }
        content.append(&image);
    }
    let menu = gio::Menu::new();
    let item = |label: &str, action: &str| {
        let item = gio::MenuItem::new(Some(label), None);
        if action.starts_with("account.") {
            // The row's own action knows its account, so it takes no
            // target, and its item hides while the account lacks it.
            item.set_action_and_target_value(Some(action), None);
            item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        } else {
            item.set_action_and_target_value(Some(action), Some(&account.id.to_variant()));
        }
        item
    };
    // Imported mail has no server to check, settings to change, address to
    // rename or place among the accounts: it takes folders, and leaves.
    let place = account.provider == Provider::Local;
    let settings = gio::Menu::new();
    if place {
        let new_folder = Filing::of([offers]).new_item();
        settings.append_item(&item(&new_folder, "win.account-new-label"));
    } else {
        menu.append_item(&item(&gettext("Check for Mail"), "win.account-check"));
        for (label, action) in account_settings(offers) {
            settings.append_item(&item(&label, action));
        }
        settings.append_item(&item(&gettext("Manage Folders…"), "account.manage-folders"));
    }
    menu.append_section(None, &settings);
    let look = gio::Menu::new();
    look.append_item(&item(&gettext("Rename…"), "win.account-rename"));
    let colors = gio::Menu::new();
    for index in 0..PALETTE.len() {
        let entry = gio::MenuItem::new(Some(&palette_name(index)), None);
        entry.set_action_and_target_value(
            Some("win.account-color"),
            Some(&(account.id, index as i32).to_variant()),
        );
        colors.append_item(&entry);
    }
    look.append_submenu(Some(&gettext("Color")), &colors);
    look.append_item(&item(&gettext("Move Up"), "win.account-up"));
    look.append_item(&item(&gettext("Move Down"), "win.account-down"));
    if !place {
        menu.append_section(None, &look);
    }
    let access = gio::Menu::new();
    access.append_item(&item(&gettext("Sign In Again…"), "win.account-reconnect"));
    access.append_item(&item(&gettext("Switch to JMAP…"), "account.switch-jmap"));
    access.append_item(&item(
        &gettext("Messages That Will Not Download…"),
        "account.not-downloading",
    ));
    if !place {
        menu.append_section(None, &access);
    }
    let danger = gio::Menu::new();
    let remove = match place {
        true => gettext("Remove…"),
        false => gettext("Remove Account…"),
    };
    danger.append_item(&item(&remove, "win.account-remove"));
    menu.append_section(None, &danger);
    let options = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .menu_model(&menu)
        .css_classes(["flat", "circular", "account-options"])
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Account options"))
        .build();
    super::name(
        &options,
        &fill(
            &gettext("Options for {account}"),
            &[("account", name.unwrap_or(&account.email))],
        ),
    );
    super::name_menu_items_of(&options);
    content.append(&options);
    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .css_classes(["account-heading"])
        .selectable(false)
        .activatable(true)
        .build();
    // One `win.` action serves every account's menu, so it cannot be off
    // for one account. The row holds this account's own Rules, Hide My
    // Email and Automatic Reply, each off when the account lacks it;
    // `Sidebar::regate` sets them again once the account's offers change,
    // whether or not the row itself gets rebuilt.
    let own = gio::SimpleActionGroup::new();
    let add_own = |name: &'static str, enabled: bool| {
        let action = gio::SimpleAction::new(name, None);
        action.set_enabled(enabled);
        let (weak, account_id) = (row.downgrade(), account.id);
        action.connect_activate(move |_, _| {
            let Some(row) = weak.upgrade() else {
                return;
            };
            let target = format!("win.account-{name}");
            if let Err(err) = row.activate_action(&target, Some(&account_id.to_variant())) {
                tracing::warn!(error = %err, action = %target, "could not open an account setting");
            }
        });
        own.add_action(&action);
    };
    for (name, enabled) in mailrs_client::offered::account_menu_actions(offers) {
        add_own(name, enabled);
    }
    // On while the store holds a message the POP3 server refused three
    // times; the window rebuilds the row when one reaches three.
    add_own("not-downloading", not_downloading);
    // On while a look found a JMAP session for this IMAP account.
    add_own("switch-jmap", switchable);
    // Only an IMAP server keeps folder subscriptions.
    add_own("manage-folders", account.provider == Provider::Imap);
    row.insert_action_group("account", Some(&own));
    describe(
        &row,
        &heading_row_name(name.unwrap_or(&account.email), 0),
        &heading_description(account),
    );
    (row, count, own)
}

/// The icon and the words beside an account's name for its state, or
/// nothing while it syncs as it should.
fn status_of(account: &Account) -> Option<(&'static str, String)> {
    use mailrs_client::account_status::{StatusKind, status};
    status(account).map(|status| {
        let icon = match status.kind {
            StatusKind::Warning => "dialog-warning-symbolic",
            StatusKind::Offline => "network-offline-symbolic",
            StatusKind::Keyring => "dialog-password-symbolic",
            StatusKind::Downloading => "mail-send-receive-symbolic",
        };
        (icon, status.line)
    })
}

#[cfg(test)]
mod tests {
    use gtk::gio;
    use gtk::prelude::*;
    use mailrs_domain::{Account, AccountState, Folder, MailSet, Provider, Role};

    use super::{Mailbox, Standard, heading_row_name, label_icon, mailbox_row_name, takes_mail};

    use super::{Offers, account_settings};

    /// The labels of the sections `menu` holds, flattened, with the
    /// submenus' names.
    fn submenu_names(menu: &gio::Menu) -> Vec<String> {
        let mut names = Vec::new();
        for section in 0..menu.n_items() {
            let Some(inner) = menu
                .item_link(section, "section")
                .and_downcast::<gio::Menu>()
            else {
                continue;
            };
            for item in 0..inner.n_items() {
                if inner.item_link(item, "submenu").is_some()
                    && let Some(name) = inner.item_attribute_value(item, "label", None)
                {
                    names.push(name.get::<String>().unwrap_or_default());
                }
            }
        }
        names
    }

    #[test]
    fn an_account_without_label_colors_gets_no_color_menu() {
        let label = mailrs_domain::Label {
            role: None,
            account_id: 1,
            id: "Work".into(),
            name: "Work".into(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        };
        let moves = super::tree::Moves {
            up: false,
            down: false,
        };
        let filing = mailrs_client::offered::Filing::of([Offers::EVERYTHING]);
        let with = super::label_menu_model(1, &label, &filing, moves, true, None);
        let without = super::label_menu_model(1, &label, &filing, moves, false, None);
        assert_eq!(submenu_names(&with), ["Color"]);
        assert_eq!(submenu_names(&without), Vec::<String>::new());
    }

    /// Every item of `menu` and its sections as (action, target), in order.
    fn actions_of(menu: &gio::Menu) -> Vec<(String, String)> {
        use gtk::gio::prelude::MenuModelExt;
        let mut found = Vec::new();
        for section in 0..menu.n_items() {
            let Some(inner) = menu.item_link(section, "section") else {
                continue;
            };
            for item in 0..inner.n_items() {
                let action = inner
                    .item_attribute_value(item, "action", None)
                    .and_then(|v| v.get::<String>())
                    .unwrap_or_default();
                let target = inner
                    .item_attribute_value(item, "target", None)
                    .map(|v| v.print(false).to_string())
                    .unwrap_or_default();
                found.push((action, target));
            }
        }
        found
    }

    fn row(mailbox: Mailbox) -> Vec<(String, String)> {
        actions_of(&super::folder_menu(&mailbox, true, false).expect("a menu"))
    }

    #[test]
    fn a_system_folder_menu_marks_its_mail_read() {
        let inbox = row(Mailbox::Standard {
            account_id: 7,
            which: crate::ui::Standard::Inbox,
        });
        assert_eq!(
            inbox[0],
            (
                "win.folder-read".to_string(),
                "(7, 'role:inbox')".to_string()
            )
        );
        let unified = row(Mailbox::Unified(crate::ui::Standard::Inbox));
        assert_eq!(unified[0].1, "(nothing, 'role:inbox')");
    }

    #[test]
    fn only_a_muted_accounts_own_inbox_shows_the_muted_mark() {
        let muted = std::collections::HashSet::from([7_i64]);
        let inbox = |account_id, which| Mailbox::Standard { account_id, which };
        assert!(super::inbox_is_muted(
            &inbox(7, crate::ui::Standard::Inbox),
            &muted
        ));
        assert!(!super::inbox_is_muted(
            &inbox(8, crate::ui::Standard::Inbox),
            &muted
        ));
        assert!(!super::inbox_is_muted(
            &inbox(7, crate::ui::Standard::Sent),
            &muted
        ));
        assert!(!super::inbox_is_muted(
            &Mailbox::Unified(crate::ui::Standard::Inbox),
            &muted
        ));
    }

    #[test]
    fn an_accounts_inbox_menu_toggles_its_notifications_and_the_unified_one_has_none() {
        let own = Mailbox::Standard {
            account_id: 7,
            which: crate::ui::Standard::Inbox,
        };
        let mute = |muted| {
            let menu = super::folder_menu(&own, true, muted).expect("a menu");
            actions_of(&menu).remove(1)
        };
        assert_eq!(
            mute(false),
            ("win.inbox-mute".to_string(), "(7, true)".to_string())
        );
        assert_eq!(
            mute(true),
            ("win.inbox-mute".to_string(), "(7, false)".to_string())
        );
        assert_eq!(row(Mailbox::Unified(crate::ui::Standard::Inbox)).len(), 1);
        let sent = row(Mailbox::Standard {
            account_id: 7,
            which: crate::ui::Standard::Sent,
        });
        assert_eq!(sent.len(), 1);
    }

    #[test]
    fn trash_and_junk_menus_empty_their_own_folder_in_their_scope() {
        for account in [None, Some(7_i64)] {
            let scope = account.map_or("nothing".to_string(), |id| format!("{id}"));
            let trash = row(Mailbox::Folder {
                account_id: account,
                folder: Folder::Trash,
            });
            assert_eq!(trash[0].1, format!("({scope}, 'role:trash')"));
            assert_eq!(
                trash[1],
                (
                    "win.empty-trash".to_string(),
                    account.map_or("nothing".into(), |i| format!("{i}"))
                )
            );
            let junk = row(Mailbox::Folder {
                account_id: account,
                folder: Folder::Junk,
            });
            assert_eq!(junk[0].1, format!("({scope}, 'role:junk')"));
            assert_eq!(junk[1].0, "win.empty-junk");
        }
    }

    #[test]
    fn junk_without_a_server_folder_offers_no_empty_junk() {
        let junk = Mailbox::Folder {
            account_id: Some(7),
            folder: Folder::Junk,
        };
        let menu = super::folder_menu(&junk, false, false).expect("a menu");
        assert_eq!(actions_of(&menu).len(), 1);
    }

    #[test]
    fn archive_has_only_mark_all_as_read_and_marks_have_no_menu() {
        let archive = row(Mailbox::Folder {
            account_id: Some(7),
            folder: Folder::Archive,
        });
        assert_eq!(archive.len(), 1);
        assert!(
            super::folder_menu(&Mailbox::Unified(crate::ui::Standard::Flagged), true, false)
                .is_none()
        );
        assert!(super::folder_menu(&Mailbox::Outbox, true, false).is_none());
    }

    #[test]
    fn an_own_folder_menu_starts_with_mark_all_as_read_but_a_group_has_none() {
        let label = mailrs_domain::Label {
            role: None,
            account_id: 7,
            id: "Work".into(),
            name: "Work".into(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        };
        let moves = super::tree::Moves {
            up: false,
            down: false,
        };
        let filing = mailrs_client::offered::Filing::of([Offers::EVERYTHING]);
        let favorite = gio::MenuItem::new(Some("Add to Favorites"), Some("win.favorite"));
        let own = actions_of(&super::label_menu_model(
            7,
            &label,
            &filing,
            moves,
            false,
            Some(favorite),
        ));
        assert_eq!(
            own[0],
            (
                "win.folder-read".to_string(),
                "(7, 'mailbox:Work')".to_string()
            )
        );
        let group = actions_of(&super::label_menu_model(
            7, &label, &filing, moves, false, None,
        ));
        assert_eq!(own[1].0, "win.favorite");
        assert!(
            group
                .iter()
                .all(|(action, _)| action != "win.folder-read" && action != "win.favorite")
        );
    }

    #[test]
    fn a_folder_token_reads_back_as_the_folder_it_names() {
        for set in [MailSet::Role(Role::Junk), MailSet::Mailbox("a:b".into())] {
            let token = super::folder_token(&set).unwrap();
            assert_eq!(super::folder_of(&token), Some(set));
        }
        assert_eq!(super::folder_token(&MailSet::Unseen), None);
    }

    #[test]
    fn a_pop3_account_row_says_its_mail_is_on_this_computer() {
        let pop3 = Account {
            mail_off: false,
            id: 3,
            email: "dana@example.org".into(),
            state: AccountState::Ok,
            provider: Provider::Pop3,
            provider_name: Some("example.org".into()),
        };
        assert_eq!(
            super::heading_tooltip(&pop3),
            "dana@example.org\nOn this computer"
        );
        assert!(super::heading_description(&pop3).starts_with("On this computer."));
        let imap = Account {
            provider: Provider::Imap,
            ..pop3
        };
        assert_eq!(super::heading_tooltip(&imap), "dana@example.org");
        assert_eq!(
            super::heading_description(&imap),
            "Show or hide this account's mailboxes"
        );
    }

    #[test]
    fn a_label_account_opens_a_folder_row_under_a_tag() {
        assert_eq!(
            label_icon(Offers {
                labels: true,
                ..Offers::EVERYTHING
            }),
            "penguin-mail-tag-symbolic"
        );
    }

    #[test]
    fn a_folder_account_opens_a_folder_row_under_a_folder() {
        assert_eq!(
            label_icon(Offers {
                labels: false,
                ..Offers::EVERYTHING
            }),
            "folder-symbolic"
        );
    }

    fn actions(offers: Offers) -> Vec<&'static str> {
        account_settings(offers)
            .into_iter()
            .map(|(_, action)| action)
            .collect()
    }

    #[test]
    fn a_gmail_account_menu_keeps_every_setting() {
        assert_eq!(
            actions(Offers::EVERYTHING),
            [
                "account.vacation",
                "win.account-signature",
                "account.rules",
                "account.hide-my-email",
                "win.account-new-label",
            ]
        );
    }

    #[test]
    fn an_account_menu_lists_every_setting_and_its_own_actions_hide_what_it_lacks() {
        let bare = Offers {
            rules: false,
            auto_reply: false,
            auto_reply_subject: false,
            auto_reply_contacts_only: false,
            ..Offers::EVERYTHING
        };
        // The items stay in the model; the account's own actions are off,
        // and an item bound to an action that is off hides.
        assert_eq!(actions(bare), actions(Offers::EVERYTHING));
    }

    #[test]
    fn a_mailbox_row_reads_its_badge_as_part_of_the_row() {
        assert_eq!(
            mailbox_row_name("Inbox", 12, true),
            "Inbox, 12 unread messages"
        );
        assert_eq!(
            mailbox_row_name("Inbox", 1, true),
            "Inbox, 1 unread message"
        );
        assert_eq!(mailbox_row_name("Drafts", 3, false), "Drafts, 3 messages");
        assert_eq!(mailbox_row_name("Drafts", 0, false), "Drafts");
    }

    #[test]
    fn an_account_heading_reads_the_mail_behind_a_closed_section() {
        assert_eq!(heading_row_name("ann@example.com", 0), "ann@example.com");
        assert_eq!(heading_row_name("Work", 1), "Work, 1 unread message");
        assert_eq!(heading_row_name("Work", 4), "Work, 4 unread messages");
    }

    #[test]
    fn standard_mailboxes_take_dropped_mail() {
        for which in Standard::ALL {
            assert!(takes_mail(&Mailbox::Unified(which)), "{which:?}");
            assert!(
                takes_mail(&Mailbox::Standard {
                    account_id: 1,
                    which
                }),
                "{which:?}"
            );
        }
    }
}

#[cfg(test)]
mod hold_tests {
    use gtk::glib;

    use super::Holds;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    /// Drives `context` for the given time. The spawned beat arms its
    /// timeout the first time the context runs it; the loop keeps asking
    /// and never blocks, so a cancelled beat that leaves nothing ready
    /// ends the rest by the clock rather than hanging it. The context
    /// must be this thread's default for the arming to land here.
    fn rest_for(context: &glib::MainContext, millis: u64) {
        context
            .with_thread_default(|| {
                let end = Instant::now() + Duration::from_millis(millis);
                while Instant::now() < end {
                    if context.pending() {
                        context.iteration(false);
                    } else {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            })
            .expect("the private context can be this thread's default");
    }

    #[test]
    fn a_drag_held_on_a_heading_opens_it_after_a_beat() {
        let context = glib::MainContext::new();
        let opened = Rc::new(Cell::new(false));
        let holds = Rc::new(RefCell::new(Holds::default()));
        let fired = Rc::clone(&opened);
        Holds::arrived(&holds, &context, 1, Duration::from_millis(10), move || {
            fired.set(true)
        });
        assert!(!opened.get(), "the account opened before its beat was up");
        rest_for(&context, 100);
        assert!(opened.get(), "the account never opened after a beat");
        assert!(
            holds.borrow().pending.is_empty(),
            "a rung beat stayed in the book"
        );
    }

    #[test]
    fn a_drag_moving_on_before_the_beat_cancels_it() {
        let context = glib::MainContext::new();
        let opened = Rc::new(Cell::new(false));
        let holds = Rc::new(RefCell::new(Holds::default()));
        let fired = Rc::clone(&opened);
        Holds::arrived(&holds, &context, 1, Duration::from_millis(10), move || {
            fired.set(true)
        });
        holds.borrow_mut().left(1);
        rest_for(&context, 100);
        assert!(!opened.get(), "the account opened after the drag moved on");
    }

    #[test]
    fn resting_on_the_next_heading_cancels_the_first_beat() {
        let context = glib::MainContext::new();
        let first = Rc::new(Cell::new(false));
        let second = Rc::new(Cell::new(false));
        let holds = Rc::new(RefCell::new(Holds::default()));
        let fired = Rc::clone(&first);
        Holds::arrived(&holds, &context, 1, Duration::from_millis(300), move || {
            fired.set(true)
        });
        let fired = Rc::clone(&second);
        Holds::arrived(&holds, &context, 2, Duration::from_millis(10), move || {
            fired.set(true)
        });
        rest_for(&context, 100);
        assert!(!first.get(), "the heading the drag left opened anyway");
        assert!(second.get(), "the heading the drag reached never opened");
    }

    #[test]
    fn one_beat_waits_even_across_accounts() {
        // Leaving a heading always runs `left`, but a beat must not pile
        // up if a drag jumps between windows without one.
        let context = glib::MainContext::new();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let holds = Rc::new(RefCell::new(Holds::default()));
        let fired = Rc::clone(&opened);
        Holds::arrived(&holds, &context, 1, Duration::from_millis(300), move || {
            fired.borrow_mut().push(1)
        });
        let fired = Rc::clone(&opened);
        Holds::arrived(&holds, &context, 2, Duration::from_millis(10), move || {
            fired.borrow_mut().push(2)
        });
        rest_for(&context, 100);
        assert_eq!(opened.borrow().as_slice(), &[2]);
    }
}

#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    fn account(id: AccountId) -> Account {
        Account {
            mail_off: false,
            id,
            email: format!("person{id}@example.com"),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        }
    }

    fn label(account_id: AccountId, id: &str) -> Label {
        Label {
            role: None,
            account_id,
            id: id.into(),
            name: id.into(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        }
    }

    /// The rows an account owns, as the widgets on screen.
    fn block_of(sidebar: &Sidebar, id: AccountId) -> Vec<gtk::ListBoxRow> {
        let start = sidebar
            .headings
            .borrow()
            .iter()
            .find(|h| h.account_id == id)
            .map(|h| h.row.index())
            .expect("the account has a heading");
        let mut block = Vec::new();
        let mut at = start;
        while let Some(row) = sidebar.list.row_at_index(at) {
            if at > start && row.has_css_class("account-heading") {
                break;
            }
            block.push(row);
            at += 1;
        }
        block
    }

    /// A label added on one account builds that account's rows again, in
    /// place, and leaves the other account's rows the same widgets.
    fn a_label_change_patches_its_account_only() {
        let sidebar = Sidebar::new(|_| {}, |_| false, |_| {}, |_| {});
        let extras = Extras::default();
        let inbox = Mailbox::Unified(Standard::Inbox);
        let mut accounts = vec![
            (account(1), vec![label(1, "Work")]),
            (account(2), vec![label(2, "Home")]),
        ];
        sidebar.rebuild(&accounts, &extras, &inbox, |_| Offers::EVERYTHING);
        let (first, second) = (block_of(&sidebar, 1), block_of(&sidebar, 2));
        accounts[0].1.push(label(1, "Trips"));
        sidebar.rebuild(&accounts, &extras, &inbox, |_| Offers::EVERYTHING);
        assert_eq!(
            block_of(&sidebar, 2),
            second,
            "the other account was rebuilt"
        );
        let patched = block_of(&sidebar, 1);
        assert_eq!(patched.len(), first.len() + 1, "the new label has no row");
        assert!(
            patched.iter().all(|row| !first.contains(row)),
            "the changed account kept stale rows"
        );
        // The patched list is the list a full build makes.
        let fresh = Sidebar::new(|_| {}, |_| false, |_| {}, |_| {});
        fresh.rebuild(&accounts, &extras, &inbox, |_| Offers::EVERYTHING);
        assert_eq!(sidebar.mailboxes(), fresh.mailboxes());
        let heads = |s: &Sidebar| -> Vec<AccountId> {
            s.headings.borrow().iter().map(|h| h.account_id).collect()
        };
        assert_eq!(heads(&sidebar), heads(&fresh));
        assert_eq!(
            sidebar.list.observe_children().n_items(),
            fresh.list.observe_children().n_items()
        );
    }

    /// Ctrl and a number count the rows a person sees, not the flag colors
    /// nobody uses, whose rows stay hidden.
    fn numbered_shortcuts_skip_hidden_rows() {
        let sidebar = Sidebar::new(|_| {}, |_| false, |_| {}, |_| {});
        let inbox = Mailbox::Unified(Standard::Inbox);
        let accounts = vec![(account(1), vec![label(1, "Work")])];
        sidebar.rebuild(&accounts, &Extras::default(), &inbox, |_| {
            Offers::EVERYTHING
        });
        let all = sidebar.mailboxes();
        assert!(
            all.iter().any(sections::hidden_until_used),
            "the sidebar builds rows for unused flag colors"
        );
        let shown = sidebar.shown_mailboxes();
        assert!(shown.len() < all.len());
        assert!(!shown.iter().any(sections::hidden_until_used));
    }

    pub fn run() {
        numbered_shortcuts_skip_hidden_rows();
        a_label_change_patches_its_account_only();
        let sidebar = Sidebar::new(|_| {}, |_| false, |_| {}, |_| {});
        // A held drag opens a closed account: every heading row carries
        // the drop target that starts the beat, and the beat's opener
        // reaches the rows the opening reveals.
        let account = Account {
            mail_off: false,
            id: 7,
            email: "held@example.com".into(),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        };
        sidebar.start_expanded.set(Some(false));
        sidebar.rebuild(
            &[(account, vec![])],
            &Extras::default(),
            &Mailbox::Unified(Standard::Inbox),
            |_| Offers::EVERYTHING,
        );
        let heading = &sidebar.headings.borrow()[0];
        let controllers = heading.row.observe_controllers();
        assert!(
            (0..controllers.n_items())
                .filter_map(|i| controllers.item(i))
                .any(|c| c.is::<gtk::DropTarget>()),
            "a heading row lost its hold target"
        );
        assert!(!sidebar.is_expanded(7), "the account starts open");
        sidebar.open_under_hold(7);
        assert!(
            sidebar.is_expanded(7),
            "a held beat did not open the account"
        );
        sidebar.set_switch_visible(true);
        let bin = sidebar
            .switch
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .downcast::<adw::BreakpointBin>()
            .unwrap();
        let without_badge = bin.width_request();
        sidebar.set_waiting(100);
        let least = bin.width_request();
        // The badge sits over the icon's corner, as in the mockup, so the
        // switch keeps its width.
        assert_eq!(least, without_badge);
        sidebar.set_waiting(0);
        assert_eq!(bin.width_request(), without_badge);
        sidebar.set_waiting(100);
        let height = bin.height_request();
        for width in [least, 800, least, 800] {
            bin.allocate(width, height, -1, None);
            assert_eq!(sidebar.switch.has_css_class("compact"), width == least);
            assert_eq!(sidebar.switch.active_name().as_deref(), Some("mail"));
            assert_eq!(sidebar.badges[1].1.label(), gettext("99+"));
            assert!(sidebar.badges[1].1.is_visible());
            assert_eq!(bin.measure(gtk::Orientation::Horizontal, -1).0, least);
            if width == least {
                assert!(sidebar.switch.measure(gtk::Orientation::Horizontal, -1).0 <= least);
            }
        }
        let mail_min = sidebar.content.measure(gtk::Orientation::Horizontal, -1).0;
        let calendar = gtk::Box::builder().width_request(600).build();
        sidebar.show_calendar(calendar.upcast_ref());
        assert!(sidebar.content.measure(gtk::Orientation::Horizontal, -1).0 >= 600);
        sidebar.show_mail();
        assert_eq!(
            sidebar.content.measure(gtk::Orientation::Horizontal, -1).0,
            mail_min
        );
        sidebar.next.when.set_label("Next");
        let event_min = sidebar
            .next
            .button
            .measure(gtk::Orientation::Horizontal, -1)
            .0;
        sidebar.next.when.set_label(&"A long countdown ".repeat(20));
        assert_eq!(
            sidebar
                .next
                .button
                .measure(gtk::Orientation::Horizontal, -1)
                .0,
            event_min
        );
        sidebar.set_waiting(0);
        // The real stylesheet, since the toggles' padding decides what fits.
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../../data/style.css"));
        let display = gdk::Display::default().expect("a display");
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // Built after the stylesheet, as the app does, so it measures the
        // toggles as they draw.
        let sidebar = Sidebar::new(|_| {}, |_| false, |_| {}, |_| {});
        sidebar.set_switch_visible(true);
        let least = sidebar.switch_bin.width_request();
        sidebar.set_tasks_enabled(false);
        assert!(sidebar.switch.toggle_by_name("tasks").is_none());
        assert!(sidebar.switch_bin.width_request() < least);
        sidebar.set_tasks_enabled(true);
        assert!(sidebar.switch.toggle_by_name("tasks").is_some());
        assert_eq!(sidebar.switch_bin.width_request(), least);
        let window = adw::Window::new();
        window.set_content(Some(&sidebar.page));
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .has_frame(false)
            .build();
        sidebar.header.append(&menu);
        let controls = sidebar
            .header
            .first_child()
            .and_downcast::<gtk::WindowControls>()
            .expect("the row starts with the window buttons");
        for layout in [":close", "close:", ":", ":minimize,maximize,close"] {
            controls.set_decoration_layout(Some(layout));
            // The default card is 232 px wide: the 256 px pane less its
            // margin and the divider.
            for width in [232, 360] {
                let (wide, _, _) = measure_switch(true);
                let mut shapes = Vec::new();
                for place in ["mail", "calendar", "tasks", "contacts"] {
                    sidebar.switch.set_active_name(Some(place));
                    sidebar.header.allocate(width, 47, -1, None);
                    // The switch's room runs from the window buttons up to
                    // the menu button, never under it. The toggles take a
                    // frame to change size, so a test with no frame clock
                    // reads the room and the choice, not the drawn width.
                    let bin = sidebar.switch.parent().unwrap().parent().unwrap();
                    let room = bin.compute_bounds(&sidebar.header).unwrap();
                    let button = menu.compute_bounds(&sidebar.header).unwrap();
                    assert!(
                        room.x() + room.width() <= button.x() + 1.0,
                        "{layout} at {width}, {place}: {room:?} against {button:?}"
                    );
                    let compact = sidebar.switch.has_css_class("compact");
                    assert_eq!(compact, bin.width() < wide, "{layout} at {width}, {place}");
                    shapes.push(compact);
                }
                // Every place finds the same shape, whichever is open.
                assert!(
                    shapes.iter().all(|shape| *shape == shapes[0]),
                    "{layout} at {width}: {shapes:?}"
                );
                // The names show when the longest fits and drop for every place
                // when it does not: a window button on the start side of the
                // default card leaves too little.
                let room_for_names = layout != "close:" || width == 360;
                assert_eq!(!shapes[0], room_for_names, "{layout} at {width}");
            }
        }
        gtk::style_context_remove_provider_for_display(&display, &css);
        window.set_content(gtk::Widget::NONE);
        a_folder_menu_is_built_when_it_opens();
    }

    /// A folder row holds no popover until its menu opens. Hundreds of
    /// folders would otherwise each carry two finished menus.
    fn a_folder_menu_is_built_when_it_opens() {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.append(&gtk::Label::new(Some("Projects")));
        content.append(&gtk::Label::new(None));
        let row = gtk::ListBoxRow::builder().child(&content).build();
        let menu = gio::Menu::new();
        menu.append(Some("Rename…"), Some("win.label-rename"));
        row_menu(&row, &menu, Filing::Folders, "Projects");
        let list = gtk::ListBox::new();
        list.append(&row);
        let window = adw::Window::new();
        window.set_content(Some(&list));
        let options = {
            let mut stack: Vec<gtk::Widget> = row.first_child().into_iter().collect();
            let mut found = None;
            while let Some(widget) = stack.pop() {
                if let Ok(button) = widget.clone().downcast::<gtk::MenuButton>() {
                    found = Some(button);
                    break;
                }
                stack.extend(widget.next_sibling());
                stack.extend(widget.first_child());
            }
            found.expect("the row has an options button")
        };
        assert!(options.popover().is_none());
        assert!(options.menu_model().is_none());
        assert!(
            !std::iter::successors(row.first_child(), |w| w.next_sibling())
                .any(|w| w.is::<gtk::Popover>()),
            "the right-click menu waits for a right click"
        );
        options.popup();
        assert_eq!(options.menu_model().as_ref(), Some(menu.upcast_ref()));
        assert!(options.popover().is_some());
        options.popdown();
        window.set_content(gtk::Widget::NONE);
    }
}
