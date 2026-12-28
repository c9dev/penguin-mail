use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use chrono::Local;
use gtk::gdk;
use gtk::subclass::prelude::*;
use gtk::{glib, pango};
use mailrs_domain::{FlagColor, Protection, ThreadSummary};

use super::security_marks::{self, protection_word};
use mailrs_client::listing::places::{NAMED, Place};
pub use mailrs_client::listing::row::person;
use mailrs_client::listing::row::{
    display_name, held_lines, one_line, preview_lines, spoken, with_places, with_protection,
};

use mailrs_client::booking_words;
use mailrs_client::format::{PALETTE, account_color_index, relative_date};
use mailrs_domain::translate::{fill, gettext};

/// Whether rows draw the mark and the facts of a booking, which the
/// "Show Booking Cards" preference turns off.
static SHOW_BOOKINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn show_booking_marks(on: bool) {
    SHOW_BOOKINGS.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn booking_of(thread: &ThreadSummary) -> Option<&mailrs_domain::booking::Brief> {
    thread
        .booking
        .as_deref()
        .filter(|_| SHOW_BOOKINGS.load(std::sync::atomic::Ordering::Relaxed))
}

/// One folder as a row draws it: its icon and its name.
pub struct PlaceMark {
    pub root: gtk::Box,
    pub icon: gtk::Image,
    pub name: gtk::Label,
}

impl PlaceMark {
    fn set(&self, icon: &str, name: &str, tooltip: &str) {
        self.icon.set_icon_name(Some(icon));
        // Plain text: a folder's name can hold "&" and "<".
        self.name.set_text(name);
        self.root.set_tooltip_text(Some(tooltip));
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ThreadRow {
        pub avatar: OnceCell<adw::Avatar>,
        pub account: OnceCell<gtk::Box>,
        pub vip: OnceCell<gtk::Image>,
        /// The sender's name, and after it the address (ruling R4), so a
        /// look-alike display name does not hide the real address.
        pub from: OnceCell<gtk::Label>,
        /// The sender's room: the name alone in a compact row.
        pub sender: OnceCell<gtk::Overlay>,
        /// The row's text column, and its sender line, which a compact
        /// row stretches into the whole row.
        pub content: OnceCell<gtk::Box>,
        pub top: OnceCell<gtk::Box>,
        pub middle: OnceCell<gtk::Box>,
        /// One line per message: the subject and the preview share a
        /// line with the sender and the date.
        pub compact: Cell<bool>,
        /// The list's width, which a compact row takes its sender's room from.
        pub list_width: Cell<i32>,
        /// The name alone, shown in place of `from` while the row is too
        /// narrow for `floor`.
        pub from_name: OnceCell<gtk::Label>,
        /// `from` cut after the address's "@" (`address_floor_markup`),
        /// or `None` when it carries no address.
        pub floor: RefCell<Option<String>>,
        pub clip: OnceCell<gtk::Image>,
        pub mute: OnceCell<gtk::Image>,
        pub star: OnceCell<gtk::Image>,
        pub date: OnceCell<gtk::Label>,
        pub subject: OnceCell<gtk::Label>,
        pub count: OnceCell<gtk::Label>,
        pub snippet: OnceCell<gtk::Label>,
        /// "On the server", in place of the date on a Send Later row the
        /// server holds.
        pub held: OnceCell<gtk::Box>,
        /// The held row's second line, under the hour it goes.
        pub note: OnceCell<gtk::Label>,
        /// The line under the preview that names the folders the mail is
        /// in, in a list that mixes them: two, then how many more.
        pub places: OnceCell<gtk::Box>,
        pub marks: OnceCell<[super::PlaceMark; super::NAMED]>,
        pub more: OnceCell<gtk::Label>,
        /// A compact row's one folder, before the time.
        pub chip: OnceCell<super::PlaceMark>,
        /// The flag and the date, which fade out under the row's buttons.
        pub dated: OnceCell<gtk::Box>,
        /// What the last bind was told the folders are.
        pub filed: RefCell<Vec<super::Place>>,
        /// The calendar mark beside the subject, on while an open message
        /// of the thread carried a live invitation.
        pub invite: OnceCell<gtk::Image>,
        /// The task mark beside the subject, on while the conversation
        /// has a task still open.
        pub task: OnceCell<gtk::Image>,
        /// The lock or seal beside the calendar mark, for a thread whose
        /// message arrived encrypted or signed. Shown only while the
        /// Show Security Marks setting is on.
        pub secure: OnceCell<gtk::Image>,
        /// The shield after it: what the sender checks add up to.
        pub auth: OnceCell<gtk::Image>,
        /// Whether the setting was on at the last bind, so the words a
        /// screen reader says change with the mark.
        pub secure_on: std::cell::Cell<bool>,
        /// The mark of a booking beside the subject: a bed, a plane, a
        /// parcel. It takes the invitation mark's place.
        pub booking: OnceCell<gtk::Image>,
        /// The booking's key facts, the first line of the preview.
        pub facts: OnceCell<gtk::Label>,
        /// Opens the row's menu: at a point for a click, over the whole
        /// row for a key.
        pub menu: RefCell<Option<super::OpenMenu>>,
        /// The list item that holds the row, so the list can ask which
        /// position the focused row shows.
        pub item: glib::WeakRef<gtk::ListItem>,
        /// The end of the sender's line: the flag and the date, with the
        /// buttons over them.
        pub end: OnceCell<gtk::Overlay>,
        /// Fades the one into the other, once a pointer came by.
        pub fade: OnceCell<adw::TimedAnimation>,
        /// Move to Trash and Flag, which show while the pointer is over
        /// the row (`show_buttons`).
        pub trash_button: OnceCell<gtk::Button>,
        pub flag_button: OnceCell<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ThreadRow {
        const NAME: &'static str = "MailrsThreadRow";
        type Type = super::ThreadRow;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for ThreadRow {
        fn constructed(&self) {
            self.parent_constructed();
            let row = self.obj();
            row.set_orientation(gtk::Orientation::Horizontal);
            // The dot, the avatar and the text sit at exact offsets from
            // the mockup (22, 52, 80 px), each carried on its own CSS
            // margin, so the row sets no spacing of its own.
            row.set_spacing(0);
            row.add_css_class("thread-row");
            // A box says nothing out loud whatever name it is given, so
            // the row takes the role its place in the list calls for.
            row.set_accessible_role(gtk::AccessibleRole::ListItem);

            let dot = gtk::Box::builder()
                .valign(gtk::Align::Start)
                .css_classes(["unread-dot"])
                .build();
            let avatar = adw::Avatar::builder()
                .size(34)
                .show_initials(true)
                .valign(gtk::Align::Start)
                .visible(false)
                .css_classes(["thread-avatar"])
                .build();
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .css_classes(["thread-text"])
                .build();

            let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let account = gtk::Box::builder()
                .valign(gtk::Align::Center)
                .css_classes(["account-dot"])
                .visible(false)
                .build();
            let vip = marker("starred-symbolic");
            vip.add_css_class("vip");
            vip.set_tooltip_text(Some(&gettext("VIP")));
            // The name and the address share one label that takes the row's
            // spare width; see `sender_markup`. While the row cannot show
            // the address up to its "@", the name alone takes the label's
            // place, laid over it.
            let from = text_label("from");
            let from_name = text_label("from");
            let sender = gtk::Overlay::builder().child(&from).hexpand(true).build();
            sender.add_overlay(&from_name);
            let weak = row.downgrade();
            sender.connect_get_child_position(move |overlay, _| {
                let row = weak.upgrade()?;
                let imp = row.imp();
                let (full, short) = (imp.from.get()?, imp.from_name.get()?);
                // A compact row has no room for the address, which its
                // tooltip carries.
                let fits = !imp.compact.get()
                    && imp.floor.borrow().as_deref().is_none_or(|floor| {
                        let layout = full.create_pango_layout(None);
                        layout.set_markup(floor);
                        layout.pixel_size().0 <= overlay.width()
                    });
                full.set_child_visible(fits);
                short.set_child_visible(!fits);
                Some(gdk::Rectangle::new(0, 0, overlay.width(), overlay.height()))
            });
            let clip = marker("mail-attachment-symbolic");
            let mute = marker("audio-volume-muted-symbolic");
            mute.set_tooltip_text(Some(&gettext("Muted")));
            let star = marker("penguin-mail-flag-symbolic");
            star.add_css_class("starred");
            let date = text_label("date");
            date.set_ellipsize(pango::EllipsizeMode::None);
            // The chip says what the date would: the row's own lines give
            // the hour, and the chip who sends it.
            let held = gtk::Box::builder()
                .spacing(4)
                .valign(gtk::Align::Center)
                .visible(false)
                .css_classes(["held-chip"])
                .build();
            held.append(
                &gtk::Image::builder()
                    .icon_name("penguin-mail-cloud-symbolic")
                    .pixel_size(14)
                    .build(),
            );
            held.append(&gtk::Label::new(Some(&gettext("On the server"))));
            let when = gtk::Box::builder()
                .spacing(6)
                .halign(gtk::Align::End)
                .build();
            let chip = place_mark();
            chip.root.add_css_class("compact-place");
            chip.root.set_visible(false);
            let dated = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            dated.append(&star);
            dated.append(&date);
            when.append(&chip.root);
            when.append(&dated);
            let trash_button = row_button("user-trash-symbolic", &gettext("Move to Trash"));
            trash_button.add_css_class("trash");
            let flag_button = row_button("penguin-mail-flag-outline-symbolic", &gettext("Flag"));
            let buttons = gtk::Box::builder()
                .spacing(2)
                .halign(gtk::Align::End)
                .valign(gtk::Align::Center)
                .css_classes(["row-buttons"])
                .visible(false)
                .build();
            buttons.append(&trash_button);
            buttons.append(&flag_button);
            // Never narrower than the buttons (style.css), so nothing in the
            // row moves when they take the date's place.
            let end = gtk::Overlay::builder()
                .child(&when)
                .css_classes(["row-end"])
                .build();
            end.add_overlay(&buttons);
            for widget in [
                account.upcast_ref::<gtk::Widget>(),
                vip.upcast_ref(),
                sender.upcast_ref(),
                clip.upcast_ref(),
                mute.upcast_ref(),
                end.upcast_ref(),
                held.upcast_ref(),
            ] {
                top.append(widget);
            }

            let middle = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let subject = text_label("subject");
            subject.set_hexpand(true);
            let invite = marker("x-office-calendar-symbolic");
            invite.add_css_class("invite");
            invite.set_tooltip_text(Some(&gettext("Invitation")));
            let task = marker("penguin-mail-task-symbolic");
            task.add_css_class("task");
            task.set_tooltip_text(Some(&gettext("Has a task")));
            task.set_visible(false);
            let secure = marker("penguin-mail-lock-symbolic");
            secure.add_css_class("secure");
            secure.set_visible(false);
            let auth = marker("penguin-mail-shield-symbolic");
            auth.add_css_class("auth");
            auth.set_visible(false);
            let booking = marker("penguin-mail-plane-symbolic");
            booking.add_css_class("booking");
            booking.set_visible(false);
            let count = gtk::Label::builder()
                .css_classes(["count"])
                .valign(gtk::Align::Center)
                .build();
            middle.append(&subject);
            middle.append(&task);
            middle.append(&invite);
            middle.append(&secure);
            middle.append(&auth);
            middle.append(&booking);
            middle.append(&count);

            let snippet = text_label("snippet");
            snippet.set_wrap(true);
            snippet.set_wrap_mode(pango::WrapMode::WordChar);
            snippet.set_lines(2);
            snippet.set_yalign(0.0);
            let facts = text_label("facts");
            facts.set_visible(false);
            let note = text_label("snippet");
            note.add_css_class("held-note");
            note.set_wrap(true);
            note.set_wrap_mode(pango::WrapMode::WordChar);
            note.set_lines(2);
            note.set_visible(false);

            let places = gtk::Box::builder()
                .spacing(12)
                .visible(false)
                .css_classes(["places"])
                .build();
            let marks: [super::PlaceMark; super::NAMED] = std::array::from_fn(|_| place_mark());
            for mark in &marks {
                places.append(&mark.root);
            }
            let more = gtk::Label::new(None);
            places.append(&more);

            content.append(&top);
            content.append(&middle);
            content.append(&facts);
            content.append(&snippet);
            content.append(&note);
            content.append(&places);
            row.append(&dot);
            row.append(&avatar);
            row.append(&content);

            let _ = self.sender.set(sender);
            let _ = self.content.set(content);
            let _ = self.top.set(top);
            let _ = self.middle.set(middle);
            let _ = self.avatar.set(avatar);
            let _ = self.account.set(account);
            let _ = self.vip.set(vip);
            let _ = self.from.set(from);
            let _ = self.from_name.set(from_name);
            let _ = self.clip.set(clip);
            let _ = self.mute.set(mute);
            let _ = self.star.set(star);
            let _ = self.date.set(date);
            let _ = self.subject.set(subject);
            let _ = self.invite.set(invite);
            let _ = self.task.set(task);
            let _ = self.secure.set(secure);
            let _ = self.auth.set(auth);
            let _ = self.booking.set(booking);
            let _ = self.facts.set(facts);
            let _ = self.count.set(count);
            let _ = self.snippet.set(snippet);
            let _ = self.held.set(held);
            let _ = self.note.set(note);
            let _ = self.places.set(places);
            let _ = self.marks.set(marks);
            let _ = self.more.set(more);
            let _ = self.chip.set(chip);
            let _ = self.dated.set(dated);
            let _ = self.end.set(end);
            let _ = self.trash_button.set(trash_button);
            let _ = self.flag_button.set(flag_button);
        }
    }

    impl WidgetImpl for ThreadRow {}
    impl BoxImpl for ThreadRow {}

    fn text_label(class: &str) -> gtk::Label {
        gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .width_chars(1)
            .css_classes([class])
            .build()
    }

    fn place_mark() -> super::PlaceMark {
        let root = gtk::Box::builder().spacing(5).build();
        let icon = gtk::Image::builder().pixel_size(14).build();
        let name = text_label("place");
        root.append(&icon);
        root.append(&name);
        super::PlaceMark { root, icon, name }
    }

    /// A small flat button that shows with the pointer. It takes no
    /// focus, so the list stays one Tab stop; the keys and the row's menu
    /// do the same things.
    fn row_button(icon: &str, said: &str) -> gtk::Button {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(said)
            .focusable(false)
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "row-button"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(said)]);
        button
    }

    fn marker(icon: &str) -> gtk::Image {
        gtk::Image::builder()
            .icon_name(icon)
            .pixel_size(14)
            .css_classes(["marker"])
            .valign(gtk::Align::Center)
            .build()
    }
}

glib::wrapper! {
    pub struct ThreadRow(ObjectSubclass<imp::ThreadRow>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for ThreadRow {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// The CSS class of each flag colour, so binding a row builds no strings.
const FLAG_CLASSES: [&str; 7] = [
    "flag-red",
    "flag-orange",
    "flag-yellow",
    "flag-green",
    "flag-blue",
    "flag-purple",
    "flag-gray",
];

/// The CSS class of each account colour, one per entry of [`PALETTE`].
const ACCOUNT_CLASSES: [&str; 9] = [
    "account-0",
    "account-1",
    "account-2",
    "account-3",
    "account-4",
    "account-5",
    "account-6",
    "account-7",
    "account-8",
];

const _: () = assert!(ACCOUNT_CLASSES.len() == PALETTE.len());
const _: () = assert!(FLAG_CLASSES.len() == FlagColor::ALL.len());

/// The CSS class of each avatar hue, one per entry of [`PALETTE`], which
/// the stylesheet paints in that entry's colour.
const HUE_CLASSES: [&str; 9] = [
    "avatar-hue-0",
    "avatar-hue-1",
    "avatar-hue-2",
    "avatar-hue-3",
    "avatar-hue-4",
    "avatar-hue-5",
    "avatar-hue-6",
    "avatar-hue-7",
    "avatar-hue-8",
];
const _: () = assert!(HUE_CLASSES.len() == PALETTE.len());

/// Paints `avatar` in the hue the conversation gives the same person
/// ([`mailrs_client::format::avatar_hue`]).
pub fn set_avatar_hue(avatar: &adw::Avatar, name: &str, address: &str) {
    let hue = mailrs_client::format::avatar_hue(name, address);
    for (index, class) in HUE_CLASSES.iter().enumerate() {
        match index == hue {
            true => avatar.add_css_class(class),
            false => avatar.remove_css_class(class),
        }
    }
}

fn flag_class(color: FlagColor) -> &'static str {
    FLAG_CLASSES[FlagColor::ALL.iter().position(|c| *c == color).unwrap_or(0)]
}

/// `described` with the booking's kind and facts ahead of it.
fn with_booking(thread: &ThreadSummary, described: String) -> String {
    match booking_of(thread) {
        Some(brief) => format!(
            "{}, {described}",
            booking_words::spoken_lead(brief, Local::now().date_naive())
        ),
        None => described,
    }
}

/// What opens a row's menu, at the point a click landed on, or over the
/// whole row for `None`.
pub type OpenMenu = Rc<dyn Fn(Option<(f64, f64)>)>;

/// How long the date takes to fade into the buttons, and back.
const FADE_MS: u32 = 160;

pub use mailrs_client::press::row_buttons::{RowButton, RowButtons};

/// What a row shows where a face goes: nothing while contacts are off,
/// the contact's photo, or their initials.
pub enum Avatar<'a> {
    Hidden,
    Photo(&'a gdk::Texture),
    Initials,
}

impl ThreadRow {
    /// Gives the row its menu, which the list opens from the keyboard.
    pub fn set_menu(&self, open: OpenMenu) {
        self.imp().menu.replace(Some(open));
    }

    /// Remembers the list item that holds the row.
    pub fn set_item(&self, item: &gtk::ListItem) {
        self.imp().item.set(Some(item));
    }

    /// The list item that holds the row.
    pub fn item(&self) -> Option<gtk::ListItem> {
        self.imp().item.upgrade()
    }

    /// The position in the list the row shows, or `None` while it shows
    /// nothing.
    pub fn position(&self) -> Option<u32> {
        let position = self.imp().item.upgrade()?.position();
        (position != gtk::INVALID_LIST_POSITION).then_some(position)
    }

    /// The row's Move to Trash and Flag buttons, which the list wires to
    /// the row they sit on.
    pub fn buttons(&self) -> (gtk::Button, gtk::Button) {
        let imp = self.imp();
        (
            imp.trash_button.get().expect("trash button exists").clone(),
            imp.flag_button.get().expect("flag button exists").clone(),
        )
    }

    /// Shows the buttons `offered` in the date's place, or the date when
    /// there are none. With `fade` one fades into the other, from wherever
    /// an earlier fade had got to.
    pub fn show_buttons(&self, offered: RowButtons, fade: bool) {
        let RowButtons { trash, flag } = offered;
        let on = trash || flag;
        let Some(buttons) = self.row_buttons() else {
            return;
        };
        if on {
            let (trash_button, flag_button) = self.buttons();
            trash_button.set_visible(trash);
            flag_button.set_visible(flag);
        }
        // On their way out they take no more clicks.
        buttons.set_can_target(on);
        let to = f64::from(on);
        let animation = self.imp().fade.get();
        // Every move of the pointer comes through here; a fade on its way
        // runs on.
        if animation.map_or(0.0, |a| a.value_to()) == to {
            return;
        }
        let animation = animation.cloned().unwrap_or_else(|| self.new_fade());
        let from = match buttons.is_visible() {
            true => buttons.opacity(),
            false => 0.0,
        };
        animation.set_value_from(from);
        animation.set_value_to(to);
        if on {
            buttons.set_opacity(from);
            buttons.set_visible(true);
        }
        animation.reset();
        animation.play();
        if !fade {
            animation.skip();
        }
    }

    /// The box the two buttons sit in.
    fn row_buttons(&self) -> Option<gtk::Widget> {
        self.imp().trash_button.get()?.parent()
    }

    fn new_fade(&self) -> adw::TimedAnimation {
        let weak = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |shown| {
            let Some(row) = weak.upgrade() else { return };
            let when = row.imp().dated.get();
            if let (Some(when), Some(buttons)) = (when, row.row_buttons()) {
                when.set_opacity(1.0 - shown);
                buttons.set_opacity(shown);
                // Gone, they are nothing a screen reader could find.
                buttons.set_visible(shown > 0.0 || buttons.can_target());
            }
        });
        let fade = adw::TimedAnimation::builder()
            .widget(self)
            .duration(FADE_MS)
            .easing(adw::Easing::EaseOutCubic)
            .target(&target)
            .build();
        self.imp().fade.get_or_init(|| fade).clone()
    }

    /// Opens the row's menu over the row, and says whether it has one.
    pub fn open_menu(&self) -> bool {
        let open = self.imp().menu.borrow().clone();
        open.map(|open| open(None)).is_some()
    }

    pub fn set_appearance(
        &self,
        thread: &ThreadSummary,
        lines: mailrs_client::settings::PreviewLines,
        density: mailrs_client::settings::ListDensity,
        bold: bool,
        bold_senders: bool,
    ) {
        let compact = density == mailrs_client::settings::ListDensity::Compact;
        self.set_compact(compact);
        if bold_senders {
            self.add_css_class("bold-senders");
        } else {
            self.remove_css_class("bold-senders");
        }
        if bold {
            self.remove_css_class("normal-unread");
        } else {
            self.add_css_class("normal-unread");
        }
        let snippet = self.imp().snippet.get().expect("snippet exists");
        let filed = !self.imp().filed.borrow().is_empty();
        // Queued rows use this space for send times and failures, not previews.
        let count = if thread.scheduled || mailrs_sync::mailbox::outbox_id(&thread.id).is_some() {
            2
        } else {
            lines.count()
        };
        // The booking's facts take one of the preview's lines, as the
        // mockup draws, and show even when the preview is off.
        // The line naming a folder takes one too, under the preview; a
        // compact row names it before the time instead.
        let count = preview_lines(count, booking_of(thread).is_some(), !compact && filed);
        snippet.set_lines(count.max(1));
        let previewed = !compact && count > 0 && !thread.snippet.trim().is_empty();
        snippet.set_visible(previewed);
        let places = self.imp().places.get().expect("places exist");
        places.set_visible(!compact && filed);
        // Closes the column's spacing, so the line stands where the
        // preview's next line would.
        match previewed {
            true => places.add_css_class("joined"),
            false => places.remove_css_class("joined"),
        }
        let imp = self.imp();
        let sender = imp.sender.get().expect("sender exists");
        if compact {
            self.fit_sender();
        }
        // After the sender has its width, which the folder's room is left of.
        self.fit_place();
        sender.set_tooltip_text(
            (compact && !thread.from_email.is_empty()).then_some(&*thread.from_email),
        );
        if compact {
            let preview = match thread.held {
                true => held_lines(&thread.snippet).0.to_owned(),
                false => one_line(&thread.snippet),
            };
            let subject = imp.subject.get().expect("subject exists");
            let shown = match thread.subject.trim().is_empty() {
                true => gettext("(no subject)"),
                false => thread.subject.clone(),
            };
            subject.set_markup(&compact_markup(
                &shown,
                if count > 0 { &preview } else { "" },
            ));
            imp.note.get().expect("note exists").set_visible(false);
            imp.avatar.get().expect("avatar exists").set_visible(false);
        }
        if count == 0 {
            self.set_spoken(&with_places(
                with_booking(
                    thread,
                    with_protection(
                        spoken(
                            thread.unread,
                            thread.invitation,
                            &thread.from,
                            &thread.subject,
                            "",
                        ),
                        thread,
                        self.imp().secure_on.get(),
                    ),
                ),
                &self.imp().filed.borrow(),
            ));
        }
    }

    /// Tells a compact row how wide its list is, so every row of the list
    /// gives its sender the same room.
    pub fn set_list_width(&self, width: i32) {
        if self.imp().list_width.replace(width) != width && self.imp().compact.get() {
            self.fit_sender();
            self.fit_place();
        }
    }

    /// Shows a compact row's folder in the room the sender, the marks and
    /// the date leave: its name, its icon alone, or nothing where the
    /// subject would be squeezed out.
    fn fit_place(&self) {
        let imp = self.imp();
        let chip = imp.chip.get().expect("folder mark exists");
        if !imp.compact.get() || imp.filed.borrow().is_empty() {
            return chip.root.set_visible(false);
        }
        let metrics = chip.name.pango_context().metrics(None, None);
        let wide = metrics
            .approximate_char_width()
            .max(metrics.approximate_digit_width());
        let char_width = (wide / pango::SCALE).max(6);
        let list = imp.list_width.get();
        if list == 0 {
            chip.name.set_max_width_chars(-1);
            chip.name.set_visible(true);
            return chip.root.set_visible(true);
        }
        let marks = [
            imp.account.get().map(|w| w.upcast_ref::<gtk::Widget>()),
            imp.vip.get().map(|w| w.upcast_ref()),
            imp.clip.get().map(|w| w.upcast_ref()),
            imp.mute.get().map(|w| w.upcast_ref()),
            imp.dated.get().map(|w| w.upcast_ref()),
            imp.task.get().map(|w| w.upcast_ref()),
            imp.invite.get().map(|w| w.upcast_ref()),
            imp.secure.get().map(|w| w.upcast_ref()),
            imp.auth.get().map(|w| w.upcast_ref()),
            imp.booking.get().map(|w| w.upcast_ref()),
            imp.count.get().map(|w| w.upcast_ref()),
        ];
        let taken: i32 = marks
            .into_iter()
            .flatten()
            .filter(|w| w.get_visible())
            .map(|w| w.measure(gtk::Orientation::Horizontal, -1).1 + 6)
            .sum();
        let sender = imp.sender.get().expect("sender exists").width_request();
        let room = place_room(list, COMPACT_CHROME + sender + taken);
        // The name whole or five letters of it, and otherwise the icon
        // alone: "In…" says less than the Inbox's own icon.
        let letters = (room - PLACE_ICON) / char_width;
        let whole = chip.name.text().chars().count() as i32;
        chip.name.set_max_width_chars(letters);
        chip.name.set_visible(letters >= whole.min(5));
        chip.root.set_visible(room >= PLACE_ICON);
    }

    /// A third of what is left of the row once its fixed parts are gone,
    /// no more than [`COMPACT_SENDER`] characters and no fewer than
    /// [`COMPACT_SENDER_LEAST`], so the subject gets the rest.
    fn fit_sender(&self) {
        let imp = self.imp();
        let sender = imp.sender.get().expect("sender exists");
        let metrics = sender.pango_context().metrics(None, None);
        let digit = (metrics.approximate_digit_width() / pango::SCALE).max(6);
        sender.set_width_request(sender_room(imp.list_width.get(), digit));
    }

    /// Moves the subject line up beside the sender, or back under it. The
    /// widgets are the same ones either way, so a row keeps its marks,
    /// its states and its spoken name.
    fn set_compact(&self, compact: bool) {
        let imp = self.imp();
        if imp.compact.replace(compact) == compact {
            return;
        }
        let from = imp.from.get().expect("sender exists");
        let (content, top, middle, sender) = (
            imp.content.get().expect("content exists"),
            imp.top.get().expect("top exists"),
            imp.middle.get().expect("middle exists"),
            imp.sender.get().expect("sender exists"),
        );
        match compact {
            true => {
                content.remove(middle);
                top.insert_child_after(middle, Some(sender));
                sender.set_hexpand(false);
                // The label with the address would ask for its whole width,
                // so it steps aside; `set_appearance` sizes what is left.
                from.set_visible(false);
                self.add_css_class("compact");
            }
            false => {
                top.remove(middle);
                content.insert_child_after(middle, Some(top));
                sender.set_hexpand(true);
                from.set_visible(true);
                sender.set_width_request(-1);
                self.remove_css_class("compact");
            }
        }
        // The sender line chooses between name and address on the next layout.
        sender.queue_allocate();
    }

    /// Shows the task mark for a conversation that has a task open.
    pub fn set_task(&self, open: bool) {
        self.imp()
            .task
            .get()
            .expect("task mark exists")
            .set_visible(open);
    }

    pub fn bind(
        &self,
        thread: &ThreadSummary,
        show_account: bool,
        vip: bool,
        avatar: Avatar,
        show_protection: bool,
        places: &[Place],
    ) {
        self.set_places(places);
        let imp = self.imp();
        imp.secure_on.set(show_protection);
        let face = imp.avatar.get().expect("avatar exists");
        match avatar {
            Avatar::Hidden => face.set_visible(false),
            Avatar::Photo(photo) => {
                face.set_visible(true);
                face.set_text(Some(display_name(thread)));
                face.set_custom_image(Some(photo));
            }
            Avatar::Initials => {
                face.set_visible(true);
                face.set_text(Some(display_name(thread)));
                face.set_custom_image(gdk::Paintable::NONE);
            }
        }
        let (name, email) = person(thread);
        set_avatar_hue(face, name, email);
        imp.vip.get().expect("vip star exists").set_visible(vip);
        let get = |cell: &OnceCell<gtk::Label>| {
            cell.get()
                .expect("row children exist after construction")
                .clone()
        };
        if thread.unread {
            self.add_css_class("unread");
        } else {
            self.remove_css_class("unread");
        }
        let name: Cow<str> = if thread.from.is_empty() {
            gettext("Unknown sender").into()
        } else {
            thread.from.as_str().into()
        };
        // The address beside the name is the shown person's, not the sender's.
        let email = person(thread).1;
        get(&imp.from).set_markup(&sender_markup(&name, email));
        get(&imp.from_name).set_text(&name);
        imp.floor.replace(address_floor_markup(&name, email));
        let date = get(&imp.date);
        // A Send Later row's preview says when it goes.
        imp.end
            .get()
            .expect("end of the line exists")
            .set_visible(!thread.scheduled);
        imp.held
            .get()
            .expect("held chip exists")
            .set_visible(thread.held);
        date.set_label(&relative_date(thread.last_message_at, Local::now()));
        if thread.unread {
            date.add_css_class("unread");
        } else {
            date.remove_css_class("unread");
        }
        get(&imp.subject).set_use_markup(false);
        match thread.subject.trim().is_empty() {
            true => get(&imp.subject).set_label(&gettext("(no subject)")),
            false => get(&imp.subject).set_label(&thread.subject),
        }
        let count = get(&imp.count);
        count.set_visible(thread.message_count > 1);
        count.set_label(&thread.message_count.to_string());
        match thread.scheduled {
            true => self.add_css_class("scheduled"),
            false => self.remove_css_class("scheduled"),
        }
        let note = get(&imp.note);
        match thread.held {
            true => {
                let (when, server) = held_lines(&thread.snippet);
                get(&imp.snippet).set_label(when);
                note.set_label(server.unwrap_or_default());
                note.set_visible(server.is_some());
            }
            false => {
                get(&imp.snippet).set_label(&one_line(&thread.snippet));
                note.set_visible(false);
            }
        }
        let flag = imp.star.get().expect("flag exists");
        flag.set_visible(thread.starred);
        let wanted = flag_class(thread.flag_color.unwrap_or(FlagColor::Red));
        if !flag.has_css_class(wanted) {
            for class in FLAG_CLASSES {
                flag.remove_css_class(class);
            }
            flag.add_css_class(wanted);
        }
        let button = self.buttons().1;
        let said = match thread.starred {
            true => gettext("Unflag"),
            false => gettext("Flag"),
        };
        button.set_icon_name(match thread.starred {
            true => "penguin-mail-flag-symbolic",
            false => "penguin-mail-flag-outline-symbolic",
        });
        button.set_tooltip_text(Some(&said));
        button.update_property(&[gtk::accessible::Property::Label(&said)]);
        for class in FLAG_CLASSES {
            button.remove_css_class(class);
        }
        if thread.starred {
            button.add_css_class(wanted);
        }
        imp.clip
            .get()
            .expect("clip exists")
            .set_visible(thread.has_attachments);
        imp.mute
            .get()
            .expect("mute mark exists")
            .set_visible(thread.muted);
        let brief = booking_of(thread);
        imp.invite
            .get()
            .expect("invitation mark exists")
            .set_visible(thread.invitation && brief.is_none());
        let secure = imp.secure.get().expect("security mark exists");
        let word = protection_word(thread.protection).filter(|_| show_protection);
        secure.set_visible(word.is_some());
        secure.set_tooltip_text(word.as_deref());
        secure.set_icon_name(Some(match thread.protection {
            Some(Protection::Signed | Protection::SmimeSigned | Protection::SmimeOpaque) => {
                "application-certificate-symbolic"
            }
            _ => "penguin-mail-lock-symbolic",
        }));
        let shield = imp.auth.get().expect("shield exists");
        let level = security_marks::level(thread).filter(|_| show_protection);
        shield.set_visible(level.is_some());
        for class in ["auth-full", "auth-partial", "auth-warning"] {
            shield.remove_css_class(class);
        }
        if let Some(level) = level {
            let (icon, class) = security_marks::shield(level);
            let details = security_marks::details(thread);
            shield.set_icon_name(Some(icon));
            shield.add_css_class(class);
            shield.set_tooltip_text(details.as_deref());
            shield.update_property(&[gtk::accessible::Property::Label(
                &details.unwrap_or_default().replace('\n', ", "),
            )]);
        }
        let mark = imp.booking.get().expect("booking mark exists");
        mark.set_visible(brief.is_some());
        let facts = get(&imp.facts);
        facts.set_visible(brief.is_some() && !thread.held);
        if let Some(brief) = brief {
            mark.set_icon_name(Some(booking_words::icon(brief.tag)));
            mark.set_tooltip_text(Some(&booking_words::kind_name(brief.tag)));
            facts.set_label(&booking_words::fact_line(brief, Local::now().date_naive()));
        }
        let account = imp.account.get().expect("account dot exists");
        account.set_visible(show_account);
        let wanted =
            ACCOUNT_CLASSES[account_color_index(thread.account_id) % ACCOUNT_CLASSES.len()];
        if !account.has_css_class(wanted) {
            for class in ACCOUNT_CLASSES {
                account.remove_css_class(class);
            }
            account.add_css_class(wanted);
        }
        let snippet = match thread.held {
            true => fill(
                &gettext("On the server, {lines}"),
                &[("lines", &one_line(&thread.snippet))],
            ),
            false => thread.snippet.clone(),
        };
        let described = with_booking(
            thread,
            with_protection(
                spoken(
                    thread.unread,
                    thread.invitation,
                    &thread.from,
                    &thread.subject,
                    &snippet,
                ),
                thread,
                show_protection,
            ),
        );
        self.set_spoken(&with_places(described, places));
    }

    /// Writes the folders into the row, or clears what the last row left.
    fn set_places(&self, places: &[Place]) {
        let imp = self.imp();
        imp.filed.replace(places.to_vec());
        let marks = imp.marks.get().expect("folder marks exist");
        for (at, mark) in marks.iter().enumerate() {
            let place = places.get(at);
            mark.root.set_visible(place.is_some());
            match place {
                Some(place) => mark.set(place.icon, &place.name, &place.path),
                None => mark.set("", "", ""),
            }
        }
        let rest = places.get(NAMED..).unwrap_or_default();
        let paths = |places: &[Place]| {
            let paths: Vec<&str> = places.iter().map(|p| p.path.as_str()).collect();
            paths.join("\n")
        };
        let more = imp.more.get().expect("count of more exists");
        more.set_visible(!rest.is_empty());
        more.set_text(&format!("+{}", rest.len()));
        more.set_tooltip_text(Some(&paths(rest)));
        let chip = imp.chip.get().expect("folder mark exists");
        match places.first() {
            Some(first) => chip.set(first.icon, &first.leaf, &paths(places)),
            None => chip.set("", "", ""),
        }
        // `set_appearance` decides which of the two shows.
        chip.root.set_visible(false);
        imp.places.get().expect("places exist").set_visible(false);
    }

    fn set_spoken(&self, described: &str) {
        self.update_property(&[gtk::accessible::Property::Label(described)]);
        // The keyboard focus sits on the list item GTK wraps the row in,
        // so that item carries the same words for a screen reader to say.
        if let Some(item) = self.imp().item.upgrade() {
            item.set_accessible_label(described);
        }
    }
}

/// The sender's name and, dimmed after it, the address (ruling R4), as
/// one line of Pango markup. One label ellipsizes at its end, so the
/// address gives way first and the name only once the address is gone.
/// Two labels in a box would shrink both at once.
fn sender_markup(name: &str, address: &str) -> String {
    let name_part = glib::markup_escape_text(name);
    if address.is_empty() || address == name {
        return name_part.to_string();
    }
    format!(
        "{name_part}\u{2002}<span weight=\"normal\" alpha=\"64%\" size=\"89%\">{}</span>",
        glib::markup_escape_text(address)
    )
}

/// The most room a compact row gives its sender, in characters.
const COMPACT_SENDER: i32 = 16;
/// The least, in characters.
const COMPACT_SENDER_LEAST: i32 = 7;
/// What a compact row spends on its dot, marks and date, in pixels.
const COMPACT_FIXED: i32 = 110;

/// What a compact row spends around its line: the list's padding, its own
/// margins and padding, the unread dot, the text's margin, and the gaps
/// either side of the subject.
const COMPACT_CHROME: i32 = 68;
/// The least a compact row leaves its subject before the folder goes.
const SUBJECT_LEAST: i32 = 80;
/// A folder's icon, the gap after it, and the room either side of the pair.
const PLACE_ICON: i32 = 14 + 5 + 2 * 2 + 6;

/// The most a compact row gives its folder, in a list `list_width` wide
/// with `taken` pixels of it spoken for: a third, or what is left beside
/// the least of a subject.
fn place_room(list_width: i32, taken: i32) -> i32 {
    (list_width / 3).min(list_width - taken - SUBJECT_LEAST)
}

/// The width in pixels of a compact row's sender in a list `list_width`
/// wide, given a digit's width. An unknown width (0) gets the most.
fn sender_room(list_width: i32, digit: i32) -> i32 {
    let (least, most) = (digit * COMPACT_SENDER_LEAST, digit * COMPACT_SENDER);
    match list_width {
        0 => most,
        width => ((width - COMPACT_FIXED) / 3).clamp(least, most),
    }
}

/// A compact row's subject and, dimmed after it, the start of the message.
fn compact_markup(subject: &str, preview: &str) -> String {
    let subject = glib::markup_escape_text(subject);
    if preview.is_empty() {
        return subject.to_string();
    }
    format!(
        "{subject}\u{2002}<span weight=\"normal\" alpha=\"70%\">{}</span>",
        glib::markup_escape_text(preview)
    )
}

/// The sender's line cut after the address's "@": the least of the
/// address worth showing, since a few letters of it cannot tell a real
/// sender from a look-alike. A row narrower than this shows the name
/// alone. `None` when the line carries no address.
fn address_floor_markup(name: &str, address: &str) -> Option<String> {
    if address.is_empty() || address == name {
        return None;
    }
    let local = address.split_once('@').map_or(address, |(local, _)| local);
    Some(sender_markup(name, &format!("{local}@")))
}

#[cfg(test)]
pub(crate) fn check_appearance() {
    use mailrs_client::settings::{ListDensity, PreviewLines};
    let row = ThreadRow::default();
    let item = glib::Object::new::<gtk::ListItem>();
    item.set_child(Some(&row));
    row.set_item(&item);
    let mut thread = ThreadSummary {
        unread: true,
        snippet: "A preview that wraps onto another line when there is room.".into(),
        ..Default::default()
    };
    for lines in [
        PreviewLines::Two,
        PreviewLines::None,
        PreviewLines::One,
        PreviewLines::None,
    ] {
        row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
        row.set_appearance(&thread, lines, ListDensity::Comfortable, false, false);
        assert!(row.has_css_class("unread"));
        assert!(row.has_css_class("normal-unread"));
        let snippet = row.imp().snippet.get().unwrap();
        assert_eq!(snippet.is_visible(), lines != PreviewLines::None);
        assert_eq!(snippet.lines(), lines.count().max(1));
        assert_eq!(
            item.accessible_label(),
            spoken(
                thread.unread,
                thread.invitation,
                &thread.from,
                &thread.subject,
                if lines == PreviewLines::None {
                    ""
                } else {
                    &thread.snippet
                },
            )
        );
    }
    // A booking row: its mark replaces the invitation's, its facts head the
    // preview and take one of the preview's lines.
    let booked = ThreadSummary {
        invitation: true,
        booking: Some(Box::new(mailrs_domain::booking::Brief {
            tag: mailrs_domain::booking::Tag::Stay,
            cancelled: false,
            gist: mailrs_domain::booking::Gist::Stay {
                from: mailrs_domain::booking::Day(20_000),
                to: Some(mailrs_domain::booking::Day(20_003)),
            },
        })),
        snippet: "Your reference is K7QX2M.".into(),
        ..Default::default()
    };
    row.bind(&booked, false, false, Avatar::Hidden, false, &[]);
    row.set_appearance(
        &booked,
        PreviewLines::Two,
        ListDensity::Comfortable,
        false,
        false,
    );
    let imp = row.imp();
    assert!(imp.booking.get().unwrap().is_visible());
    assert!(!imp.invite.get().unwrap().is_visible());
    assert!(imp.facts.get().unwrap().is_visible());
    assert!(imp.facts.get().unwrap().label().contains("3 nights"));
    assert_eq!(imp.snippet.get().unwrap().lines(), 1);
    row.set_appearance(
        &booked,
        PreviewLines::One,
        ListDensity::Comfortable,
        false,
        false,
    );
    assert!(!imp.snippet.get().unwrap().is_visible());
    assert!(imp.facts.get().unwrap().is_visible());
    assert!(
        item.accessible_label().starts_with("Stay, "),
        "the row says its kind first"
    );
    row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
    assert!(!imp.booking.get().unwrap().is_visible());
    assert!(!imp.facts.get().unwrap().is_visible());
    // The shield sums the sender checks: off with the setting, off while
    // nothing is known, and a new class and icon when the level changes.
    use mailrs_domain::security::{Dkim, Security};
    thread.security = Some(Security {
        dkim: Some(Dkim::Other),
        spf: Some(true),
        ..Security::default()
    });
    let shield = imp.auth.get().unwrap();
    row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
    assert!(!shield.is_visible());
    row.bind(&thread, false, false, Avatar::Hidden, true, &[]);
    assert!(shield.is_visible() && shield.has_css_class("auth-partial"));
    assert!(
        shield
            .tooltip_text()
            .is_some_and(|t| t.contains("DKIM: Passed, signed by another domain\nSPF: Passed"))
    );
    thread.security = Some(Security {
        dmarc: Some(false),
        ..Security::default()
    });
    row.bind(&thread, false, false, Avatar::Hidden, true, &[]);
    assert!(shield.has_css_class("auth-warning") && !shield.has_css_class("auth-partial"));
    thread.security = None;
    row.bind(&thread, false, false, Avatar::Hidden, true, &[]);
    assert!(!shield.is_visible());
    for unread in [false, true] {
        thread.unread = unread;
        for bold_unread in [false, true] {
            for bold_senders in [true, false] {
                row.bind(&thread, false, false, Avatar::Initials, false, &[]);
                row.set_appearance(
                    &thread,
                    PreviewLines::Two,
                    ListDensity::Comfortable,
                    bold_unread,
                    bold_senders,
                );
                assert_eq!(row.has_css_class("bold-senders"), bold_senders);
                assert_eq!(row.has_css_class("normal-unread"), !bold_unread);
                assert_eq!(row.has_css_class("unread"), unread);
                assert!(row.imp().avatar.get().unwrap().is_visible());
                row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
                assert!(!row.imp().avatar.get().unwrap().is_visible());
            }
        }
    }
    thread.snippet.clear();
    row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
    row.set_appearance(
        &thread,
        PreviewLines::Two,
        ListDensity::Comfortable,
        true,
        false,
    );
    assert!(!row.imp().snippet.get().unwrap().is_visible());
    assert!(!row.has_css_class("normal-unread"));
    thread.scheduled = true;
    thread.snippet = "Sends tomorrow".into();
    row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
    row.set_appearance(
        &thread,
        PreviewLines::None,
        ListDensity::Comfortable,
        false,
        false,
    );
    assert!(row.imp().snippet.get().unwrap().is_visible());
    assert!(item.accessible_label().contains(&thread.snippet));
    thread.scheduled = false;
    thread.id = mailrs_sync::mailbox::outbox_row(1);
    thread.snippet = "Sending failed, retrying later".into();
    row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
    row.set_appearance(
        &thread,
        PreviewLines::None,
        ListDensity::Comfortable,
        false,
        false,
    );
    assert!(row.imp().snippet.get().unwrap().is_visible());
    assert!(item.accessible_label().contains(&thread.snippet));

    // Compact: the subject line joins the sender's line, the preview follows
    // the subject, the address moves to a tooltip, and the spoken name stays.
    let thread = ThreadSummary {
        unread: true,
        from: "Ada".into(),
        from_email: "ada@example.com".into(),
        subject: "Plans & dates".into(),
        snippet: "See you\nthen".into(),
        invitation: true,
        starred: true,
        ..Default::default()
    };
    row.bind(&thread, false, false, Avatar::Initials, false, &[]);
    let said = spoken(true, true, "Ada", "Plans & dates", "See you\nthen");
    row.set_appearance(
        &thread,
        PreviewLines::Two,
        ListDensity::Comfortable,
        true,
        false,
    );
    let comfortable_said = item.accessible_label();
    row.set_appearance(
        &thread,
        PreviewLines::Two,
        ListDensity::Compact,
        true,
        false,
    );
    let imp = row.imp();
    assert!(row.has_css_class("compact"));
    assert_eq!(
        imp.middle.get().unwrap().parent(),
        imp.top.get().map(|t| t.clone().upcast())
    );
    assert!(!imp.snippet.get().unwrap().is_visible());
    assert!(!imp.avatar.get().unwrap().is_visible());
    assert!(imp.invite.get().unwrap().is_visible());
    assert!(imp.star.get().unwrap().is_visible());
    assert_eq!(
        imp.sender.get().unwrap().tooltip_text().as_deref(),
        Some("ada@example.com")
    );
    assert_eq!(
        imp.subject.get().unwrap().text(),
        "Plans & dates\u{2002}See you then"
    );
    assert_eq!(item.accessible_label(), comfortable_said);
    assert_eq!(comfortable_said.as_str(), said);
    row.set_appearance(
        &thread,
        PreviewLines::None,
        ListDensity::Compact,
        true,
        false,
    );
    assert_eq!(imp.subject.get().unwrap().text(), "Plans & dates");
    row.set_appearance(
        &thread,
        PreviewLines::Two,
        ListDensity::Comfortable,
        true,
        false,
    );
    assert!(!row.has_css_class("compact"));
    assert_eq!(
        imp.middle.get().unwrap().parent(),
        imp.content.get().map(|c| c.clone().upcast())
    );
    assert!(imp.snippet.get().unwrap().is_visible());
    assert!(imp.sender.get().unwrap().tooltip_text().is_none());

    // The folder line: a row is recycled, so each bind writes or clears it,
    // and a name is plain text however it reads.
    let place = |name: &str| {
        let listed = [mailrs_domain::Label {
            role: None,
            account_id: 0,
            id: "L".into(),
            name: name.to_string(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        }];
        let filed = ThreadSummary {
            mailboxes: Box::from(["L".to_string()]),
            ..Default::default()
        };
        mailrs_client::listing::places::Folders::new([(0, listed.as_slice(), false)]).of(&filed)
    };
    let odd = place("R&D <new>");
    let (line, marks) = (imp.places.get().unwrap(), imp.marks.get().unwrap());
    let comfortable = |places: &[mailrs_client::listing::places::Place]| {
        row.bind(&thread, false, false, Avatar::Hidden, false, places);
        row.set_appearance(
            &thread,
            PreviewLines::Two,
            ListDensity::Comfortable,
            true,
            false,
        );
    };
    comfortable(&odd);
    assert!(line.get_visible() && marks[0].root.get_visible());
    assert!(!marks[1].root.get_visible() && !imp.more.get().unwrap().get_visible());
    assert_eq!(marks[0].name.text(), "R&D <new>");
    assert_eq!(marks[0].root.tooltip_text().as_deref(), Some("R&D <new>"));
    assert_eq!(imp.snippet.get().unwrap().lines(), 1);
    assert!(item.accessible_label().ends_with(", in R&D <new>"));
    row.set_appearance(
        &thread,
        PreviewLines::None,
        ListDensity::Comfortable,
        true,
        false,
    );
    assert!(line.get_visible());
    assert!(item.accessible_label().ends_with(", in R&D <new>"));
    let chip = imp.chip.get().unwrap();
    row.set_appearance(
        &thread,
        PreviewLines::Two,
        ListDensity::Compact,
        true,
        false,
    );
    assert!(!line.get_visible() && chip.root.get_visible());
    assert_eq!(chip.name.text(), "R&D <new>");
    row.set_list_width(150);
    assert!(!chip.root.get_visible(), "no room beside the subject");
    let icon_alone = (150..600).find(|width| {
        row.set_list_width(*width);
        chip.root.get_visible()
    });
    assert!(icon_alone.is_some() && !chip.name.get_visible());
    row.set_list_width(600);
    assert!(chip.name.get_visible());
    // Turning compact gives the folder what a later change of width would:
    // the sender has its width by then.
    row.set_list_width(354);
    for density in [ListDensity::Comfortable, ListDensity::Compact] {
        row.set_appearance(&thread, PreviewLines::Two, density, true, false);
    }
    let first = chip.name.max_width_chars();
    row.set_list_width(0);
    row.set_list_width(354);
    assert_eq!(chip.name.max_width_chars(), first);
    row.set_list_width(0);
    comfortable(&[]);
    assert!(!line.get_visible() && !chip.root.get_visible());
    assert_eq!(imp.snippet.get().unwrap().lines(), 2);
    assert!(!item.accessible_label().contains("R&D"));

    // The buttons under the pointer: none until asked for, never a Tab
    // stop, in the date's place, and the flag says what it will do.
    let (trash, flag) = row.buttons();
    let (end, buttons) = (imp.end.get().unwrap(), row.row_buttons().unwrap());
    assert!(end.child().is_some());
    let when = imp.dated.get().unwrap();
    assert!(!buttons.is_visible());
    assert!(!trash.is_focusable() && !flag.is_focusable());
    let only_flag = RowButtons {
        trash: false,
        flag: true,
    };
    row.show_buttons(only_flag, false);
    assert!(flag.is_visible() && !trash.is_visible());
    assert_eq!((when.opacity(), buttons.opacity()), (0.0, 1.0));
    assert!(buttons.can_target());
    row.show_buttons(RowButtons::default(), false);
    assert_eq!((when.opacity(), buttons.is_visible()), (1.0, false));
    let mut thread = thread;
    for (starred, said) in [(true, "Unflag"), (false, "Flag")] {
        thread.starred = starred;
        row.bind(&thread, false, false, Avatar::Hidden, false, &[]);
        assert_eq!(flag.tooltip_text().as_deref(), Some(said));
        assert_eq!(flag.has_css_class("flag-red"), starred);
    }
}

#[cfg(test)]
mod tests {
    use super::{address_floor_markup, place_room, sender_markup, sender_room};

    #[test]
    fn a_compact_folder_takes_a_third_at_most_and_leaves_the_subject_room() {
        assert_eq!(place_room(600, 200), 200);
        // Narrow: what is left beside the least of a subject.
        assert_eq!(place_room(360, 230), 50);
        assert!(place_room(360, 320) < 0);
    }

    #[test]
    fn a_compact_sender_takes_a_third_of_the_row_within_its_limits() {
        // 8 px digits: 7 characters is 56 px and 16 is 128 px.
        assert_eq!(sender_room(0, 8), 128);
        assert_eq!(sender_room(392, 8), 94);
        assert_eq!(sender_room(1100, 8), 128);
        assert_eq!(sender_room(200, 8), 56);
    }

    #[test]
    fn the_address_follows_the_name_in_one_line() {
        assert_eq!(
            sender_markup("Kemi Adeyemi", "k@uni.example"),
            "Kemi Adeyemi\u{2002}<span weight=\"normal\" alpha=\"64%\" size=\"89%\">k@uni.example</span>"
        );
    }

    #[test]
    fn the_least_of_an_address_worth_showing_is_its_local_part_and_the_at() {
        // Four letters of "priya@fernwood.example" cannot tell a real
        // sender from a look-alike, so the row measures the name with
        // "priya@" after it and drops the address below that.
        assert_eq!(
            address_floor_markup("Priya Raman", "priya@fernwood.example").as_deref(),
            Some(
                "Priya Raman\u{2002}<span weight=\"normal\" alpha=\"64%\" size=\"89%\">priya@</span>"
            )
        );
    }

    #[test]
    fn a_row_without_an_address_has_no_floor() {
        assert_eq!(address_floor_markup("k@uni.example", "k@uni.example"), None);
        assert_eq!(address_floor_markup("Kemi", ""), None);
    }

    #[test]
    fn a_name_that_is_the_address_shows_once() {
        assert_eq!(
            sender_markup("k@uni.example", "k@uni.example"),
            "k@uni.example"
        );
        assert_eq!(sender_markup("Kemi", ""), "Kemi");
    }

    #[test]
    fn the_sender_line_escapes_markup() {
        assert_eq!(sender_markup("A & <B>", ""), "A &amp; &lt;B&gt;");
    }
}
