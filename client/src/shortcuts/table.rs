//! Every keyboard shortcut in one table: the keys, the action each one
//! activates, the windows it works in, and the line the Keyboard Shortcuts
//! dialog shows for it. The main window's controllers, a separate
//! conversation window's, and the dialog all read [`SHORTCUTS`], so a key
//! cannot work without the dialog listing it.
//!
//! The table holds no toolkit: a trigger is GTK's accelerator syntax as
//! text, which the settings file stores, and a press is matched against it
//! by the app that draws the windows.

use mailrs_domain::translate::gettext;

use crate::offered::Filing;

/// The keys that open the menu of the row or message with the focus.
pub const MENU_KEYS: [&str; 2] = ["Menu", "<Shift>F10"];

/// Where a key works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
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
    pub fn reaches(self, window: Place) -> bool {
        self == window
            || (self == Place::Both && matches!(window, Place::Main | Place::Conversation))
    }
}

/// What a key hands the action it activates, for the actions that take
/// one, such as the mailbox number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Argument {
    Number(i32),
    Text(&'static str),
}

/// One key and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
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
    pub const fn hidden(self) -> Key {
        Key {
            shown: false,
            ..self
        }
    }

    pub const fn with(self, argument: Argument) -> Key {
        Key {
            argument: Some(argument),
            ..self
        }
    }

    /// The trigger this key answers to now, which a change in Preferences
    /// may have moved off the table's.
    pub fn trigger_now(&self) -> std::borrow::Cow<'static, str> {
        super::edit::KEYMAP
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .trigger(self)
    }
}

/// `text` without `prefix`, and whether it had one.
pub fn strip<'a>(text: &'a str, prefix: &str) -> (bool, &'a str) {
    match text.strip_prefix(prefix) {
        Some(rest) => (true, rest),
        None => (false, text),
    }
}

/// A heading in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Reading,
    Organizing,
    Writing,
    Calendar,
    General,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Reading,
        Section::Organizing,
        Section::Writing,
        Section::Calendar,
        Section::General,
    ];

    pub fn title(self) -> String {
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
pub struct Shortcut {
    pub section: Section,
    pub description: fn() -> String,
    pub keys: &'static [Key],
}

impl Shortcut {
    /// What the dialog's line says. The label key opens the label picker,
    /// so its line reads the way the picker words itself for `filing`.
    pub fn line(&self, filing: Filing) -> String {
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
    pub fn accelerators(&self) -> String {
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
pub static GMAIL_SHORTCUTS: &[Shortcut] = &[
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
pub static SHORTCUTS: &[Shortcut] = &[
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
        description: || gettext("Lock Penguin Mail"),
        keys: &[both("<Primary>l", "win.lock"), composer("<Primary>l")],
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
pub fn keys() -> impl Iterator<Item = &'static Key> {
    lines().flat_map(|shortcut| shortcut.keys)
}

/// The lines of the dialog for the preset the windows answer to now.
pub fn lines() -> impl Iterator<Item = &'static Shortcut> {
    let map = super::edit::KEYMAP
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let show_tasks = map.offers("win.show-tasks");
    lines_for(map.preset()).filter(move |s| {
        show_tasks
            || !s
                .keys
                .iter()
                .any(|k| matches!(k.action, "win.show-tasks" | "win.add-task"))
    })
}

/// The lines of the dialog for `preset`.
pub fn lines_for(
    preset: crate::settings::ShortcutPreset,
) -> impl Iterator<Item = &'static Shortcut> {
    let extra: &[Shortcut] = match preset {
        crate::settings::ShortcutPreset::Gmail => GMAIL_SHORTCUTS,
        crate::settings::ShortcutPreset::PenguinMail => &[],
    };
    SHORTCUTS.iter().chain(extra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::names;

    #[test]
    fn every_name_the_table_uses_is_known() {
        let preset = crate::settings::ShortcutPreset::Gmail;
        for key in lines_for(preset).flat_map(|line| line.keys) {
            let halves: Vec<&str> = match key.place {
                Place::Sequence => key.trigger.split('+').collect(),
                _ => vec![key.trigger],
            };
            for half in halves {
                let name = half
                    .trim_start_matches("<Primary>")
                    .trim_start_matches("<Shift>")
                    .trim_start_matches("<Alt>");
                let name = name.trim_start_matches("<Primary>").trim_start_matches("<Shift>");
                if name.is_empty() || name.starts_with("<") {
                    continue;
                }
                let lower = if name.chars().count() == 1 {
                    name.to_lowercase()
                } else {
                    name.to_string()
                };
                assert!(names::known(&lower), "{} names an unknown key {name}", key.trigger);
            }
        }
    }

    #[test]
    fn the_gmail_preset_adds_lines_to_the_default_set() {
        let default = lines_for(crate::settings::ShortcutPreset::PenguinMail).count();
        let gmail = lines_for(crate::settings::ShortcutPreset::Gmail).count();
        assert!(gmail > default);
        assert_eq!(default, SHORTCUTS.len());
    }

    #[test]
    fn a_key_in_both_kinds_of_window_reaches_each() {
        assert!(Place::Both.reaches(Place::Main));
        assert!(Place::Both.reaches(Place::Conversation));
        assert!(!Place::Main.reaches(Place::Conversation));
    }
}
