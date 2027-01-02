//! `CalendarSidebar`: the mini month a person jumps around with, and the
//! calendar list they show or hide calendars from. What each account's
//! row says is worked out in pure functions ([`sidebar_accounts`]) so
//! the account's offers and consent, not a widget, decide it.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Datelike, Days, NaiveDate};
use gtk::{gdk, gio, glib};
use mailrs_domain::calendar::Calendar;
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::Waiting;

use super::tint;
pub use mailrs_client::calendar::list::*;
use mailrs_client::calendar_words as words;

/// The day button's own classes for `look`.
pub fn day_classes(look: DayLook) -> Vec<&'static str> {
    let mut classes = vec!["flat"];
    if look.today {
        classes.push("today");
    }
    if look.selected {
        classes.push("selected");
    }
    if look.outside {
        classes.push("outside");
    }
    classes
}

/// The classes of the cell behind a day button, which draws the band.
pub fn band_classes(look: DayLook) -> Vec<&'static str> {
    let mut classes = vec!["mini-day"];
    if look.in_view {
        classes.push("in-view");
    }
    if look.band_start {
        classes.push("band-start");
    }
    if look.band_end {
        classes.push("band-end");
    }
    classes
}

/// A "Waiting for your answer" card's height and the gap between two,
/// from the mockup.
const WAITING_CARD: i32 = 42;
const WAITING_GAP: i32 = 8;

type OnDate = dyn Fn(NaiveDate);
type OnChange = dyn Fn(ListChange);
type OnGrant = dyn Fn(AccountId);
/// Opens the occurrence a "Waiting for your answer" card names: the
/// account, the calendar, the event's id and the occurrence's own start,
/// exactly what `CalendarView::open` takes.
type OnOpenWaiting = dyn Fn(AccountId, String, String, EpochMillis);
/// Opens a "Waiting for your answer" card's "Open mail" door: the
/// account and the thread its invitation arrived in.
type OnOpenMail = dyn Fn(AccountId, String);

/// One mini month day button, and the labels `show` fills each redraw.
/// `date` is shared with the button's own click closure through an `Rc`,
/// so `show` moving it forward is what the closure reads at the next
/// click, not a stale copy taken when the button was built.
struct MiniDay {
    /// The cell behind the button, which draws the band for the week or
    /// month in view edge to edge, where the button is only as wide as
    /// its number.
    cell: gtk::Box,
    button: gtk::Button,
    number: gtk::Label,
    dot: gtk::Widget,
    date: Rc<Cell<NaiveDate>>,
}

pub struct CalendarSidebar {
    /// The whole sidebar: the mini month, the calendar list and "Waiting
    /// for your answer" scroll as one column, with Waiting at the foot
    /// while everything fits.
    pub widget: gtk::Box,
    month_title: gtk::Label,
    /// The 1st of the month the mini month shows, which its arrows step
    /// from.
    month: Rc<Cell<NaiveDate>>,
    days: Vec<MiniDay>,
    /// The mini month's "M T W T F S S" row, kept so [`Self::week_start_changed`]
    /// can swap its letters for the new order without rebuilding the
    /// whole sidebar.
    weekday_labels: Vec<gtk::Label>,
    calendar_list: gtk::Box,
    birthdays: gtk::CheckButton,
    tasks: gtk::CheckButton,
    /// "Offline, last updated 14:32" under the mini month, hidden while
    /// nothing is wrong. Sits above `calendar_list`, not under it, so it
    /// stays on screen without scrolling whatever that list holds.
    offline_line: gtk::Label,
    /// What the calendar list was last built from. A redraw that would
    /// build the same rows leaves them, and the focus on one of them,
    /// where they are.
    listed: RefCell<Vec<SidebarAccount>>,
    /// The "Waiting for your answer" section at the foot of the column,
    /// hidden while nothing is waiting.
    waiting_section: gtk::Box,
    waiting_list: gtk::ListBox,
    /// What the waiting list was last built from, read by its own
    /// `row-activated` handler to say which occurrence a card opens, and
    /// compared before a redraw to leave unchanged rows where they are.
    waiting_shown: Rc<RefCell<Vec<Waiting>>>,
    /// The accounts, by lower-case address, whose calendars sit folded
    /// under their heading.
    folded: Rc<RefCell<HashSet<String>>>,
    /// The calendars whose reminders are muted, as `settings::muted_key`.
    muted: RefCell<HashSet<String>>,
    on_date: Rc<OnDate>,
    on_change: Rc<OnChange>,
    on_grant: Rc<OnGrant>,
    on_open_mail: Rc<OnOpenMail>,
}

impl CalendarSidebar {
    pub fn set_birthdays(&self, shown: bool) {
        self.birthdays.set_active(shown);
    }

    pub fn set_tasks(&self, enabled: bool, shown: bool) {
        self.tasks.set_visible(enabled);
        self.tasks.set_active(shown);
    }

    /// `on_date` runs for a day cell, and for the mini month's own
    /// Previous/Next Month arrows with the 1st of that month. The view
    /// goes to the date and calls `show` again, so the grid and the mini
    /// month always show the same month. `on_change` hears each choice
    /// made in the calendar list.
    pub fn new(
        on_date: impl Fn(NaiveDate) + 'static,
        on_change: impl Fn(ListChange) + 'static,
        on_grant: impl Fn(AccountId) + 'static,
        on_open_waiting: impl Fn(AccountId, String, String, EpochMillis) + 'static,
        on_open_mail: impl Fn(AccountId, String) + 'static,
    ) -> Rc<CalendarSidebar> {
        let on_date: Rc<OnDate> = Rc::new(on_date);
        let on_change: Rc<OnChange> = Rc::new(on_change);
        let on_grant: Rc<OnGrant> = Rc::new(on_grant);
        let on_open_waiting: Rc<OnOpenWaiting> = Rc::new(on_open_waiting);
        let on_open_mail: Rc<OnOpenMail> = Rc::new(on_open_mail);

        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            // The redesign's sidebar card (`Sidebar::page`, A2) sits 8 px
            // in from the window, and these 18 px inside it put the mini
            // month's title and the calendar list at x 26 of the window,
            // where calendar_mock.py draws them.
            .margin_start(18)
            .margin_end(18)
            .margin_top(6)
            .margin_bottom(12)
            // Takes the room the column has spare, which keeps "Waiting
            // for your answer" at the foot while everything fits.
            .vexpand(true)
            .build();
        // The mini month, the calendar list and "Waiting for your answer"
        // scroll as one column. With Waiting pinned below a scroller of
        // its own, a short window left the last calendars a sliver of
        // list to scroll in, cut between rows, so the list looked done.
        // A viewport gives its child at least its own height, so while
        // everything fits the column fills the sidebar and Waiting sits
        // at the foot as the mockup draws it.
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        column.append(&content);
        // A viewport of its own rather than the one the scroller would
        // make, to size the column by its natural height: at its minimum
        // the Waiting list below shrinks to less than its two cards.
        let viewport = gtk::Viewport::builder()
            .child(&column)
            .vscroll_policy(gtk::ScrollablePolicy::Natural)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&viewport)
            .build();
        // The window's foot cuts the column at whatever pixel is left,
        // often through a line of text. A short fade in the sidebar's own
        // colour marks that more sits below instead. GTK's CSS has no
        // mask-image, so the fade is a strip laid over the scroller's
        // foot, shown only while the column runs past it.
        let fade = gtk::Box::builder()
            .css_classes(["list-fade"])
            .height_request(24)
            .valign(gtk::Align::End)
            .can_target(false)
            .can_focus(false)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let overlay = gtk::Overlay::builder()
            .child(&scroller)
            .vexpand(true)
            .build();
        overlay.add_overlay(&fade);
        let adjustment = scroller.vadjustment();
        let show_fade = {
            let fade = fade.clone();
            move |a: &gtk::Adjustment| {
                fade.set_visible(more_below(a.value(), a.page_size(), a.upper()));
            }
        };
        show_fade(&adjustment);
        adjustment.connect_changed(show_fade.clone());
        adjustment.connect_value_changed(show_fade);
        widget.append(&overlay);

        let month_title = gtk::Label::builder()
            .css_classes(["mini-month-title"])
            .hexpand(true)
            .xalign(0.0)
            .build();
        // The mockup draws the month arrows as the glyphs ‹ and ›, lighter
        // than the header's arrows. Each glyph is a child label, since GTK
        // names a button after its own label, over the names below.
        let previous = gtk::Button::builder()
            .child(&gtk::Label::new(Some("‹")))
            .css_classes(["flat", "dim-label"])
            .build();
        let next = gtk::Button::builder()
            .child(&gtk::Label::new(Some("›")))
            .css_classes(["flat", "dim-label"])
            .build();
        crate::ui::name(&previous, &gettext("Previous Month"));
        crate::ui::name(&next, &gettext("Next Month"));
        let header = gtk::Box::builder()
            .spacing(0)
            .css_classes(["mini-month-header"])
            .build();
        header.append(&month_title);
        header.append(&previous);
        header.append(&next);
        content.append(&header);

        let weekdays = gtk::Grid::builder()
            .column_homogeneous(true)
            .margin_top(4)
            .build();
        let mut weekday_labels = Vec::with_capacity(7);
        for (column, initial) in weekday_initials().into_iter().enumerate() {
            let label = gtk::Label::builder()
                .label(&initial)
                .css_classes(["mini-month-weekday"])
                .build();
            weekdays.attach(&label, column as i32, 0, 1, 1);
            weekday_labels.push(label);
        }
        content.append(&weekdays);

        let mini = gtk::Grid::builder()
            .row_spacing(4)
            .valign(gtk::Align::Start)
            .column_homogeneous(true)
            .css_classes(["mini-month"])
            .build();
        // A placeholder date for each button before the first `show`;
        // never read, since `connect_clicked` always fires after a real
        // date landed there.
        let placeholder = chrono::Local::now().date_naive();
        let mut days = Vec::with_capacity(42);
        for row in 0..6i32 {
            for column in 0..7i32 {
                let number = gtk::Label::new(None);
                // The dot hangs under the number without taking a line of
                // its own, so each day is the mockup's 26 pixels tall.
                let dot = gtk::Box::builder()
                    .css_classes(["dot"])
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::End)
                    .margin_bottom(2)
                    .can_target(false)
                    .build();
                let inner = gtk::Overlay::builder().child(&number).build();
                inner.add_overlay(&dot);
                let button = gtk::Button::builder()
                    .child(&inner)
                    .halign(gtk::Align::Center)
                    .hexpand(true)
                    .build();
                let cell = gtk::Box::builder().css_classes(["mini-day"]).build();
                cell.append(&button);
                mini.attach(&cell, column, row, 1, 1);
                let date = Rc::new(Cell::new(placeholder));
                days.push(MiniDay {
                    cell,
                    button,
                    number,
                    dot: dot.upcast(),
                    date,
                });
            }
        }
        content.append(&mini);

        // Offline, or the account's last calendar sync failed: a small
        // row right under the mini month, hidden while all is well. It
        // sits above the calendar list, not under it, so it is on
        // screen without scrolling however many calendars are listed or
        // how short the window is; the sidebar's redesign can move it,
        // and `dim_line`'s own styling keeps it looking at home here in
        // the meantime.
        let offline_line = dim_line("");
        offline_line.set_visible(false);
        content.append(&offline_line);

        let birthdays = gtk::CheckButton::builder()
            .label(gettext("Birthdays"))
            .css_classes(["calendar-extra"])
            .margin_top(8)
            .build();
        crate::ui::name(&birthdays, &gettext("Birthdays"));
        birthdays.connect_toggled({
            let on_change = Rc::clone(&on_change);
            move |button| on_change(ListChange::Birthdays(button.is_active()))
        });
        let tasks = gtk::CheckButton::builder()
            .label(gettext("Tasks"))
            .css_classes(["calendar-extra"])
            .build();
        crate::ui::name(&tasks, &gettext("Tasks"));
        tasks.connect_toggled({
            let on_change = Rc::clone(&on_change);
            move |button| on_change(ListChange::Tasks(button.is_active()))
        });
        // A box of their own: `content` leaves 10 px between its parts.
        let extras = gtk::Box::new(gtk::Orientation::Vertical, 0);
        extras.append(&birthdays);
        extras.append(&tasks);
        content.append(&extras);

        let calendar_list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .margin_top(8)
            .build();
        content.append(&calendar_list);

        // calendar_mock.py sets the heading's text at x 26 of the window,
        // like the mini month, and the cards from 18 to 238; the section
        // sits 10 px into the card, so the heading takes 8 more.
        let waiting_heading = gtk::Label::builder()
            .label(gettext("Waiting for your answer"))
            .css_classes(["waiting-heading"])
            .xalign(0.0)
            .margin_start(8)
            .build();
        let waiting_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["waiting-list"])
            .build();
        // The mockup gives the section room for two whole cards, 42 px
        // each with 8 px between. More than two scroll inside it, so a
        // long run of invitations never pushes the calendars far up.
        let waiting_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(2 * WAITING_CARD + WAITING_GAP)
            .child(&waiting_list)
            .build();
        let waiting_section = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_start(10)
            .margin_end(10)
            .margin_top(12)
            // The mockup leaves 36 px under the last card.
            .margin_bottom(36)
            .visible(false)
            .build();
        waiting_section.append(&waiting_heading);
        waiting_section.append(&waiting_scroller);
        column.append(&waiting_section);
        let waiting_shown: Rc<RefCell<Vec<Waiting>>> = Rc::new(RefCell::new(Vec::new()));
        waiting_list.connect_row_activated({
            let (shown, open_waiting) = (Rc::clone(&waiting_shown), Rc::clone(&on_open_waiting));
            move |_, row| {
                let Some(w) = shown.borrow().get(row.index() as usize).cloned() else {
                    return;
                };
                open_waiting(w.account_id, w.calendar, w.id, w.start);
            }
        });

        let sidebar = Rc::new(CalendarSidebar {
            widget,
            month_title,
            month: Rc::new(Cell::new(placeholder)),
            days,
            weekday_labels,
            calendar_list,
            birthdays,
            tasks,
            offline_line,
            listed: RefCell::new(Vec::new()),
            waiting_section,
            waiting_list,
            waiting_shown,
            folded: Rc::new(RefCell::new(HashSet::new())),
            muted: RefCell::new(HashSet::new()),
            on_date,
            on_change,
            on_grant,
            on_open_mail,
        });
        sidebar
            .widget
            .insert_action_group("calendars", Some(&list_actions(&sidebar.on_change)));

        for day in &sidebar.days {
            let on_date = Rc::clone(&sidebar.on_date);
            let date = Rc::clone(&day.date);
            day.button.connect_clicked(move |_| on_date(date.get()));
        }
        for (button, step) in [(&previous, -1), (&next, 1)] {
            let on_date = Rc::clone(&sidebar.on_date);
            let month = Rc::clone(&sidebar.month);
            button.connect_clicked(move |_| on_date(adjacent_month(month.get(), step)));
        }

        sidebar
    }

    /// Redraws the mini month around `selected`, the day the view sits
    /// on, with `band` ([`in_view`]) marking what the grid shows, and
    /// rebuilds the calendar list from `accounts` ([`sidebar_accounts`]
    /// and [`take_off_the_list`]) when it differs from the list on
    /// screen.
    pub fn show(
        &self,
        selected: NaiveDate,
        band: Option<(NaiveDate, NaiveDate)>,
        today: NaiveDate,
        busy_days: &HashSet<NaiveDate>,
        accounts: &[SidebarAccount],
    ) {
        self.show_month(selected, band, today, busy_days);
        if *self.listed.borrow() != accounts {
            self.rebuild_calendar_list(accounts);
            self.listed.replace(accounts.to_vec());
        }
    }

    /// Redraws the "Waiting for your answer" section from `waiting`
    /// ([`mailrs_sync::Invitations::waiting_for_answer`]'s own order),
    /// hiding the section while nothing is waiting. Rebuilt only when
    /// the rows differ from what is already shown, so a screen reader
    /// mid-walk keeps its place, as [`Self::show`] does for the calendar
    /// list.
    pub fn show_waiting(&self, waiting: &[Waiting]) {
        if self.waiting_shown.borrow().as_slice() == waiting {
            return;
        }
        while let Some(child) = self.waiting_list.first_child() {
            self.waiting_list.remove(&child);
        }
        for w in waiting {
            self.waiting_list.append(&self.waiting_row(w));
        }
        self.waiting_section.set_visible(!waiting.is_empty());
        self.waiting_shown.replace(waiting.to_vec());
    }

    /// One "Waiting for your answer" card: the mail icon, the title, and
    /// the day and time with an "Open mail" door beside it. The door
    /// shows only while the store holds the message the invitation came
    /// in; without it the card stays, since it still opens the event.
    fn waiting_row(&self, w: &Waiting) -> gtk::ListBoxRow {
        let icon = gtk::Image::from_icon_name("mail-unread-symbolic");
        icon.add_css_class("waiting-icon");
        icon.set_pixel_size(16);
        let title = gtk::Label::builder()
            .label(&w.title)
            .css_classes(["waiting-title"])
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .build();
        // The mockup sets the line as one run of text, "Wed 15:00 · Open
        // mail", so the pieces sit with no spacing of their own and the
        // dot carries its single spaces.
        let when_row = gtk::Box::builder().spacing(0).build();
        when_row.append(
            &gtk::Label::builder()
                .label(words::waiting_when_words(
                    w.start,
                    w.all_day,
                    &chrono::Local,
                    chrono::Local::now().date_naive(),
                ))
                .css_classes(["waiting-when", "dim-label"])
                .xalign(0.0)
                .build(),
        );
        if let Some(thread_id) = &w.thread_id {
            when_row.append(
                &gtk::Label::builder()
                    .label(" · ")
                    .css_classes(["waiting-when", "dim-label"])
                    .build(),
            );
            // A child label, since GTK names a button after its own label
            // over the name set below, and each card's door must say
            // which event's mail it opens.
            let mail_button = gtk::Button::builder()
                .child(
                    &gtk::Label::builder()
                        .label(gettext("Open mail"))
                        .css_classes(["waiting-when", "dim-label"])
                        .build(),
                )
                .css_classes(["flat", "waiting-mail-link"])
                .valign(gtk::Align::Center)
                .build();
            crate::ui::name(&mail_button, &words::waiting_mail_name(&w.title));
            let (on_open_mail, account_id, thread_id) = (
                Rc::clone(&self.on_open_mail),
                w.account_id,
                thread_id.clone(),
            );
            mail_button.connect_clicked(move |_| on_open_mail(account_id, thread_id.clone()));
            when_row.append(&mail_button);
        }
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .spacing(0)
            .build();
        text.append(&title);
        text.append(&when_row);
        let content = gtk::Box::builder()
            .spacing(8)
            .margin_start(10)
            .margin_end(10)
            .valign(gtk::Align::Center)
            .build();
        content.append(&icon);
        content.append(&text);
        let row = gtk::ListBoxRow::builder()
            .child(&content)
            .css_classes(["waiting-card"])
            .activatable(true)
            .build();
        crate::ui::describe(
            &row,
            &w.title,
            &words::waiting_card_detail(
                w.start,
                w.all_day,
                &chrono::Local,
                chrono::Local::now().date_naive(),
            ),
        );
        row
    }

    /// Records that the person showed or hid a calendar with its own
    /// check, which already says so, so the next `show` finds nothing
    /// new to rebuild.
    pub fn note_shown(&self, account_id: AccountId, calendar_id: &str, shown: bool) {
        for account in self.listed.borrow_mut().iter_mut() {
            if account.id != account_id {
                continue;
            }
            if let CalendarReach::Calendars(calendars) | CalendarReach::PrimaryOnly(calendars) =
                &mut account.reach
            {
                for calendar in calendars.iter_mut().filter(|c| c.id == calendar_id) {
                    calendar.shown = shown;
                }
            }
        }
    }

    /// Swaps the mini month's "M T W T F S S" row for the new order
    /// after the "Week Starts On" choice changes. The day numbers move
    /// with it the next time [`Self::show_month`] runs.
    pub fn week_start_changed(&self) {
        for (label, initial) in self.weekday_labels.iter().zip(weekday_initials()) {
            label.set_label(&initial);
        }
    }

    /// Shows or hides the "Offline, last updated 14:32" line under the
    /// calendar list; `None` hides it. [`mailrs_client::calendar_words::offline_line`]
    /// decides the words.
    pub fn set_offline_line(&self, text: Option<&str>) {
        match text {
            Some(text) => {
                self.offline_line.set_label(text);
                self.offline_line.set_visible(true);
            }
            None => self.offline_line.set_visible(false),
        }
    }

    /// Sets the accounts whose calendars start folded, by lower-case
    /// address, before the first [`Self::show`] builds the list.
    pub fn set_folded(&self, folded: HashSet<String>) {
        self.folded.replace(folded);
    }

    /// Sets the muted calendars and redraws the list, so each row's menu
    /// offers the other choice.
    pub fn set_muted(&self, muted: HashSet<String>) {
        if self.muted.replace(muted.clone()) != muted {
            self.rebuild_calendar_list(&self.listed.borrow());
        }
    }

    /// Redraws the mini month around `selected` alone.
    fn show_month(
        &self,
        selected: NaiveDate,
        band: Option<(NaiveDate, NaiveDate)>,
        today: NaiveDate,
        busy_days: &HashSet<NaiveDate>,
    ) {
        let first_of_month = selected.with_day(1).unwrap_or(selected);
        self.month.set(first_of_month);
        self.month_title.set_label(
            &first_of_month
                .format_localized(&gettext("%B %Y"), date_locale())
                .to_string(),
        );
        let first_shown = week_start_of(first_of_month);
        let weeks = weeks_shown(first_of_month);
        for (index, day) in self.days.iter().enumerate() {
            day.cell.set_visible(index / 7 < weeks);
            let date = first_shown + Days::new(index as u64);
            day.date.set(date);
            day.number.set_label(&date.day().to_string());
            let has_events = busy_days.contains(&date);
            day.dot.set_visible(has_events);
            let look = day_look(date, index % 7, today, selected, first_of_month, band);
            day.button.set_css_classes(&day_classes(look));
            day.cell.set_css_classes(&band_classes(look));
            day.button
                .update_state(&[gtk::accessible::State::Selected(Some(look.selected))]);
            crate::ui::name(&day.button, &words::mini_day_words(date, has_events));
        }
    }

    fn rebuild_calendar_list(&self, accounts: &[SidebarAccount]) {
        while let Some(child) = self.calendar_list.first_child() {
            self.calendar_list.remove(&child);
        }
        // The subscriptions are no account's, so their group closes the list.
        let ordered = accounts
            .iter()
            .filter(|a| !a.is_feeds())
            .chain(accounts.iter().filter(|a| a.is_feeds()));
        for account in ordered.filter(|a| shows_heading(a)) {
            // The gap under the heading sits inside the part that folds,
            // so a folded account's heading runs straight on to the next.
            let body = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .margin_top(12)
                .build();
            match &account.reach {
                CalendarReach::Calendars(calendars) => {
                    for calendar in calendars {
                        body.append(&self.calendar_row(account, calendar));
                    }
                }
                CalendarReach::PrimaryOnly(calendars) => {
                    for calendar in calendars {
                        body.append(&self.calendar_row(account, calendar));
                    }
                    body.append(&self.grant_row(
                        account.id,
                        &gettext("Grant Access to show shared calendars"),
                        None,
                    ));
                }
                CalendarReach::Withheld => {
                    body.append(&dim_line(&gettext(
                        "Penguin Mail cannot see this account's calendars",
                    )));
                    body.append(&self.grant_row(
                        account.id,
                        &gettext("Grant Access"),
                        Some(&account.address),
                    ));
                }
                CalendarReach::NotOffered(reason) => {
                    body.append(&dim_line(reason));
                }
                CalendarReach::NotConnected => {
                    body.append(&dim_line(&gettext("Not connected")));
                    body.append(&self.connect_row(account.id, &account.address));
                }
            }
            if account.needs_sign_in() {
                body.append(&dim_line(&gettext("The server refused the password")));
                body.append(&sign_in_row(account));
            } else if account.needs_certificate() {
                body.append(&dim_line(&mailrs_client::certificate::waiting_line()));
                body.append(&certificate_row(account));
            }
            let title = account.title();
            let folded = self
                .folded
                .borrow()
                .contains(&account.address.to_lowercase());
            let revealer = gtk::Revealer::builder()
                .child(&body)
                .reveal_child(!folded)
                .transition_type(gtk::RevealerTransitionType::SlideDown)
                .transition_duration(150)
                .build();
            let heading = self.heading(&account.address, &title, folded, &revealer);
            if account.calendar_only() && !account.is_feeds() {
                let line = gtk::Box::builder()
                    .spacing(2)
                    .css_classes(["calendar-account"])
                    .build();
                heading.set_hexpand(true);
                line.append(&heading);
                line.append(&account_menu(account));
                self.calendar_list.append(&line);
            } else {
                self.calendar_list.append(&heading);
            }
            self.calendar_list.append(&revealer);
        }
        let adding = adding_accounts(accounts);
        // A hairline closes the accounts' lists, so Add Calendar and
        // Hidden Calendars read as acting on the whole list rather than
        // on the last account, whose note can sit right above them.
        // Add Calendar is always there: a link needs no account.
        {
            self.calendar_list.append(
                &gtk::Separator::builder()
                    .css_classes(["calendar-list-end"])
                    .build(),
            );
        }
        let adding: Vec<(AccountId, String, bool)> = adding
            .into_iter()
            .map(|(id, address)| {
                let subscribes = accounts.iter().any(|a| a.id == id && a.subscribes);
                (id, address, subscribes)
            })
            .collect();
        self.calendar_list.append(&add_menu(&adding));
        if hidden_count(accounts) > 0 {
            self.calendar_list.append(&hidden_menu(accounts));
        }
    }

    /// An account's heading: its address, which folds the calendars under
    /// it away and opens them again, as a mail account's heading does.
    /// The chevron shows while the account is folded, or under the
    /// pointer or the focus, so an open list looks as the mockup draws it.
    fn heading(
        &self,
        address: &str,
        title: &str,
        folded: bool,
        revealer: &gtk::Revealer,
    ) -> gtk::Button {
        let label = gtk::Label::builder()
            .label(title)
            // A2's heading class (`app/data/style.css`) sets the size,
            // weight and faint colour every sidebar heading shares; an
            // account's address stays sentence case, so it takes none of
            // that rule's capitals.
            .css_classes(["sidebar-section"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        let chevron = gtk::Image::builder()
            .icon_name(chevron_icon(folded))
            .pixel_size(12)
            .css_classes(["calendar-chevron"])
            .build();
        let content = gtk::Box::builder().spacing(4).build();
        content.append(&label);
        content.append(&chevron);
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["flat", "calendar-heading"])
            .margin_top(14)
            .build();
        if folded {
            button.add_css_class("folded");
        }
        crate::ui::describe(
            &button,
            title,
            &gettext("Show or hide this account's calendars"),
        );
        button.update_state(&[gtk::accessible::State::Expanded(Some(!folded))]);
        let (folded_set, on_change, revealer) = (
            Rc::clone(&self.folded),
            Rc::clone(&self.on_change),
            revealer.clone(),
        );
        let address = address.to_string();
        button.connect_clicked(move |button| {
            let key = address.to_lowercase();
            // The borrow ends here, before the widgets and the change
            // below run any handler of their own.
            let now_folded = {
                let mut set = folded_set.borrow_mut();
                if set.remove(&key) {
                    false
                } else {
                    set.insert(key);
                    true
                }
            };
            revealer.set_reveal_child(!now_folded);
            chevron.set_icon_name(Some(chevron_icon(now_folded)));
            match now_folded {
                true => button.add_css_class("folded"),
                false => button.remove_css_class("folded"),
            }
            button.update_state(&[gtk::accessible::State::Expanded(Some(!now_folded))]);
            on_change(ListChange::Folded {
                address: address.clone(),
                folded: now_folded,
            });
        });
        button
    }

    fn calendar_row(&self, account: &SidebarAccount, calendar: &Calendar) -> gtk::Box {
        let account_id = account.id;
        let row = gtk::Box::builder()
            .spacing(8)
            .css_classes(["calendar-row"])
            .build();
        let check = gtk::CheckButton::builder()
            .active(calendar.shown)
            .css_classes(["calendar-check", &tint::css_class(&calendar.color)])
            .build();
        // Two accounts can each have a calendar called Personal; the
        // account address tells them apart.
        let problem = account.problems.get(&calendar.id);
        let detail = row_detail(account, calendar);
        crate::ui::describe(&check, &calendar.name, &detail);
        let label = gtk::Label::builder()
            .label(&calendar.name)
            .css_classes(["calendar-name"])
            .hexpand(true)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .build();
        row.append(&check);
        row.append(&label);
        // A read that failed keeps the events and says so, quietly.
        if let Some(why) = problem {
            let mark = gtk::Image::from_icon_name("dialog-warning-symbolic");
            mark.add_css_class("calendar-lock");
            mark.set_pixel_size(12);
            mark.set_tooltip_text(Some(why));
            row.append(&mark);
        }
        if !calendar.access.can_write() {
            let lock = gtk::Image::from_icon_name("penguin-mail-lock-symbolic");
            lock.add_css_class("calendar-lock");
            lock.set_pixel_size(12);
            row.append(&lock);
        }
        let options = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&calendar_menu(
                account_id,
                calendar,
                account.changeable,
                account.subscribes,
                self.muted
                    .borrow()
                    .contains(&mailrs_client::settings::muted_key(
                        account_id,
                        &calendar.id,
                    )),
            ))
            .css_classes(["flat", "circular", "calendar-options"])
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Calendar options"))
            .build();
        crate::ui::name(
            &options,
            &fill(
                &gettext("Options for {calendar}"),
                &[("calendar", &calendar.name)],
            ),
        );
        crate::ui::name_menu_items_of(&options);
        row.append(&options);
        // A right click or a long press anywhere on the row opens the
        // same menu, from the button, which shows while the pointer is
        // on the row.
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let menu = options.clone();
        click.connect_pressed(move |_, _, _, _| {
            if crate::ui::safe_popover::may_present(&menu) {
                menu.popup();
            }
        });
        row.add_controller(click);
        let press = gtk::GestureLongPress::new();
        let menu = options.clone();
        press.connect_pressed(move |_, _, _| {
            if crate::ui::safe_popover::may_present(&menu) {
                menu.popup();
            }
        });
        row.add_controller(press);
        let on_change = Rc::clone(&self.on_change);
        let calendar_id = calendar.id.clone();
        check.connect_toggled(move |check| {
            on_change(ListChange::Shown {
                account: account_id,
                calendar: calendar_id.clone(),
                shown: check.is_active(),
            })
        });
        row
    }

    /// Connect, under an account whose calendar has no token: the
    /// window's one path for it, which asks for the consent.
    fn connect_row(&self, account_id: AccountId, account: &str) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(gettext("Connect"))
            .css_classes(["flat", "calendar-fix"])
            .halign(gtk::Align::Start)
            .build();
        crate::ui::name(
            &button,
            &fill(
                &gettext("Connect the calendar for {account}"),
                &[("account", account)],
            ),
        );
        let on_grant = Rc::clone(&self.on_grant);
        button.connect_clicked(move |_| on_grant(account_id));
        button
    }

    /// A Grant Access button, named "Grant Access for {account}" when
    /// `account` is given, so several such rows read apart, as
    /// `app/src/ui/contacts_prefs.rs`'s `grant_access_row` does.
    fn grant_row(&self, account_id: AccountId, label: &str, account: Option<&str>) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(label)
            .css_classes(["flat", "calendar-fix"])
            .halign(gtk::Align::Start)
            .build();
        if let Some(account) = account {
            crate::ui::name(
                &button,
                &fill(
                    &gettext("Grant Access for {account}"),
                    &[("account", account)],
                ),
            );
        }
        let on_grant = Rc::clone(&self.on_grant);
        button.connect_clicked(move |_| on_grant(account_id));
        button
    }
}

/// The window's action that signs an account in again, taking its id.
const SIGN_IN_AGAIN: &str = "win.account-reconnect";
/// The window's action that shows the certificate an account waits on.
const REVIEW_CERTIFICATE: &str = "win.account-certificate";
/// The window's action that types the address book beside the account.
const CONTACTS_SERVER: &str = "win.account-contacts-server";
/// The window's action that asks before removing an account.
const REMOVE_ACCOUNT: &str = "win.account-remove";

/// Sign In Again under a calendar account whose server refused its
/// password, which opens Add Account on that account's server.
fn sign_in_row(account: &SidebarAccount) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(gettext("Sign In Again"))
        .css_classes(["flat", "calendar-fix"])
        .halign(gtk::Align::Start)
        .action_name(SIGN_IN_AGAIN)
        .action_target(&account.id.to_variant())
        .build();
    crate::ui::name(
        &button,
        &fill(
            &gettext("Sign in again to {account}"),
            &[("account", &account.address)],
        ),
    );
    button
}

/// Review Certificate under a calendar account whose server shows one
/// nobody accepted.
fn certificate_row(account: &SidebarAccount) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(gettext("Review Certificate"))
        .css_classes(["flat", "calendar-fix"])
        .halign(gtk::Align::Start)
        .action_name(REVIEW_CERTIFICATE)
        .action_target(&account.id.to_variant())
        .build();
    crate::ui::name(
        &button,
        &mailrs_client::certificate::banner_title(&account.address),
    );
    button
}

/// The menu on a calendar account's heading: what the mail sidebar's
/// heading offers an account, of which a calendar account has only how it
/// signs in and whether it stays.
fn account_menu(account: &SidebarAccount) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    for (label, action) in [
        (gettext("Sign In Again…"), SIGN_IN_AGAIN),
        (gettext("Contacts Server…"), CONTACTS_SERVER),
        (gettext("Remove Account…"), REMOVE_ACCOUNT),
    ] {
        let item = gio::MenuItem::new(Some(&label), None);
        item.set_action_and_target_value(Some(action), Some(&account.id.to_variant()));
        let section = gio::Menu::new();
        section.append_item(&item);
        menu.append_section(None, &section);
    }
    let options = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .menu_model(&menu)
        .css_classes(["flat", "circular", "calendar-options"])
        .valign(gtk::Align::Center)
        .margin_top(14)
        .tooltip_text(gettext("Account options"))
        .build();
    crate::ui::name(
        &options,
        &fill(
            &gettext("Options for {account}"),
            &[("account", &account.address)],
        ),
    );
    crate::ui::name_menu_items_of(&options);
    options
}

fn chevron_icon(folded: bool) -> &'static str {
    match folded {
        true => "penguin-mail-chevron-right-symbolic",
        false => "penguin-mail-chevron-down-symbolic",
    }
}

/// The `calendars` actions the row menus and the Hidden Calendars menu
/// name, each taking the account and the calendar's id.
fn list_actions(on_change: &Rc<OnChange>) -> gio::SimpleActionGroup {
    let actions = gio::SimpleActionGroup::new();
    for (name, listed) in [("hide", false), ("unhide", true)] {
        let action = gio::SimpleAction::new(
            name,
            Some(glib::VariantTy::new("(xs)").expect("a valid type")),
        );
        let on_change = Rc::clone(on_change);
        action.connect_activate(move |_, target| {
            if let Some((account, calendar)) = target.and_then(|t| t.get::<(AccountId, String)>()) {
                on_change(ListChange::Listed {
                    account,
                    calendar,
                    listed,
                });
            }
        });
        actions.add_action(&action);
    }
    let mute = gio::SimpleAction::new(
        "mute",
        Some(glib::VariantTy::new("(xsb)").expect("a valid type")),
    );
    let on_mute = Rc::clone(on_change);
    mute.connect_activate(move |_, target| {
        if let Some((account, calendar, muted)) =
            target.and_then(|t| t.get::<(AccountId, String, bool)>())
        {
            on_mute(ListChange::Muted {
                account,
                calendar,
                muted,
            });
        }
    });
    actions.add_action(&mute);
    let color = gio::SimpleAction::new(
        "color",
        Some(glib::VariantTy::new("(xss)").expect("a valid type")),
    );
    let on_color = Rc::clone(on_change);
    color.connect_activate(move |_, target| {
        if let Some((account, calendar, color)) =
            target.and_then(|t| t.get::<(AccountId, String, String)>())
        {
            let color = (!color.is_empty()).then_some(color);
            on_color(ListChange::Color {
                account,
                calendar,
                color,
            });
        }
    });
    actions.add_action(&color);
    for name in ["rename", "delete", "unsubscribe", "refresh"] {
        let action = gio::SimpleAction::new(
            name,
            Some(glib::VariantTy::new("(xs)").expect("a valid type")),
        );
        let on_change = Rc::clone(on_change);
        action.connect_activate(move |action, target| {
            if let Some((account, calendar)) = target.and_then(|t| t.get::<(AccountId, String)>()) {
                on_change(match action.name().as_str() {
                    "rename" => ListChange::Rename { account, calendar },
                    "unsubscribe" => ListChange::Unsubscribe { account, calendar },
                    "refresh" => ListChange::Refresh { account, calendar },
                    _ => ListChange::Delete { account, calendar },
                });
            }
        });
        actions.add_action(&action);
    }
    let link = gio::SimpleAction::new("link", None);
    let on_link = Rc::clone(on_change);
    link.connect_activate(move |_, _| on_link(ListChange::Link));
    actions.add_action(&link);
    for (name, kind) in [
        ("new", AddKind::New),
        ("subscribe", AddKind::Subscribe),
        ("holidays", AddKind::Holidays),
    ] {
        let action = gio::SimpleAction::new(name, Some(glib::VariantTy::INT64));
        let on_change = Rc::clone(on_change);
        action.connect_activate(move |_, target| {
            if let Some(account) = target.and_then(|t| t.get::<AccountId>()) {
                on_change(ListChange::Add { account, kind });
            }
        });
        actions.add_action(&action);
    }
    actions
}

/// Add Calendar at the foot of the list: a new calendar, a subscription
/// and the holiday calendars, under each account's address when more
/// than one account can take them.
fn add_menu(accounts: &[(AccountId, String, bool)]) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    for (account, address, subscribes) in accounts {
        let section = gio::Menu::new();
        for kind in add_items(*subscribes) {
            let (label, action) = match kind {
                AddKind::New => (gettext("New Calendar…"), "calendars.new"),
                AddKind::Subscribe => (gettext("Subscribe to Calendar…"), "calendars.subscribe"),
                AddKind::Holidays => (gettext("Holiday Calendars…"), "calendars.holidays"),
            };
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some(action), Some(&account.to_variant()));
            section.append_item(&item);
        }
        let heading = (accounts.len() > 1).then_some(address.as_str());
        menu.append_section(heading, &section);
    }
    // A link belongs to no account, and says so beside accounts' own.
    let link = gio::Menu::new();
    link.append(Some(&link_title()), Some("calendars.link"));
    menu.append_section(link_heading(accounts.len()).as_deref(), &link);
    let content = gtk::Box::builder().spacing(6).build();
    content.append(
        &gtk::Image::builder()
            .icon_name("list-add-symbolic")
            .pixel_size(14)
            .build(),
    );
    content.append(
        &gtk::Label::builder()
            .label(gettext("Add Calendar"))
            .css_classes(["calendar-name"])
            .build(),
    );
    let button = gtk::MenuButton::builder()
        .child(&content)
        .menu_model(&menu)
        .css_classes(["flat", "add-calendar"])
        .halign(gtk::Align::Start)
        .margin_top(12)
        .build();
    crate::ui::name(&button, &gettext("Add Calendar"));
    crate::ui::name_menu_items_of(&button);
    button
}

/// A calendar row's menu ([`row_menu`]): Hide from the List, Color with
/// Gmail's label colors and the calendar's own color back, and for a
/// calendar the account owns, Rename and Delete in a section of their
/// own.
fn calendar_menu(
    account_id: AccountId,
    calendar: &Calendar,
    changeable: bool,
    subscribes: bool,
    muted: bool,
) -> gio::Menu {
    let items = row_menu(calendar, changeable, subscribes);
    let target = (account_id, calendar.id.as_str()).to_variant();
    let calendar = calendar.id.as_str();
    let menu = gio::Menu::new();
    let hide = gio::MenuItem::new(Some(&gettext("Hide from the List")), None);
    hide.set_action_and_target_value(Some("calendars.hide"), Some(&target));
    menu.append_item(&hide);
    let mute = gio::MenuItem::new(
        Some(&match muted {
            true => gettext("Unmute Reminders"),
            false => gettext("Mute Reminders"),
        }),
        None,
    );
    mute.set_action_and_target_value(
        Some("calendars.mute"),
        Some(&(account_id, calendar, !muted).to_variant()),
    );
    menu.append_item(&mute);
    let colors = gio::Menu::new();
    for (index, (hex, _)) in mailrs_client::format::LABEL_COLORS.iter().enumerate() {
        let entry = gio::MenuItem::new(Some(&mailrs_client::format::label_color_name(index)), None);
        entry.set_action_and_target_value(
            Some("calendars.color"),
            Some(&(account_id, calendar, *hex).to_variant()),
        );
        colors.append_item(&entry);
    }
    let original = gio::Menu::new();
    let entry = gio::MenuItem::new(Some(&gettext("Original Color")), None);
    entry.set_action_and_target_value(
        Some("calendars.color"),
        Some(&(account_id, calendar, "").to_variant()),
    );
    original.append_item(&entry);
    colors.append_section(None, &original);
    if items.contains(&RowItem::Color) {
        menu.append_submenu(Some(&gettext("Color")), &colors);
    }
    let owned = gio::Menu::new();
    for (item, label, action) in [
        (RowItem::Refresh, gettext("Refresh"), "calendars.refresh"),
        (RowItem::Rename, gettext("Rename…"), "calendars.rename"),
        (RowItem::Delete, gettext("Delete…"), "calendars.delete"),
        (
            RowItem::Unsubscribe,
            gettext("Unsubscribe…"),
            "calendars.unsubscribe",
        ),
    ] {
        if items.contains(&item) {
            let entry = gio::MenuItem::new(Some(&label), None);
            entry.set_action_and_target_value(Some(action), Some(&target));
            owned.append_item(&entry);
        }
    }
    if owned.n_items() > 0 {
        menu.append_section(None, &owned);
    }
    menu
}

/// "Hidden Calendars" at the foot of the list, while any calendar is off
/// it: a menu that puts each one back, under its account's address when
/// more than one account has hidden some.
fn hidden_menu(accounts: &[SidebarAccount]) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let hiding: Vec<&SidebarAccount> = accounts.iter().filter(|a| !a.hidden.is_empty()).collect();
    for account in &hiding {
        let section = gio::Menu::new();
        for calendar in &account.hidden {
            let item = gio::MenuItem::new(
                Some(&fill(
                    &gettext("Show {calendar}"),
                    &[("calendar", &calendar.name)],
                )),
                None,
            );
            item.set_action_and_target_value(
                Some("calendars.unhide"),
                Some(&(account.id, calendar.id.as_str()).to_variant()),
            );
            section.append_item(&item);
        }
        let title = account.title();
        let heading = (hiding.len() > 1).then_some(title.as_str());
        menu.append_section(heading, &section);
    }
    let count = hidden_count(accounts);
    let content = gtk::Box::builder().spacing(6).build();
    content.append(
        &gtk::Label::builder()
            .label(gettext("Hidden Calendars"))
            .css_classes(["calendar-name"])
            .build(),
    );
    content.append(
        &gtk::Label::builder()
            .label(count.to_string())
            .css_classes(["hidden-count"])
            .build(),
    );
    let button = gtk::MenuButton::builder()
        .child(&content)
        .menu_model(&menu)
        .css_classes(["flat", "hidden-calendars"])
        .halign(gtk::Align::Start)
        .margin_top(12)
        .build();
    crate::ui::name(
        &button,
        &fill_plural(
            "{count} hidden calendar",
            "{count} hidden calendars",
            count,
            &[("count", &count.to_string())],
        ),
    );
    crate::ui::name_menu_items_of(&button);
    button
}

fn dim_line(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(["dim-label", "caption"])
        .xalign(0.0)
        .wrap(true)
        .build()
}

/// Whether a scrolled list still has content below what shows, with a
/// pixel of slack so a list that just fits gets no fade.
fn more_below(value: f64, page: f64, upper: f64) -> bool {
    value + page < upper - 1.0
}

#[cfg(test)]
mod fade_tests {
    use super::more_below;

    #[test]
    fn the_fade_shows_only_while_the_list_runs_past_its_foot() {
        assert!(more_below(0.0, 400.0, 520.0), "the list is cut");
        assert!(!more_below(120.0, 400.0, 520.0), "scrolled to the end");
        assert!(!more_below(0.0, 400.0, 400.5), "a list that just fits");
        assert!(!more_below(0.0, 400.0, 300.0), "a short list");
    }
}

#[cfg(test)]
mod class_tests {
    use super::*;

    #[test]
    fn the_classes_carry_each_state() {
        let look = DayLook {
            today: true,
            selected: true,
            in_view: true,
            band_start: true,
            ..DayLook::default()
        };
        assert_eq!(day_classes(look), vec!["flat", "today", "selected"]);
        assert_eq!(
            band_classes(look),
            vec!["mini-day", "in-view", "band-start"]
        );
    }
}
