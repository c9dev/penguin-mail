//! Every keyboard shortcut in one table: the keys, the action each one
//! activates, the windows it works in, and the line the Keyboard Shortcuts
//! dialog shows for it. The main window's controllers, a separate
//! conversation window's, and the dialog all read [`SHORTCUTS`], so a key
//! cannot work without the dialog listing it.
//!
//! The actions a conversation's keys and menus reach live here too, in
//! [`VIEW_ACTIONS`]. The main window installs them for its own
//! conversation and a separate window for the conversation it shows, so
//! the two windows run the same code for the same name.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::Category;
use mailrs_domain::translate::{fill, gettext};

pub(crate) mod edit;

use super::MainWindow;
use crate::ui::conversation::{Action, ConversationView};
use crate::ui::{PRIMARY, SPARE_CONTROL};
use mailrs_client::compose::ReplyKind;
use mailrs_client::offered::Filing;
use mailrs_client::settings::Space;

pub(super) use mailrs_client::shortcuts::{
    Argument, Key, Place, Section, keys, lines, lines_for, strip,
};
#[cfg(test)]
pub(super) use mailrs_client::shortcuts::{GMAIL_SHORTCUTS, MENU_KEYS, SHORTCUTS, Shortcut};

/// What a key hands the action it activates, as GLib carries it.
pub(super) trait ArgumentVariant {
    fn variant(self) -> glib::Variant;
}

impl ArgumentVariant for Argument {
    fn variant(self) -> glib::Variant {
        match self {
            Argument::Number(number) => number.to_variant(),
            Argument::Text(text) => text.to_variant(),
        }
    }
}

/// Matching a GDK press against a table key.
pub(super) trait Pressed {
    /// Whether a press of `pressed` with `modifiers` is this letter key.
    ///
    /// A letter names the character it types, so `numbersign` is `#` on
    /// any layout and `<Shift>m` is `M`, and Shift alone does not turn `j`
    /// into `J`'s shortcut. Keys that type no character, such as Delete,
    /// match on the key and ignore Shift. `<Primary>`, Command on macOS and
    /// Control elsewhere, names the one modifier a letter may carry, and
    /// then no other: Ctrl+Shift+A is not Ctrl+A.
    fn pressed(&self, pressed: gdk::Key, modifiers: gdk::ModifierType) -> bool;

    fn pressed_as(&self, trigger: &str, pressed: gdk::Key, modifiers: gdk::ModifierType) -> bool;
}

impl Pressed for Key {
    fn pressed(&self, pressed: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        self.pressed_as(&self.trigger_now(), pressed, modifiers)
    }

    fn pressed_as(&self, trigger: &str, pressed: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        let (primary, name) = strip(trigger, "<Primary>");
        let (shift, name) = strip(name, "<Shift>");
        let Some(wanted) = gdk::Key::from_name(name) else {
            return false;
        };
        if modifiers
            .intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK | SPARE_CONTROL)
        {
            return false;
        }
        if primary {
            return modifiers.contains(PRIMARY)
                && !modifiers.contains(gdk::ModifierType::SHIFT_MASK)
                && pressed == wanted;
        }
        if modifiers.contains(PRIMARY) {
            return false;
        }
        match wanted.to_unicode().filter(|c| !c.is_control()) {
            Some(typed) if shift => pressed.to_unicode() == Some(typed.to_ascii_uppercase()),
            Some(typed) => pressed.to_unicode() == Some(typed),
            None => pressed == wanted,
        }
    }
}

/// What a letter press does to a pending two-key sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// The press finished a sequence: run this key's action.
    Fire(&'static Key),
    /// The press started one; wait for the next key.
    Wait,
    /// Nothing to do with a sequence: handle the press as a letter.
    Pass,
}

/// How long a sequence waits for its second key.
pub(super) const SEQUENCE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Moves a two-key sequence along. `pending` is when the first key came,
/// and the answer's second part is what to remember for the next press.
/// Only Gmail's preset has sequences, and none starts while `typing`, the
/// same give-way as every letter key.
///
/// shortcut: a sequence is two keys with nothing between, not a general
/// chord engine; a third key, or a key that is not the second, drops it.
pub(super) fn sequence_step(
    preset: mailrs_client::settings::ShortcutPreset,
    pending: Option<std::time::Instant>,
    now: std::time::Instant,
    pressed: gdk::Key,
    modifiers: gdk::ModifierType,
    typing: bool,
) -> (Step, Option<std::time::Instant>) {
    if typing {
        return (Step::Pass, None);
    }
    let sequences = || {
        lines_for(preset)
            .flat_map(|line| line.keys)
            .filter(|k| k.place == Place::Sequence)
    };
    let halves = |k: &Key| -> (&'static str, &'static str) {
        k.trigger.split_once('+').unwrap_or((k.trigger, ""))
    };
    if pending.is_some_and(|at| now.duration_since(at) <= SEQUENCE_TIMEOUT)
        && let Some(done) = sequences().find(|k| k.pressed_as(halves(k).1, pressed, modifiers))
    {
        return (Step::Fire(done), None);
    }
    match sequences().any(|k| k.pressed_as(halves(k).0, pressed, modifiers)) {
        true => (Step::Wait, Some(now)),
        false => (Step::Pass, None),
    }
}

/// The letter key a press in the main window stands for, if any.
pub(super) fn letter_for(pressed: gdk::Key, modifiers: gdk::ModifierType) -> Option<&'static Key> {
    keys().find(|key| key.letter && key.pressed(pressed, modifiers))
}

/// [`letter_for`] under `map`, whatever the windows answer to now.
#[cfg(test)]
fn letter_in(
    map: &edit::Keymap,
    pressed: gdk::Key,
    modifiers: gdk::ModifierType,
) -> Option<&'static Key> {
    lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| key.letter && key.pressed_as(&map.trigger(key), pressed, modifiers))
}

/// What a key on the calendar page asks the calendar to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalendarKey {
    Today,
    Day,
    Week,
    Month,
    Agenda,
    Previous,
    Next,
    Search,
    Delete,
    NewEvent,
    GoToDate,
    Undo,
    Refresh,
}

/// The calendar's own key a press stands for, if any. Enter is listed in
/// the dialog but answers nothing here: a focused event block is a
/// button, and GTK activates it on Enter.
pub(super) fn calendar_key(pressed: gdk::Key, modifiers: gdk::ModifierType) -> Option<CalendarKey> {
    let key = keys().find(|k| k.place == Place::Calendar && k.pressed(pressed, modifiers))?;
    Some(match key.trigger {
        "t" => CalendarKey::Today,
        "d" => CalendarKey::Day,
        "w" => CalendarKey::Week,
        "m" => CalendarKey::Month,
        "a" => CalendarKey::Agenda,
        "Left" => CalendarKey::Previous,
        "Right" => CalendarKey::Next,
        "<Primary>f" => CalendarKey::Search,
        "Delete" | "KP_Delete" => CalendarKey::Delete,
        "n" => CalendarKey::NewEvent,
        "g" => CalendarKey::GoToDate,
        "<Primary>z" => CalendarKey::Undo,
        "F5" | "<Primary>r" => CalendarKey::Refresh,
        _ => return None,
    })
}

/// What a main window action does while one space shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    /// Runs as it always does.
    Run,
    /// Goes to the calendar instead: Ctrl+F and the search keys search
    /// the calendar while it shows.
    Calendar,
    /// Goes to the contacts page: its search and New Message answer the
    /// search keys and C while it shows.
    Contacts,
    /// Does nothing, since it would act on a conversation the calendar
    /// hides.
    Skip,
}

/// The main window's actions that act on the conversation or the list,
/// beyond [`VIEW_ACTIONS`]. While the calendar shows, neither is on
/// screen, so these give way rather than touch mail nobody can see.
const MAIL_ONLY: &[&str] = &[
    "mute",
    "label",
    "move-to",
    "tag",
    "undo",
    "remind-custom",
    "remind-at",
    "toggle-vip",
    "open-window",
    "select-all",
    "next-conversation",
    "previous-conversation",
    "clear-selection",
    "open-focused",
    "select-focused",
    "back-to-list",
    "go-to",
    "flag-color",
    // The text size is the message's, which the calendar hides.
    "zoom-in",
    "zoom-out",
    "zoom-reset",
    // F5 is the calendar's own Refresh there; the calendar page's own
    // key handling answers it, so the mail check stays quiet rather
    // than also popping its "Checking for mail" toast.
    "check",
];

/// Where a main window action goes while `space` shows. The chords are
/// global, so without this Ctrl+R would answer a conversation the
/// calendar hides.
pub(super) fn route(space: Space, name: &str) -> Route {
    match space {
        Space::Mail => Route::Run,
        Space::Calendar if matches!(name, "customize-toolbar" | "customize-mailboxes") => {
            Route::Run
        }
        Space::Calendar if matches!(name, "find" | "search") => Route::Calendar,
        Space::Calendar
            if MAIL_ONLY.contains(&name) || VIEW_ACTIONS.iter().any(|(n, _)| *n == name) =>
        {
            Route::Skip
        }
        Space::Calendar => Route::Run,
        Space::Contacts if matches!(name, "customize-toolbar" | "customize-mailboxes") => {
            Route::Run
        }
        Space::Contacts if matches!(name, "find" | "search") => Route::Contacts,
        Space::Contacts
            if MAIL_ONLY.contains(&name) || VIEW_ACTIONS.iter().any(|(n, _)| *n == name) =>
        {
            Route::Skip
        }
        Space::Contacts => Route::Run,
    }
}

thread_local! {
    /// The chord controllers of the windows that are open, which a change
    /// of keys fills again.
    static CHORDS: RefCell<Vec<(Place, glib::WeakRef<gtk::ShortcutController>)>> =
        const { RefCell::new(Vec::new()) };
}

fn fill_chords(controller: &gtk::ShortcutController, window: Place) {
    for key in keys().filter(|k| !k.letter && k.place.reaches(window)) {
        let shortcut = gtk::Shortcut::new(
            crate::ui::primary_trigger(&key.trigger_now()),
            Some(gtk::NamedAction::new(key.action)),
        );
        if let Some(argument) = key.argument {
            shortcut.set_arguments(Some(&argument.variant()));
        }
        controller.add_shortcut(shortcut);
    }
}

/// A controller holding every chord that works in `window`.
fn chords(window: Place) -> gtk::ShortcutController {
    let controller = gtk::ShortcutController::new();
    fill_chords(&controller, window);
    CHORDS.with_borrow_mut(|open| {
        open.retain(|(_, weak)| weak.upgrade().is_some());
        open.push((window, controller.downgrade()));
    });
    controller
}

/// Puts the keys in `settings` into effect, in every window that is open.
pub(crate) fn apply(settings: &mailrs_client::settings::Settings) {
    edit::apply(settings);
    let open: Vec<_> = CHORDS.with_borrow(|open| {
        open.iter()
            .filter_map(|(place, weak)| Some((*place, weak.upgrade()?)))
            .collect()
    });
    for (window, controller) in open {
        let old: Vec<gtk::Shortcut> = (0..controller.n_items())
            .filter_map(|i| controller.item(i).and_downcast())
            .collect();
        for shortcut in old {
            controller.remove_shortcut(&shortcut);
        }
        fill_chords(&controller, window);
    }
}

/// The chords of the main window. They work wherever its focus is.
pub(super) fn main_chords() -> gtk::ShortcutController {
    let controller = chords(Place::Main);
    controller.set_scope(gtk::ShortcutScope::Global);
    controller
}

/// The chords of a conversation in a window of its own.
pub(super) fn conversation_chords() -> gtk::ShortcutController {
    chords(Place::Conversation)
}

/// Shows the Keyboard Shortcuts dialog over `parent`, one section per
/// heading, with the label key's line worded for how the accounts file
/// mail.
#[cfg(feature = "adwaita-1-8")]
pub(super) fn show(filing: Filing, parent: &impl IsA<gtk::Widget>) {
    let dialog = adw::ShortcutsDialog::new();
    for section in Section::ALL {
        let group = adw::ShortcutsSection::new(Some(&section.title()));
        for shortcut in lines().filter(|s| s.section == section) {
            group.add(adw::ShortcutsItem::new(
                &shortcut.line(filing),
                &crate::ui::primary_accelerator(&shortcut.accelerators()),
            ));
        }
        dialog.add(group);
    }
    dialog.present(Some(parent));
}

/// The same dialog on libadwaita 1.7, which has no shortcuts dialog of
/// its own: GTK's shortcuts window, deprecated in GTK 4.18 in favor of
/// the libadwaita one but still shipped.
#[cfg(not(feature = "adwaita-1-8"))]
#[allow(deprecated)]
pub(super) fn show(filing: Filing, parent: &impl IsA<gtk::Window>) {
    let window = gtk::ShortcutsWindow::builder()
        .transient_for(parent)
        .modal(true)
        .title(gettext("Keyboard Shortcuts"))
        .build();
    let page = gtk::ShortcutsSection::builder()
        .section_name("shortcuts")
        .build();
    for section in Section::ALL {
        let group = gtk::ShortcutsGroup::builder()
            .title(section.title())
            .build();
        for shortcut in lines().filter(|s| s.section == section) {
            group.add_shortcut(
                &gtk::ShortcutsShortcut::builder()
                    .title(shortcut.line(filing))
                    .accelerator(crate::ui::primary_accelerator(&shortcut.accelerators()))
                    .build(),
            );
        }
        page.add_group(&group);
    }
    window.add_section(&page);
    window.present();
}

/// An action that runs on the main window alone.
pub(super) type WindowRun = fn(&Rc<MainWindow>);

/// An action that runs on one conversation view, in whichever window it is.
pub(super) type ViewRun = fn(&Rc<MainWindow>, &Rc<ConversationView>);

/// The main window's own actions without an argument, by name.
pub(super) static MAIN_ACTIONS: &[(&str, WindowRun)] = &[
    ("compose", |win| win.compose_new()),
    ("search", |win| win.list.open_search()),
    ("show-mail", |win| win.show_space(Space::Mail)),
    ("show-calendar", |win| win.show_space(Space::Calendar)),
    ("show-contacts", |win| win.show_space(Space::Contacts)),
    ("hide-my-email", |win| win.show_hide_my_email(None)),
    ("check", |win| {
        win.core.poke_all();
        win.listing.reload();
        win.toast(&gettext("Checking for mail"));
    }),
    // The menu's Refresh under the calendar section; disabled outside
    // it, alongside "show-declined-events" (`install_spaces`).
    ("refresh-calendar", |win| win.calendar.refresh_now()),
    ("add-account", |win| win.add_account()),
    ("shortcuts", |win| win.show_shortcuts()),
    ("mute", |win| win.toggle_mute()),
    ("label", |win| {
        if crate::ui::safe_popover::may_present(&win.conversation.label_button) {
            win.conversation.label_button.popup();
        }
    }),
    // Gmail's V: the picker puts the label on and takes the mail out of
    // where it is.
    ("move-to", |win| {
        if crate::ui::safe_popover::may_present(&win.conversation.label_button) {
            win.moving_pick.set(true);
            win.conversation.label_button.popup();
        }
    }),
    ("tag", |win| {
        if crate::ui::safe_popover::may_present(&win.conversation.tag_button) {
            win.conversation.tag_button.popup();
        }
    }),
    ("undo", |win| win.undo()),
    ("assistant", |win| win.toggle_assistant()),
    ("remind-custom", |win| win.remind_custom()),
    ("toggle-vip", |win| win.toggle_vip()),
    ("open-window", |win| win.open_current_in_window()),
    ("select-all", |win| win.list.select_all()),
    ("zoom-in", |win| win.change_text_size(1)),
    ("zoom-out", |win| win.change_text_size(-1)),
    ("zoom-reset", |win| win.change_text_size(0)),
    ("next-conversation", |win| win.list.step(1)),
    ("previous-conversation", |win| win.list.step(-1)),
    ("clear-selection", |win| win.clear_selection()),
    ("open-focused", |win| win.open_focused()),
    ("select-focused", |win| win.list.toggle_focused()),
    ("back-to-list", |win| win.nav.set_show_content(false)),
    ("about", |win| win.show_about()),
    ("donate", |win| {
        gtk::UriLauncher::new(crate::ui::about::DONATE_URL).launch(
            Some(&win.window),
            gio::Cancellable::NONE,
            |_| {},
        );
    }),
    ("contacts", |win| win.show_contacts()),
    ("preferences", |win| win.show_preferences()),
    ("quit", |win| {
        if let Some(app) = win.app.upgrade() {
            app.quit();
        }
    }),
    ("toggle-mailboxes", |win| {
        win.split.set_show_sidebar(!win.split.shows_sidebar())
    }),
];

/// What a conversation's keys and menus reach, in the main window and in a
/// window of its own alike.
pub(super) static VIEW_ACTIONS: &[(&str, ViewRun)] = &[
    ("customize-toolbar", |win, view| {
        if let Some(app) = win.app.upgrade() {
            crate::ui::toolbar::customize::present(&app, &view.page);
        }
    }),
    ("customize-mailboxes", |win, _| win.customize_mailboxes()),
    ("reply", |win, view| win.reply(view, ReplyKind::Reply)),
    ("reply-all", |win, view| {
        win.reply(view, ReplyKind::ReplyAll)
    }),
    ("forward", |win, view| win.reply(view, ReplyKind::Forward)),
    ("archive", |win, view| win.act(view, Action::Archive)),
    ("trash", |win, view| win.act(view, Action::Trash)),
    ("junk", |win, view| win.act(view, Action::Junk)),
    ("toggle-star", |win, view| win.act(view, Action::ToggleStar)),
    ("toggle-read", |win, view| win.act(view, Action::ToggleRead)),
    ("mark-read", |win, view| win.act(view, Action::MarkRead)),
    ("mark-unread", |win, view| win.act(view, Action::MarkUnread)),
    ("find", |win, view| win.find(view)),
    ("print", |_, view| view.print()),
    ("view-source", |win, view| win.view_source(view)),
    ("export", |win, view| win.export(view)),
    ("create-rule", |win, view| win.rule_from_selection(view)),
    ("unsubscribe", |win, view| win.unsubscribe(Rc::clone(view))),
    ("block-sender", |win, view| {
        win.block_sender(Rc::clone(view))
    }),
    ("always-load-images", |win, view| {
        win.always_load_images(view)
    }),
];

/// What one message's menu reaches. Each takes the id of the message the
/// item was opened on, so the change lands on that message alone.
pub(super) type MessageRun = fn(&Rc<MainWindow>, &Rc<ConversationView>, &str);

/// The menu a right click inside a message opens. These have no keys of
/// their own: the menu names the message, and a key would not.
pub(super) static MESSAGE_ACTIONS: &[(&str, MessageRun)] = &[
    ("message-create-rule", |win, view, id| {
        win.rule_from_message(view, id)
    }),
    ("message-reply", |win, view, id| {
        win.reply_to(view, ReplyKind::Reply, Some(id))
    }),
    ("message-reply-all", |win, view, id| {
        win.reply_to(view, ReplyKind::ReplyAll, Some(id))
    }),
    ("message-forward", |win, view, id| {
        win.reply_to(view, ReplyKind::Forward, Some(id))
    }),
    ("message-archive", |win, view, id| {
        win.organize_message(view, &Action::Archive, id)
    }),
    ("message-trash", |win, view, id| {
        win.organize_message(view, &Action::Trash, id)
    }),
    ("message-toggle-read", |win, view, id| {
        win.organize_message(view, &Action::ToggleRead, id)
    }),
    ("message-flag", |win, view, id| {
        win.organize_message(view, &Action::ToggleStar, id)
    }),
    ("message-label", |win, view, id| win.label_message(view, id)),
    ("message-tag", |win, view, id| win.tag_message(view, id)),
    ("message-export", |win, view, id| {
        win.export_message(view, id)
    }),
    ("message-copy-address", |win, view, id| {
        win.copy_sender_address(view, id)
    }),
    // The link menu's items take the text itself, not a message id.
    ("link-copy", |win, view, link| {
        win.copy_link_text(view, link, &gettext("Link copied"))
    }),
    ("link-copy-clean", |win, view, link| {
        win.copy_link_text(view, link, &gettext("Link copied without trackers"))
    }),
    ("link-copy-address", |win, view, address| {
        win.copy_link_text(
            view,
            address,
            &fill(&gettext("Copied {address}"), &[("address", address)]),
        )
    }),
];

impl MainWindow {
    /// Adds [`VIEW_ACTIONS`] to `group`, each running on `view`, and the
    /// menu's Move Sender To entries, which name a category.
    pub(super) fn install_view_actions(
        self: &Rc<Self>,
        group: &gio::SimpleActionGroup,
        view: &Rc<ConversationView>,
    ) {
        self.install_actions_named(group, view, None);
        let flag_color = gio::SimpleAction::new(
            "message-flag-color",
            Some(&glib::VariantType::new("(ss)").expect("valid type")),
        );
        let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
        flag_color.connect_activate(move |_, parameter| {
            let (Some(win), Some(view), Some((color, id))) = (
                win.upgrade(),
                target.upgrade(),
                parameter.and_then(|p| p.get::<(String, String)>()),
            ) else {
                return;
            };
            win.flag_message(&view, &id, color.parse().ok());
        });
        group.add_action(&flag_color);
        let categorize = gio::SimpleAction::new("categorize-sender", Some(glib::VariantTy::STRING));
        let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
        categorize.connect_activate(move |_, parameter| {
            let category = parameter
                .and_then(|p| p.get::<String>())
                .and_then(|k| Category::from_key(&k));
            if let (Some(win), Some(view), Some(category)) =
                (win.upgrade(), target.upgrade(), category)
            {
                win.categorize_sender_from(view, category);
            }
        });
        group.add_action(&categorize);
    }

    /// Adds those of [`VIEW_ACTIONS`] and [`MESSAGE_ACTIONS`] named in
    /// `keep` to `group`, each running on `view`, or all of them for
    /// `None`. A loose message's window keeps the ones that read or
    /// answer the message and leaves the mailbox ones out.
    pub(super) fn install_actions_named(
        self: &Rc<Self>,
        group: &gio::SimpleActionGroup,
        view: &Rc<ConversationView>,
        keep: Option<&[&str]>,
    ) {
        let kept = |name: &str| keep.is_none_or(|keep| keep.contains(&name));
        for (name, run) in VIEW_ACTIONS.iter().filter(|(name, _)| kept(name)) {
            let action = gio::SimpleAction::new(name, None);
            let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
            action.connect_activate(move |_, _| {
                let (Some(win), Some(view)) = (win.upgrade(), target.upgrade()) else {
                    return;
                };
                // A separate window shows its conversation whatever the
                // main window shows.
                let own = Rc::ptr_eq(&view, &win.conversation);
                match own.then(|| route(win.space(), name)) {
                    None | Some(Route::Run) => run(&win, &view),
                    Some(Route::Calendar) => win.calendar.focus_search(),
                    Some(Route::Contacts) => win.contacts_page_key(name),
                    Some(Route::Skip) => {}
                }
            });
            group.add_action(&action);
        }
        for (name, run) in MESSAGE_ACTIONS.iter().filter(|(name, _)| kept(name)) {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
            action.connect_activate(move |_, parameter| {
                let (Some(win), Some(view), Some(id)) = (
                    win.upgrade(),
                    target.upgrade(),
                    parameter.and_then(|p| p.get::<String>()),
                ) else {
                    return;
                };
                run(&win, &view, &id);
            });
            group.add_action(&action);
        }
    }

    /// Adds [`MAIN_ACTIONS`] to the main window.
    pub(super) fn install_main_actions(self: &Rc<Self>) {
        for (name, run) in MAIN_ACTIONS {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                let Some(win) = weak.upgrade() else { return };
                match route(win.space(), name) {
                    Route::Run => run(&win),
                    Route::Calendar => win.calendar.focus_search(),
                    Route::Contacts => win.contacts_page_key(name),
                    Route::Skip => {}
                }
            });
            self.actions.add_action(&action);
        }
        // Tags… waits for mail from one account that keeps tags;
        // `word_filing` turns it on.
        if let Some(tag) = self
            .actions
            .lookup_action("tag")
            .and_downcast::<gio::SimpleAction>()
        {
            tag.set_enabled(false);
        }
        let view = Rc::clone(&self.conversation);
        self.install_view_actions(&self.actions, &view);
    }

    /// Runs the letter key a press stands for, unless you are typing, the
    /// window shows something other than mail, or the key has nothing to
    /// do. Says whether the press was used.
    ///
    /// This runs in the capture phase, ahead of the calendar page's own
    /// keys, so the calendar check here is what lets `m` reach the
    /// calendar rather than mute a conversation it hides.
    pub(super) fn letter_pressed(
        self: &Rc<Self>,
        pressed: gdk::Key,
        modifiers: gdk::ModifierType,
    ) -> glib::Propagation {
        if self.typing()
            || self.stack.visible_child_name().as_deref() != Some("mail")
            || self.space() != Space::Mail
        {
            self.sequence.set(None);
            return glib::Propagation::Proceed;
        }
        let preset = self.settings().shortcut_preset;
        let (step, pending) = sequence_step(
            preset,
            self.sequence.get(),
            std::time::Instant::now(),
            pressed,
            modifiers,
            false,
        );
        self.sequence.set(pending);
        match step {
            Step::Wait => return glib::Propagation::Stop,
            Step::Fire(key) => {
                let argument = key.argument.map(Argument::variant);
                let _ = WidgetExt::activate_action(&self.window, key.action, argument.as_ref());
                return glib::Propagation::Stop;
            }
            Step::Pass => {}
        }
        let Some(key) = letter_for(pressed, modifiers) else {
            return glib::Propagation::Proceed;
        };
        // In the message itself, Control keys select and copy its text.
        if modifiers.contains(PRIMARY) && self.reading_text() {
            return glib::Propagation::Proceed;
        }
        // Escape belongs to whatever is under it unless there is a
        // selection or a search to close.
        if key.action == "win.clear-selection" && !self.has_selection_to_clear() {
            return glib::Propagation::Proceed;
        }
        let argument = key.argument.map(Argument::variant);
        let _ = WidgetExt::activate_action(&self.window, key.action, argument.as_ref());
        glib::Propagation::Stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: [Place; 7] = [
        Place::Main,
        Place::Conversation,
        Place::Composer,
        Place::List,
        Place::Page,
        Place::Calendar,
        Place::CalendarGrid,
    ];

    /// The main window's actions that take an argument, which
    /// `install_actions` adds by hand.
    const MAIN_ACTIONS_WITH_ARGUMENT: [&str; 3] = ["flag-color", "go-mailbox", "go-to"];

    #[test]
    fn every_line_says_what_its_keys_do() {
        for shortcut in SHORTCUTS {
            assert!(!(shortcut.description)().trim().is_empty());
            assert!(!shortcut.keys.is_empty(), "{}", (shortcut.description)());
            assert!(
                shortcut.keys.iter().any(|k| k.shown),
                "{} shows no key",
                (shortcut.description)()
            );
        }
    }

    #[test]
    fn no_two_actions_share_a_key_in_one_window() {
        for place in PLACES {
            let mut seen: Vec<(&str, &str, Option<Argument>)> = Vec::new();
            for key in keys().filter(|k| k.place.reaches(place)) {
                if let Some((_, action, argument)) =
                    seen.iter().find(|(trigger, ..)| *trigger == key.trigger)
                {
                    assert_eq!(
                        (*action, *argument),
                        (key.action, key.argument),
                        "{} does two things in {place:?}",
                        key.trigger
                    );
                }
                seen.push((key.trigger, key.action, key.argument));
            }
        }
    }

    #[test]
    fn every_key_names_an_action_its_window_has() {
        let view: Vec<String> = VIEW_ACTIONS
            .iter()
            .map(|(name, _)| format!("win.{name}"))
            .collect();
        let main: Vec<String> = MAIN_ACTIONS
            .iter()
            .map(|(name, _)| *name)
            .chain(MAIN_ACTIONS_WITH_ARGUMENT)
            .map(|name| format!("win.{name}"))
            .chain(view.iter().cloned())
            .collect();
        for key in keys() {
            let known = |names: &[String]| {
                key.action == "window.close" || names.iter().any(|n| n == key.action)
            };
            if key.place.reaches(Place::Main) {
                assert!(known(&main), "no main window action for {}", key.trigger);
            }
            if key.place.reaches(Place::Conversation) {
                assert!(known(&view), "no conversation action for {}", key.trigger);
            }
            if matches!(
                key.place,
                Place::Composer | Place::List | Place::Page | Place::Calendar | Place::CalendarGrid
            ) {
                assert!(key.action.is_empty() && !key.letter);
            }
        }
    }

    /// Command on macOS, Control elsewhere: a trigger that names Control
    /// would leave every shortcut deaf to Command, as 1.0.8 was.
    #[test]
    fn every_chord_uses_the_platforms_command_key() {
        for key in keys() {
            assert!(!key.trigger.contains("<Control>"), "{}", key.trigger);
        }
    }

    #[test]
    fn primary_b_toggles_mailboxes_only_in_the_main_window() {
        let shortcut = SHORTCUTS
            .iter()
            .find(|s| s.keys.iter().any(|k| k.action == "win.toggle-mailboxes"))
            .expect("the mailbox toggle is listed in the shortcuts dialog");
        assert_eq!(shortcut.section, Section::General);
        assert_eq!(shortcut.accelerators(), "<Primary>b");

        let bound: Vec<_> = keys()
            .filter(|k| k.trigger == "<Primary>b" && k.place.reaches(Place::Main))
            .collect();
        assert_eq!(bound.len(), 1);
        let key = bound[0];
        assert_eq!(key.action, "win.toggle-mailboxes");
        assert_eq!(key.place, Place::Main);
        assert_eq!(key.argument, None);
        assert!(!key.letter);
        assert!(key.shown);
        assert!(
            MAIN_ACTIONS
                .iter()
                .any(|(name, _)| *name == "toggle-mailboxes")
        );
    }

    #[test]
    fn primary_b_stays_a_composer_formatting_key() {
        let bound: Vec<_> = keys()
            .filter(|k| k.trigger == "<Primary>b" && k.place.reaches(Place::Composer))
            .collect();
        assert_eq!(bound.len(), 1);
        assert!(bound[0].action.is_empty());
        assert!(!bound[0].letter);
        assert!(bound[0].shown);
        assert!(
            !keys().any(|k| { k.trigger == "<Primary>b" && k.place.reaches(Place::Conversation) })
        );
    }

    #[test]
    fn the_dialog_lists_the_keys_the_thread_list_opens_a_menu_with() {
        let listed: Vec<&str> = keys()
            .filter(|k| k.place == Place::List)
            .map(|k| k.trigger)
            .collect();
        assert_eq!(listed, MENU_KEYS);
    }

    /// The key and modifiers a trigger in the table stands for, the way
    /// a press would arrive.
    fn press_of(trigger: &str) -> (gdk::Key, gdk::ModifierType) {
        let mut modifiers = gdk::ModifierType::empty();
        let mut name = trigger;
        for (prefix, mask) in [
            ("<Primary>", PRIMARY),
            ("<Shift>", gdk::ModifierType::SHIFT_MASK),
            ("<Alt>", gdk::ModifierType::ALT_MASK),
        ] {
            let (had, rest) = strip(name, prefix);
            if had {
                modifiers |= mask;
                name = rest;
            }
        }
        let key = gdk::Key::from_name(name).expect("a key name GDK knows");
        (key, modifiers)
    }

    #[test]
    fn the_calendar_answers_each_key_the_dialog_lists_for_it() {
        let mut answered = Vec::new();
        for key in keys().filter(|k| k.place == Place::Calendar) {
            let (pressed, modifiers) = press_of(key.trigger);
            let command = calendar_key(pressed, modifiers);
            // A focused event block is a button, and GTK activates a
            // button on Enter or Space, so the calendar leaves both
            // alone: `EventBlock`'s own capture-phase controller answers
            // Enter, and Space still falls through to the button.
            if key.trigger == "Return" || key.trigger == "space" {
                assert_eq!(command, None);
                continue;
            }
            let command = command.unwrap_or_else(|| panic!("nothing answers {}", key.trigger));
            // A hidden key is an alias for the line's shown one, such as
            // KP_Delete for Delete, so it may repeat that command.
            if !key.shown {
                continue;
            }
            // F5 and Ctrl+R both refresh the calendar, on purpose, each
            // its own shown key.
            if command != CalendarKey::Refresh {
                assert!(
                    !answered.contains(&format!("{command:?}")),
                    "{} repeats {command:?}",
                    key.trigger
                );
            }
            answered.push(format!("{command:?}"));
        }
        // The time grid answers its own keys, each a different change to
        // the focused event.
        for key in keys().filter(|k| k.place == Place::CalendarGrid) {
            let (pressed, modifiers) = press_of(key.trigger);
            let command = crate::ui::calendar::drag::grid_key(pressed, modifiers)
                .unwrap_or_else(|| panic!("nothing answers {}", key.trigger));
            let command = format!("{command:?}");
            assert!(
                !answered.contains(&command),
                "{} repeats {command}",
                key.trigger
            );
            answered.push(command);
        }
        assert_eq!(answered.len(), 22);
    }

    #[test]
    fn a_calendar_letter_ignores_alt_and_control() {
        assert_eq!(
            calendar_key(gdk::Key::t, gdk::ModifierType::empty()),
            Some(CalendarKey::Today)
        );
        assert_eq!(calendar_key(gdk::Key::t, PRIMARY), None);
        assert_eq!(
            calendar_key(gdk::Key::_1, gdk::ModifierType::ALT_MASK),
            None
        );
        assert_eq!(calendar_key(gdk::Key::e, gdk::ModifierType::empty()), None);
    }

    #[test]
    fn mail_actions_run_only_while_the_mail_shows() {
        for (name, _) in VIEW_ACTIONS {
            assert_eq!(route(Space::Mail, name), Route::Run, "{name}");
        }
        for name in [
            "archive",
            "trash",
            "reply",
            "toggle-read",
            "print",
            "flag-color",
            "label",
            "tag",
        ] {
            assert_eq!(route(Space::Calendar, name), Route::Skip, "{name}");
        }
    }

    #[test]
    fn find_and_search_reach_the_calendar_while_it_shows() {
        assert_eq!(route(Space::Calendar, "find"), Route::Calendar);
        assert_eq!(route(Space::Calendar, "search"), Route::Calendar);
        assert_eq!(route(Space::Mail, "find"), Route::Run);
    }

    #[test]
    fn zoom_stops_in_the_calendar() {
        for name in ["zoom-in", "zoom-out", "zoom-reset"] {
            assert_eq!(route(Space::Calendar, name), Route::Skip, "{name}");
            assert_eq!(route(Space::Mail, name), Route::Run, "{name}");
        }
    }

    #[test]
    fn window_actions_run_in_either_space() {
        for name in [
            "compose",
            "preferences",
            "assistant",
            "toggle-mailboxes",
            "go-mailbox",
            "show-mail",
        ] {
            assert_eq!(route(Space::Calendar, name), Route::Run, "{name}");
        }
    }

    #[test]
    fn check_gives_way_to_the_calendars_own_refresh_key() {
        assert_eq!(route(Space::Calendar, "check"), Route::Skip);
        assert_eq!(route(Space::Mail, "check"), Route::Run);
    }

    #[test]
    fn f5_and_control_r_refresh_the_calendar() {
        assert_eq!(
            calendar_key(gdk::Key::F5, gdk::ModifierType::empty()),
            Some(CalendarKey::Refresh)
        );
        assert_eq!(
            calendar_key(gdk::Key::r, PRIMARY),
            Some(CalendarKey::Refresh)
        );
    }

    #[test]
    fn only_reading_and_mail_actions_stop_in_the_calendar() {
        for (name, _) in VIEW_ACTIONS {
            let expected = match *name {
                "find" => Route::Calendar,
                "customize-toolbar" | "customize-mailboxes" => Route::Run,
                _ => Route::Skip,
            };
            assert_eq!(route(Space::Calendar, name), expected, "{name}");
            let expected = match *name {
                "find" => Route::Contacts,
                "customize-toolbar" | "customize-mailboxes" => Route::Run,
                _ => Route::Skip,
            };
            assert_eq!(route(Space::Contacts, name), expected, "{name}");
        }
    }

    #[test]
    fn an_edited_letter_fires_its_action_and_the_old_one_stops() {
        use mailrs_client::settings::{ShortcutOverride, ShortcutPreset};
        let map = edit::Keymap::of(
            ShortcutPreset::PenguinMail,
            &[ShortcutOverride {
                action: "win.archive".into(),
                default: "e".into(),
                trigger: "y".into(),
            }],
        );
        let none = gdk::ModifierType::empty();
        let action = |key| letter_in(&map, key, none).map(|k| k.action);
        assert_eq!(action(gdk::Key::y), Some("win.archive"));
        assert_eq!(action(gdk::Key::e), None);
        assert_eq!(action(gdk::Key::r), Some("win.reply"));
        let gmail = edit::Keymap::of(ShortcutPreset::Gmail, &[]);
        let action = |key, modifiers| letter_in(&gmail, key, modifiers).map(|k| k.action);
        assert_eq!(action(gdk::Key::m, none), Some("win.mute"));
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(action(gdk::Key::U, shift), Some("win.mark-unread"));
        assert_eq!(action(gdk::Key::I, shift), Some("win.mark-read"));
        assert_eq!(action(gdk::Key::u, none), Some("win.back-to-list"));
        assert_eq!(action(gdk::Key::o, none), Some("win.open-focused"));
        assert_eq!(action(gdk::Key::x, none), Some("win.select-focused"));
        assert_eq!(action(gdk::Key::v, none), Some("win.move-to"));
        // The default set has none of them.
        let default = edit::Keymap::of(ShortcutPreset::PenguinMail, &[]);
        assert_eq!(letter_in(&default, gdk::Key::x, none), None);
        assert_eq!(letter_in(&default, gdk::Key::v, none), None);
        assert_eq!(
            letter_in(&default, gdk::Key::u, none).map(|k| k.action),
            Some("win.toggle-read")
        );
    }

    #[test]
    fn every_gmail_key_names_an_action_the_main_window_has() {
        use mailrs_client::settings::ShortcutPreset;
        let known: Vec<String> = MAIN_ACTIONS
            .iter()
            .map(|(name, _)| *name)
            .chain(MAIN_ACTIONS_WITH_ARGUMENT)
            .chain(VIEW_ACTIONS.iter().map(|(name, _)| *name))
            .map(|name| format!("win.{name}"))
            .collect();
        for line in GMAIL_SHORTCUTS {
            assert!(!(line.description)().is_empty());
            for key in line.keys {
                assert!(known.iter().any(|n| n == key.action), "{}", key.action);
                assert!(
                    key.place == Place::Sequence || key.letter,
                    "{}",
                    key.trigger
                );
            }
        }
        assert!(
            lines_for(ShortcutPreset::Gmail).count()
                > lines_for(ShortcutPreset::PenguinMail).count()
        );
    }

    #[test]
    fn a_sequence_fires_on_its_second_key_and_gives_way() {
        use mailrs_client::settings::ShortcutPreset::{Gmail, PenguinMail};
        use std::time::{Duration, Instant};
        let none = gdk::ModifierType::empty();
        let now = Instant::now();
        let fired = |step| match step {
            Step::Fire(key) => Some((key.action, key.argument)),
            _ => None,
        };
        // G waits for a second key, and the second key fires.
        assert_eq!(
            sequence_step(Gmail, None, now, gdk::Key::g, none, false),
            (Step::Wait, Some(now))
        );
        let later = now + Duration::from_millis(900);
        let (step, pending) = sequence_step(Gmail, Some(now), later, gdk::Key::i, none, false);
        assert_eq!(
            fired(step),
            Some(("win.go-to", Some(Argument::Text("inbox"))))
        );
        assert_eq!(pending, None);
        for (second, mailbox) in [
            (gdk::Key::s, "flagged"),
            (gdk::Key::d, "drafts"),
            (gdk::Key::t, "sent"),
            (gdk::Key::a, "all-mail"),
        ] {
            let (step, _) = sequence_step(Gmail, Some(now), later, second, none, false);
            assert_eq!(
                fired(step),
                Some(("win.go-to", Some(Argument::Text(mailbox))))
            );
        }
        // After the timeout the second key is an ordinary letter.
        let late = now + SEQUENCE_TIMEOUT + Duration::from_millis(1);
        assert_eq!(
            sequence_step(Gmail, Some(now), late, gdk::Key::i, none, false),
            (Step::Pass, None)
        );
        // Another key drops the sequence, and G again starts a new one.
        assert_eq!(
            sequence_step(Gmail, Some(now), later, gdk::Key::j, none, false),
            (Step::Pass, None)
        );
        assert_eq!(
            sequence_step(Gmail, Some(now), later, gdk::Key::g, none, false),
            (Step::Wait, Some(later))
        );
        // Typing in a field starts none and ends none.
        assert_eq!(
            sequence_step(Gmail, None, now, gdk::Key::g, none, true),
            (Step::Pass, None)
        );
        assert_eq!(
            sequence_step(Gmail, Some(now), later, gdk::Key::i, none, true),
            (Step::Pass, None)
        );
        // The default set has no sequences, and Shift or Ctrl is not G.
        assert_eq!(
            sequence_step(PenguinMail, None, now, gdk::Key::g, none, false),
            (Step::Pass, None)
        );
        assert_eq!(
            sequence_step(Gmail, None, now, gdk::Key::g, PRIMARY, false),
            (Step::Pass, None)
        );
    }

    #[test]
    fn only_the_main_window_has_letters() {
        assert!(keys().filter(|k| k.letter).all(|k| k.place == Place::Main));
    }

    #[test]
    fn the_flag_keys_follow_the_colours_in_order() {
        let flags: Vec<Option<Argument>> = keys()
            .filter(|k| k.action == "win.flag-color")
            .map(|k| k.argument)
            .collect();
        let colours: Vec<Option<Argument>> = mailrs_domain::FlagColor::ALL
            .iter()
            .map(|c| Some(Argument::Text(c.as_str())))
            .collect();
        assert_eq!(flags, colours);
    }

    #[test]
    fn a_line_lists_its_keys_once_and_a_run_of_numbers_as_a_range() {
        let line = |description: &str| {
            SHORTCUTS
                .iter()
                .find(|s| (s.description)() == description)
                .map(Shortcut::accelerators)
                .unwrap()
        };
        assert_eq!(line("Open mailbox 1 to 9"), "<Primary>1...<Primary>9");
        assert_eq!(line("Move to trash"), "Delete numbersign");
        assert_eq!(
            line("Bigger or smaller text"),
            "<Primary>plus <Primary>minus"
        );
        assert_eq!(line("Search"), "slash");
        assert_eq!(line("Search from a text field"), "<Primary><Alt>f");
        assert_eq!(line("Day, week, month or agenda"), "d w m a");
        assert_eq!(line("Show the calendar"), "<Alt>2");
    }

    #[test]
    fn the_label_keys_line_says_what_the_picker_says() {
        let line_of = |action: &str| {
            SHORTCUTS
                .iter()
                .find(|s| s.keys.iter().any(|k| k.action == action))
                .expect("a line for the action")
        };
        assert_eq!(line_of("win.label").line(Filing::Labels), "Labels");
        assert_eq!(line_of("win.label").line(Filing::Folders), "Move to folder");
        assert_eq!(line_of("win.undo").line(Filing::Folders), "Undo");
    }

    #[test]
    fn a_letter_is_the_character_it_types() {
        let none = gdk::ModifierType::empty();
        let shift = gdk::ModifierType::SHIFT_MASK;
        let control = PRIMARY;
        let action = |key, modifiers| letter_for(key, modifiers).map(|k| k.action);
        assert_eq!(action(gdk::Key::e, none), Some("win.archive"));
        assert_eq!(action(gdk::Key::J, shift), None);
        assert_eq!(action(gdk::Key::M, shift), Some("win.mute"));
        assert_eq!(action(gdk::Key::numbersign, shift), Some("win.trash"));
        assert_eq!(action(gdk::Key::Delete, shift), Some("win.trash"));
        assert_eq!(action(gdk::Key::KP_Delete, none), Some("win.trash"));
        assert_eq!(action(gdk::Key::a, control), Some("win.select-all"));
        assert_eq!(action(gdk::Key::a, control | shift), None);
        assert_eq!(action(gdk::Key::e, control), None);
        assert_eq!(action(gdk::Key::e, gdk::ModifierType::ALT_MASK), None);
    }
}
