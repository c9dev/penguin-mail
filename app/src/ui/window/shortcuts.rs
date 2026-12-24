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
use crate::ui::thread_list::MENU_KEYS;
use crate::ui::{PRIMARY, SPARE_CONTROL};
use mailrs_client::compose::ReplyKind;
use mailrs_client::offered::Filing;
use mailrs_client::settings::Space;

/// Where a key works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// The main window, whatever has the focus in it.
    Main,
    /// A conversation in a window of its own.
    Conversation,
    /// Both of the above.
    Both,
    /// The composer, which installs its keys itself. The table lists them
    /// only so the dialog can show them.
    Composer,
    /// The thread list, which installs its keys itself, for the same
    /// reason: they open the menu of the row with the focus.
    List,
    /// The message on screen, whose keys the page answers rather than
    /// GTK: they open the menu of the message with the focus.
    Page,
    /// The calendar page, which installs its keys itself and answers
    /// them only while it shows and no field has the focus.
    Calendar,
    /// The calendar's time grid, which installs these keys itself,
    /// moving or resizing the focused event card: listed here only so
    /// the dialog shows them, since they need no `calendar_key` answer
    /// of their own.
    CalendarGrid,
    /// The second half of a two-key sequence such as G then I, which the
    /// main window's letter handler answers once the first key came.
    Sequence,
}

impl Place {
    /// Whether a key placed here works in `window`.
    fn reaches(self, window: Place) -> bool {
        self == window
            || (self == Place::Both && matches!(window, Place::Main | Place::Conversation))
    }
}

/// What a key hands the action it activates, for the actions that take
/// one, such as the mailbox number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Argument {
    Number(i32),
    Text(&'static str),
}

impl Argument {
    fn variant(self) -> glib::Variant {
        match self {
            Argument::Number(number) => number.to_variant(),
            Argument::Text(text) => text.to_variant(),
        }
    }
}

/// One key and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    /// GTK's accelerator syntax, which the dialog turns into keycaps.
    pub trigger: &'static str,
    /// The detailed action name, such as `win.archive`. Empty for a
    /// composer key, which runs a callback of the composer's own.
    pub action: &'static str,
    pub argument: Option<Argument>,
    pub place: Place,
    /// A single key, pressed without Control, that gives way while you
    /// type in a text field. Only the main window has these, since only it
    /// has a list to move through.
    pub letter: bool,
    /// Whether the dialog lists the key. An alias for a key the same line
    /// already shows stays out of it.
    pub shown: bool,
}

const fn key(trigger: &'static str, action: &'static str, place: Place) -> Key {
    Key {
        trigger,
        action,
        argument: None,
        place,
        letter: false,
        shown: true,
    }
}

/// A chord in the main window.
const fn main(trigger: &'static str, action: &'static str) -> Key {
    key(trigger, action, Place::Main)
}

/// A chord in the main window and in a separate conversation window.
const fn both(trigger: &'static str, action: &'static str) -> Key {
    key(trigger, action, Place::Both)
}

/// A chord in a separate conversation window only.
const fn conversation(trigger: &'static str, action: &'static str) -> Key {
    key(trigger, action, Place::Conversation)
}

/// A single key in the main window, which gives way to typing.
const fn letter(trigger: &'static str, action: &'static str) -> Key {
    Key {
        letter: true,
        ..key(trigger, action, Place::Main)
    }
}

/// A key the composer installs itself.
const fn composer(trigger: &'static str) -> Key {
    key(trigger, "", Place::Composer)
}

/// A key the thread list installs itself.
const fn list(trigger: &'static str) -> Key {
    key(trigger, "", Place::List)
}

/// A key the message on screen answers in the page itself.
const fn page(trigger: &'static str) -> Key {
    key(trigger, "", Place::Page)
}

/// The second key of a sequence: `trigger` is "g+i", the key that
/// starts it, a plus and the key that finishes it. It goes to the
/// mailbox named `target`.
const fn sequence(trigger: &'static str, target: &'static str) -> Key {
    Key {
        argument: Some(Argument::Text(target)),
        ..key(trigger, "win.go-to", Place::Sequence)
    }
}

/// A key the calendar page answers itself.
const fn calendar(trigger: &'static str) -> Key {
    key(trigger, "", Place::Calendar)
}

/// A key the calendar's time grid answers itself.
const fn calendar_grid(trigger: &'static str) -> Key {
    key(trigger, "", Place::CalendarGrid)
}

impl Key {
    const fn hidden(self) -> Key {
        Key {
            shown: false,
            ..self
        }
    }

    const fn with(self, argument: Argument) -> Key {
        Key {
            argument: Some(argument),
            ..self
        }
    }

    /// Whether a press of `pressed` with `modifiers` is this letter key.
    ///
    /// A letter names the character it types, so `numbersign` is `#` on
    /// any layout and `<Shift>m` is `M`, and Shift alone does not turn `j`
    /// into `J`'s shortcut. Keys that type no character, such as Delete,
    /// match on the key and ignore Shift. `<Primary>`, Command on macOS and
    /// Control elsewhere, names the one modifier a letter may carry, and
    /// then no other: Ctrl+Shift+A is not Ctrl+A.
    pub(super) fn pressed(&self, pressed: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        self.pressed_as(&self.trigger_now(), pressed, modifiers)
    }

    /// The trigger this key answers to now, which a change in Preferences
    /// may have moved off the table's.
    pub(super) fn trigger_now(&self) -> std::borrow::Cow<'static, str> {
        edit::KEYMAP
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .trigger(self)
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

/// `text` without `prefix`, and whether it had one.
fn strip<'a>(text: &'a str, prefix: &str) -> (bool, &'a str) {
    match text.strip_prefix(prefix) {
        Some(rest) => (true, rest),
        None => (false, text),
    }
}

/// A heading in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Reading,
    Organizing,
    Writing,
    Calendar,
    General,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Reading,
        Section::Organizing,
        Section::Writing,
        Section::Calendar,
        Section::General,
    ];

    fn title(self) -> String {
        match self {
            Section::Reading => gettext("Reading"),
            Section::Organizing => gettext("Organizing"),
            Section::Writing => gettext("Writing"),
            Section::Calendar => gettext("Calendar"),
            Section::General => gettext("General"),
        }
    }
}

/// One line of the dialog and the keys behind it.
pub(super) struct Shortcut {
    pub section: Section,
    pub description: fn() -> String,
    pub keys: &'static [Key],
}

impl Shortcut {
    /// What the dialog's line says. The label key opens the label picker,
    /// so its line reads the way the picker words itself for `filing`.
    pub(super) fn line(&self, filing: Filing) -> String {
        // Gmail's own `v` line is its own action and keeps Gmail's name for it.
        match self.keys.iter().any(|k| k.action == "win.label") {
            true => filing.shortcut_line(),
            false => (self.description)(),
        }
    }

    /// The keys the dialog shows, in GTK's accelerator syntax. A run of
    /// one action told apart by its argument, such as the mailbox numbers,
    /// reads as a range, and a key that works in both kinds of window
    /// shows once.
    pub(super) fn accelerators(&self) -> String {
        let shown: Vec<&Key> = self.keys.iter().filter(|k| k.shown).collect();
        if let [first, .., last] = shown.as_slice()
            && shown
                .iter()
                .all(|k| k.argument.is_some() && k.action == first.action)
        {
            return format!("{}...{}", first.trigger_now(), last.trigger_now());
        }
        let mut triggers: Vec<String> = Vec::new();
        for key in shown {
            let trigger = key.trigger_now().into_owned();
            // A key a preset leaves unset shows nothing.
            if !trigger.is_empty() && !triggers.contains(&trigger) {
                triggers.push(trigger);
            }
        }
        triggers.join(" ")
    }
}

/// The lines only the Gmail preset has: Gmail's keys for actions the
/// default set has no key for.
///
/// shortcut: Gmail's other sequences (`g` then `k`, `l`, `b`, `n`, `p`) and
/// `*` then a letter are left out, since the app has no Tasks or Snoozed
/// mailboxes, pages or selection by kind to go to. Add them with those.
pub(super) static GMAIL_SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        section: Section::Reading,
        description: || gettext("Open the conversation in focus"),
        keys: &[letter("o", "win.open-focused")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Select or unselect the conversation in focus"),
        keys: &[letter("x", "win.select-focused")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Back to the list"),
        keys: &[letter("u", "win.back-to-list")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Go to Inbox"),
        keys: &[sequence("g+i", "inbox")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Go to Flagged"),
        keys: &[sequence("g+s", "flagged")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Go to Drafts"),
        keys: &[sequence("g+d", "drafts")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Go to Sent"),
        keys: &[sequence("g+t", "sent")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Go to All Mail"),
        keys: &[sequence("g+a", "all-mail")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Move to"),
        keys: &[letter("v", "win.move-to")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Mark as read"),
        keys: &[letter("<Shift>i", "win.mark-read")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Mark as unread"),
        keys: &[letter("<Shift>u", "win.mark-unread")],
    },
];

const fn mailbox(number: i32, trigger: &'static str) -> Key {
    main(trigger, "win.go-mailbox").with(Argument::Number(number))
}

const fn flag(color: &'static str, trigger: &'static str) -> Key {
    main(trigger, "win.flag-color").with(Argument::Text(color))
}

/// Apple Mail's shortcuts with Control in place of Command, Gmail's single
/// keys, and the dialog's lines, in the order the dialog shows them.
pub(super) static SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        section: Section::Reading,
        description: || gettext("Next or previous conversation"),
        keys: &[
            letter("j", "win.next-conversation"),
            letter("k", "win.previous-conversation"),
        ],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Open mailbox 1 to 9"),
        keys: &[
            mailbox(1, "<Primary>1"),
            mailbox(2, "<Primary>2"),
            mailbox(3, "<Primary>3"),
            mailbox(4, "<Primary>4"),
            mailbox(5, "<Primary>5"),
            mailbox(6, "<Primary>6"),
            mailbox(7, "<Primary>7"),
            mailbox(8, "<Primary>8"),
            mailbox(9, "<Primary>9"),
        ],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Search"),
        keys: &[letter("slash", "win.search")],
    },
    // A line of its own: the dialog draws "/" between two keys, and
    // beside the "/" key it read as one key, "/ /".
    Shortcut {
        section: Section::Reading,
        description: || gettext("Search from a text field"),
        keys: &[main("<Primary><Alt>f", "win.search")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Find in the conversation"),
        keys: &[both("<Primary>f", "win.find")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Check for mail"),
        keys: &[
            main("<Primary><Shift>n", "win.check"),
            main("F5", "win.check"),
        ],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Select all"),
        keys: &[letter("<Primary>a", "win.select-all")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Clear the selection"),
        keys: &[letter("Escape", "win.clear-selection")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Bigger or smaller text"),
        keys: &[
            main("<Primary>plus", "win.zoom-in"),
            main("<Primary>minus", "win.zoom-out"),
            main("<Primary>equal", "win.zoom-in").hidden(),
        ],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Open the menu of the conversation in focus"),
        keys: &[list(MENU_KEYS[0]), list(MENU_KEYS[1])],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Open the menu of the message in focus"),
        keys: &[page(MENU_KEYS[0]), page(MENU_KEYS[1])],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Open in a new window"),
        keys: &[main("<Primary>o", "win.open-window")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Print"),
        keys: &[both("<Primary>p", "win.print")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("View source"),
        keys: &[both("<Primary><Alt>u", "win.view-source")],
    },
    Shortcut {
        section: Section::Reading,
        description: || gettext("Normal text size"),
        keys: &[main("<Primary>0", "win.zoom-reset")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Archive"),
        keys: &[
            both("<Primary><Alt>a", "win.archive"),
            letter("e", "win.archive"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Move to trash"),
        keys: &[
            letter("Delete", "win.trash"),
            letter("numbersign", "win.trash"),
            letter("BackSpace", "win.trash").hidden(),
            letter("KP_Delete", "win.trash").hidden(),
            conversation("Delete", "win.trash"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Junk"),
        keys: &[both("<Primary><Shift>j", "win.junk")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Flag or unflag"),
        keys: &[
            both("<Primary><Shift>l", "win.toggle-star"),
            letter("s", "win.toggle-star"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Flag colors"),
        keys: &[
            flag("red", "<Primary><Alt>1"),
            flag("orange", "<Primary><Alt>2"),
            flag("yellow", "<Primary><Alt>3"),
            flag("green", "<Primary><Alt>4"),
            flag("blue", "<Primary><Alt>5"),
            flag("purple", "<Primary><Alt>6"),
            flag("gray", "<Primary><Alt>7"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Mark read or unread"),
        keys: &[
            both("<Primary><Shift>u", "win.toggle-read"),
            letter("u", "win.toggle-read"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Mute or unmute"),
        keys: &[letter("<Shift>m", "win.mute")],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Labels"),
        keys: &[
            main("<Primary><Alt>m", "win.label"),
            letter("l", "win.label"),
        ],
    },
    Shortcut {
        section: Section::Organizing,
        description: || gettext("Undo"),
        keys: &[letter("<Primary>z", "win.undo")],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("New message"),
        keys: &[
            main("<Primary>n", "win.compose"),
            letter("c", "win.compose"),
        ],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Reply"),
        keys: &[both("<Primary>r", "win.reply"), letter("r", "win.reply")],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Reply all"),
        keys: &[
            both("<Primary><Shift>r", "win.reply-all"),
            letter("a", "win.reply-all"),
        ],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Forward"),
        keys: &[
            both("<Primary><Shift>f", "win.forward"),
            letter("f", "win.forward"),
        ],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Send"),
        keys: &[composer("<Primary><Shift>d"), composer("<Primary>Return")],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Attach files"),
        keys: &[composer("<Primary><Shift>a")],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Insert image"),
        keys: &[composer("<Primary><Shift>p")],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Bold, italic, underline, link"),
        keys: &[
            composer("<Primary>b"),
            composer("<Primary>i"),
            composer("<Primary>u"),
            composer("<Primary>k"),
        ],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Align left, center, right or justify"),
        keys: &[
            composer("<Primary><Shift>l"),
            composer("<Primary><Shift>e"),
            composer("<Primary><Shift>r"),
            composer("<Primary><Shift>j"),
        ],
    },
    Shortcut {
        section: Section::Writing,
        description: || gettext("Save draft"),
        keys: &[composer("<Primary>s")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Show mail"),
        keys: &[main("<Alt>1", "win.show-mail")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Show the calendar"),
        keys: &[main("<Alt>2", "win.show-calendar")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Show tasks"),
        keys: &[main("<Alt>4", "win.show-tasks")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Show contacts"),
        keys: &[main("<Alt>3", "win.show-contacts")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Go to today"),
        keys: &[calendar("t")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Day, week, month or agenda"),
        keys: &[calendar("d"), calendar("w"), calendar("m"), calendar("a")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Previous or next"),
        keys: &[calendar("Left"), calendar("Right")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Edit the event"),
        keys: &[calendar("Return")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Show the event"),
        keys: &[calendar("space")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Delete the event, with Undo"),
        keys: &[calendar("Delete"), calendar("KP_Delete").hidden()],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("New event"),
        keys: &[calendar("n")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Search the calendar"),
        keys: &[calendar("<Primary>f")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Go to date"),
        keys: &[calendar("g")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Undo, while its toast is still up"),
        keys: &[calendar("<Primary>z")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Move the focused event a day earlier or later"),
        keys: &[calendar_grid("<Shift>Left"), calendar_grid("<Shift>Right")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Move the focused event by 15 minutes"),
        keys: &[calendar_grid("<Shift>Up"), calendar_grid("<Shift>Down")],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Change when the focused event ends"),
        keys: &[
            calendar_grid("<Shift><Alt>Up"),
            calendar_grid("<Shift><Alt>Down"),
        ],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Change when the focused event starts"),
        keys: &[
            calendar_grid("<Primary><Shift>Up"),
            calendar_grid("<Primary><Shift>Down"),
        ],
    },
    Shortcut {
        section: Section::Calendar,
        description: || gettext("Refresh the calendar"),
        keys: &[calendar("F5"), calendar("<Primary>r")],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Preferences"),
        keys: &[main("<Primary>comma", "win.preferences")],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Keyboard shortcuts"),
        keys: &[main("<Primary>question", "win.shortcuts")],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Show or hide mailboxes"),
        keys: &[main("<Primary>b", "win.toggle-mailboxes")],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Show or hide the assistant"),
        keys: &[main("<Primary>j", "win.assistant")],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Close window"),
        keys: &[
            both("<Primary>w", "window.close"),
            conversation("Escape", "window.close").hidden(),
        ],
    },
    Shortcut {
        section: Section::General,
        description: || gettext("Quit"),
        keys: &[main("<Primary>q", "win.quit")],
    },
];

/// Every key in the table, with the line it belongs to.
fn keys() -> impl Iterator<Item = &'static Key> {
    lines().flat_map(|shortcut| shortcut.keys)
}

/// The lines of the dialog for the preset the windows answer to now.
pub(super) fn lines() -> impl Iterator<Item = &'static Shortcut> {
    let preset = edit::KEYMAP
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .preset();
    lines_for(preset)
}

/// The lines of the dialog for `preset`.
pub(super) fn lines_for(
    preset: mailrs_client::settings::ShortcutPreset,
) -> impl Iterator<Item = &'static Shortcut> {
    let extra: &[Shortcut] = match preset {
        mailrs_client::settings::ShortcutPreset::Gmail => GMAIL_SHORTCUTS,
        mailrs_client::settings::ShortcutPreset::PenguinMail => &[],
    };
    SHORTCUTS.iter().chain(extra)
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
    /// Goes to the tasks page: Ctrl+F and the search keys search the
    /// tasks while it shows.
    Tasks,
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
        Space::Tasks if matches!(name, "customize-toolbar" | "customize-mailboxes") => Route::Run,
        Space::Tasks if matches!(name, "find" | "search") => Route::Tasks,
        Space::Tasks
            if MAIL_ONLY.contains(&name) || VIEW_ACTIONS.iter().any(|(n, _)| *n == name) =>
        {
            Route::Skip
        }
        Space::Tasks => Route::Run,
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
    ("show-tasks", |win| win.show_space(Space::Tasks)),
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
        gtk::UriLauncher::new(mailrs_client::about::DONATE_URL).launch(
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
    ("add-task", |win, view| win.add_task_from(view)),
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
        // A message action from one message's menu names the action and the
        // message; one from the More menu names the action and runs on
        // what the view reaches.
        let run_on_message = gio::SimpleAction::new(
            "message-run-action",
            Some(&glib::VariantType::new("(ss)").expect("valid type")),
        );
        let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
        run_on_message.connect_activate(move |_, parameter| {
            let (Some(win), Some(view), Some((name, id))) = (
                win.upgrade(),
                target.upgrade(),
                parameter.and_then(|p| p.get::<(String, String)>()),
            ) else {
                return;
            };
            win.run_message_action(&view, &name, &id);
        });
        group.add_action(&run_on_message);
        let run_on_reach = gio::SimpleAction::new("run-action", Some(glib::VariantTy::STRING));
        let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
        run_on_reach.connect_activate(move |_, parameter| {
            if let (Some(win), Some(view), Some(name)) = (
                win.upgrade(),
                target.upgrade(),
                parameter.and_then(|p| p.get::<String>()),
            ) {
                win.run_action_on_reach(&view, &name);
            }
        });
        group.add_action(&run_on_reach);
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
                    Some(Route::Tasks) => win.tasks.focus_search(),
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
                    Route::Tasks => win.tasks.focus_search(),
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
            let expected = match *name {
                "find" => Route::Tasks,
                "customize-toolbar" | "customize-mailboxes" => Route::Run,
                _ => Route::Skip,
            };
            assert_eq!(route(Space::Tasks, name), expected, "{name}");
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
