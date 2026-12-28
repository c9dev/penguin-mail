//! Moving the keys of the table: which keys a person may record, what a
//! recorded key collides with, and the list of changes that results.
//!
//! The table in the parent module stays the default. What a person
//! changed is a short list of `(action, default key) -> key` entries in
//! the settings, and the preset adds a few of its own beneath them. Every
//! reader of the table asks [`KEYMAP`] for a key's trigger, so the main
//! window, a conversation window and the Keyboard Shortcuts dialog agree.
//!
//! Only a key that runs one named action in the main window or in both
//! kinds of window can move. The composer's, the calendar's and the
//! list's keys, the keys that carry an argument (the mailbox numbers and
//! flag colors) and aliases the dialog hides stay as the table has them,
//! and the Preferences page says so.

use std::borrow::Cow;
use std::sync::RwLock;

use mailrs_domain::translate::gettext;

use super::{Key, Place, lines_for, strip};
use crate::settings::{Settings, ShortcutOverride, ShortcutPreset};

/// What the windows answer to now. Set from the settings at start and on
/// every change to them.
pub static KEYMAP: RwLock<Keymap> = RwLock::new(Keymap::new());

/// Puts the keys in `settings` into effect for every reader of the table.
pub fn apply(settings: &Settings) {
    let mut map = KEYMAP
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *map = Keymap::from_settings(settings);
}

/// The keys the Gmail preset moves, as `(action, default key, key)`; an
/// empty key leaves one unset. Gmail's single keys mostly match the table
/// already (j, k, c, r, a, f, e, s, l, # and the slash). These differ, and
/// `GMAIL_SHORTCUTS` in the parent module adds the keys the default set
/// has no use for: o, x, u, Shift+I, Shift+U and the G sequences.
///
/// shortcut: a bare `!` or `?` cannot move onto a Ctrl chord slot without
/// answering while you type, so Gmail's Report Spam and Help keys stay
/// off; Enter already opens a row in the list. Add them with a letter
/// slot for each.
const GMAIL: &[(&str, &str, &str)] = &[
    // Gmail's `u` goes back to the list; the toggle keeps its Ctrl chord.
    ("win.toggle-read", "u", ""),
    ("win.mute", "<Shift>m", "m"),
    ("win.undo", "<Primary>z", "z"),
];

/// The keys that depart from the table: a preset's, then the person's own.
pub struct Keymap {
    tasks_enabled: bool,
    preset: ShortcutPreset,
    user: Vec<ShortcutOverride>,
}

impl Keymap {
    const fn new() -> Keymap {
        Keymap {
            tasks_enabled: true,
            preset: ShortcutPreset::PenguinMail,
            user: Vec::new(),
        }
    }

    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            tasks_enabled: settings.tasks_enabled,
            preset: settings.shortcut_preset,
            user: settings.shortcuts.clone(),
        }
    }

    pub fn of(preset: ShortcutPreset, user: &[ShortcutOverride]) -> Keymap {
        Keymap {
            tasks_enabled: true,
            preset,
            user: user.to_vec(),
        }
    }

    /// The preset's key for `key`, else the table's.
    fn baseline(&self, key: &Key) -> Cow<'static, str> {
        let preset: &[(&str, &str, &str)] = match self.preset {
            ShortcutPreset::PenguinMail => &[],
            ShortcutPreset::Gmail => GMAIL,
        };
        match preset
            .iter()
            .find(|(action, default, _)| *action == key.action && *default == key.trigger)
        {
            Some((.., trigger)) if editable(key) => Cow::Borrowed(trigger),
            _ => Cow::Borrowed(key.trigger),
        }
    }

    /// Whether this action is available with the current preferences.
    pub fn offers(&self, action: &str) -> bool {
        self.tasks_enabled || !matches!(action, "win.show-tasks" | "win.add-task")
    }

    /// The trigger `key` answers to now.
    pub fn trigger(&self, key: &Key) -> Cow<'static, str> {
        if !self.offers(key.action) {
            return Cow::Borrowed("");
        }
        if editable(key)
            && let Some(own) = self
                .user
                .iter()
                .find(|o| o.action == key.action && o.default == key.trigger)
            // A hand-edited file may name a key GDK does not know.
            && super::names::known(&Chord::parse(&own.trigger).name)
        {
            return Cow::Owned(own.trigger.clone());
        }
        self.baseline(key)
    }

    pub fn preset(&self) -> ShortcutPreset {
        self.preset
    }

    /// The chord `key` answers to, as a sequence answers to its first key.
    pub fn chord_of(&self, key: &Key) -> Chord {
        self.chord(key)
    }

    fn chord(&self, key: &Key) -> Chord {
        match key.place {
            // A sequence answers to the key that starts it.
            Place::Sequence => Chord::parse(key.trigger.split('+').next().unwrap_or("")),
            _ => Chord::parse(&self.trigger(key)),
        }
    }
}

/// Whether the person may move `key`.
pub fn editable(key: &Key) -> bool {
    key.shown
        && !key.action.is_empty()
        && key.argument.is_none()
        && matches!(key.place, Place::Main | Place::Both)
}

/// A trigger taken apart, so `M` and `<Shift>m` compare equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    primary: bool,
    shift: bool,
    alt: bool,
    name: String,
}

impl Chord {
    /// Whether Command (the table's `<Primary>`) is part of it.
    pub fn primary(&self) -> bool {
        self.primary
    }

    pub fn shift(&self) -> bool {
        self.shift
    }

    /// Whether Option (the table's `<Alt>`) is part of it.
    pub fn alt(&self) -> bool {
        self.alt
    }

    /// The key's GDK name, in lower case.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn parse(trigger: &str) -> Chord {
        let (mut primary, mut shift, mut alt) = (false, false, false);
        let mut rest = trigger;
        loop {
            if let (true, r) = strip(rest, "<Primary>") {
                (primary, rest) = (true, r);
            } else if let (true, r) = strip(rest, "<Shift>") {
                (shift, rest) = (true, r);
            } else if let (true, r) = strip(rest, "<Alt>") {
                (alt, rest) = (true, r);
            } else {
                break;
            }
        }
        let mut chars = rest.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_uppercase() => Chord {
                primary,
                shift: true,
                alt,
                name: c.to_lowercase().collect(),
            },
            _ => Chord {
                primary,
                shift,
                alt,
                name: rest.to_string(),
            },
        }
    }

    /// The chord a press records, or `None` for a modifier key alone. `name`
    /// is the key's lower-case keysym name. Shift makes a symbol its own key
    /// ("#" is Shift+3), which the table names without Shift; a letter keeps it.
    pub fn from_key(name: &str, primary: bool, shift: bool, alt: bool) -> Option<Chord> {
        if name.ends_with("_L") || name.ends_with("_R") || name.contains("Lock") {
            return None;
        }
        let types_a_symbol =
            super::names::char_of(name).is_some_and(|c| !c.is_control() && !c.is_alphabetic());
        Some(Chord {
            primary,
            shift: shift && !types_a_symbol,
            alt,
            name: name.to_string(),
        })
    }

    /// GTK's accelerator syntax, as the table writes it.
    pub fn trigger(&self) -> String {
        format!(
            "{}{}{}{}",
            if self.primary { "<Primary>" } else { "" },
            if self.shift { "<Shift>" } else { "" },
            if self.alt { "<Alt>" } else { "" },
            self.name
        )
    }

    /// What a row shows: "Ctrl+Shift+N", "E", "#"; on a Mac the symbols in
    /// the order its menus use, as in "\u{21e7}\u{2318}N".
    pub fn label(&self) -> String {
        let key = match super::names::char_of(&self.name) {
            Some(c) if !c.is_control() => c.to_uppercase().collect(),
            _ => self.name.clone(),
        };
        if cfg!(target_os = "macos") {
            return format!(
                "{}{}{}{key}",
                if self.alt { "\u{2325}" } else { "" },
                if self.shift { "\u{21e7}" } else { "" },
                if self.primary { "\u{2318}" } else { "" },
            );
        }
        format!(
            "{}{}{}{key}",
            if self.primary { "Ctrl+" } else { "" },
            if self.shift { "Shift+" } else { "" },
            if self.alt { "Alt+" } else { "" },
        )
    }
}

/// Why a recorded key cannot go on a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A shortcut that works while you type needs Ctrl or Alt.
    NeedsModifier,
    /// A key other things need: navigation, copy and paste.
    Reserved,
}

impl Refusal {
    pub fn words(self) -> String {
        match self {
            Refusal::NeedsModifier => gettext("This shortcut needs Ctrl or Alt with the key."),
            Refusal::Reserved => gettext("That key is not available for a shortcut."),
        }
    }
}

/// Keys that move around lists and fields, or activate the focused widget.
const NAVIGATION: &[&str] = &[
    "Escape",
    "BackSpace",
    "Tab",
    "ISO_Left_Tab",
    "Return",
    "KP_Enter",
    "space",
    "Up",
    "Down",
    "Left",
    "Right",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
];

/// Whether `key` may answer to `chord`.
pub fn check(key: &Key, chord: &Chord) -> Result<(), Refusal> {
    let modified = chord.primary || chord.alt;
    if !modified && NAVIGATION.contains(&chord.name.as_str()) {
        return Err(Refusal::Reserved);
    }
    // Copy, cut and paste belong to the field that has the focus.
    if chord.primary && !chord.alt && !chord.shift && matches!(chord.name.as_str(), "c" | "x" | "v")
    {
        return Err(Refusal::Reserved);
    }
    if key.letter {
        // A letter key is answered by `Key::pressed`, which takes Control
        // alone, with no Shift beside it, and never Alt.
        let types_a_character = super::names::char_of(&chord.name).is_some_and(|c| !c.is_control());
        return match chord.alt || (chord.primary && chord.shift && types_a_character) {
            true => Err(Refusal::Reserved),
            false => Ok(()),
        };
    }
    let function = chord.name.len() > 1
        && chord.name.starts_with('F')
        && chord.name[1..].chars().all(|c| c.is_ascii_digit());
    match modified || function {
        true => Ok(()),
        false => Err(Refusal::NeedsModifier),
    }
}

/// Which key moves: its action and the key the table gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub action: &'static str,
    pub default: &'static str,
}

pub fn slot_of(key: &Key) -> Slot {
    Slot {
        action: key.action,
        default: key.trigger,
    }
}

pub fn keys_in(preset: ShortcutPreset) -> impl Iterator<Item = &'static Key> {
    lines_for(preset).flat_map(|line| line.keys)
}

pub fn key_of(preset: ShortcutPreset, slot: Slot) -> Option<&'static Key> {
    keys_in(preset).find(|k| editable(k) && slot_of(k) == slot)
}

/// One line of the Preferences page: an action and the keys it answers to.
pub struct Row {
    /// The keys that can move, in the table's order.
    pub slots: Vec<Slot>,
    pub section: String,
    pub title: String,
    /// Each key as a person reads it: "Ctrl+Shift+N", "E", "#".
    pub labels: Vec<String>,
    pub changed: bool,
}

/// Every action with a key that can move, in the order the dialog lists
/// them, with the keys it answers to now.
pub fn rows(map: &Keymap) -> Vec<Row> {
    let mut rows = Vec::new();
    for shortcut in lines_for(map.preset()) {
        let mut actions: Vec<&'static str> = Vec::new();
        for key in shortcut
            .keys
            .iter()
            .filter(|k| editable(k) && map.offers(k.action))
        {
            if !actions.contains(&key.action) {
                actions.push(key.action);
            }
        }
        for action in actions {
            let movable: Vec<&Key> = shortcut
                .keys
                .iter()
                .filter(|k| editable(k) && k.action == action)
                .collect();
            rows.push(Row {
                slots: movable.iter().map(|k| slot_of(k)).collect(),
                section: shortcut.section.title(),
                title: action_title(action).unwrap_or_else(|| (shortcut.description)()),
                labels: movable
                    .iter()
                    .map(|k| match map.trigger(k).is_empty() {
                        true => gettext("Not Set"),
                        false => map.chord(k).label(),
                    })
                    .collect(),
                changed: movable.iter().any(|k| map.trigger(k) != k.trigger),
            });
        }
    }
    rows
}

/// A line of the dialog that holds the keys of two actions, such as next
/// and previous, gives each its own row and name.
fn action_title(action: &str) -> Option<String> {
    Some(match action {
        "win.next-conversation" => gettext("Next conversation"),
        "win.previous-conversation" => gettext("Previous conversation"),
        "win.zoom-in" => gettext("Bigger text"),
        "win.zoom-out" => gettext("Smaller text"),
        _ => return None,
    })
}

/// What recording a key on a slot comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// The list of changes to save.
    Set(Vec<ShortcutOverride>),
    /// Another shortcut answers to the key. `swap` is the list that gives
    /// that shortcut this one's old key, when it can take it.
    Taken {
        by: String,
        swap: Option<Vec<ShortcutOverride>>,
    },
    Refused(Refusal),
}

/// The shortcuts that already answer to `chord` where `key` works, other
/// than ones that run the same action.
fn holders(map: &Keymap, key: &Key, chord: &Chord) -> Vec<&'static Key> {
    let live = |p: Place| {
        (
            matches!(p, Place::Main | Place::Both | Place::List | Place::Page),
            matches!(p, Place::Conversation | Place::Both),
        )
    };
    let (main, conversation) = live(key.place);
    let live_with_sequences = |p: Place| match p {
        Place::Sequence => (true, false),
        p => live(p),
    };
    keys_in(map.preset())
        .filter(|other| {
            let (m, c) = live_with_sequences(other.place);
            (main && m || conversation && c)
                && !(other.action == key.action && other.argument == key.argument)
                && !(key.place == Place::Sequence && other.place == Place::Sequence)
                && !chord.name.is_empty()
                && map.chord(other) == *chord
        })
        .collect()
}

fn line_of(preset: ShortcutPreset, key: &Key) -> String {
    lines_for(preset)
        .find(|s| s.keys.iter().any(|k| std::ptr::eq(k, key)))
        .map_or_else(String::new, |s| (s.description)())
}

/// `user` with `key` moved to `chord`. A key back on the one it started
/// with leaves the list.
fn assigned(
    preset: ShortcutPreset,
    user: &[ShortcutOverride],
    key: &Key,
    chord: &Chord,
) -> Vec<ShortcutOverride> {
    let slot = slot_of(key);
    let mut list: Vec<ShortcutOverride> = user
        .iter()
        .filter(|o| (o.action.as_str(), o.default.as_str()) != (slot.action, slot.default))
        .cloned()
        .collect();
    if Keymap::of(preset, &[]).chord(key) != *chord {
        list.push(ShortcutOverride {
            action: slot.action.into(),
            default: slot.default.into(),
            trigger: chord.trigger(),
        });
    }
    list
}

/// The list without the changes for `slots`, which puts them back on the
/// preset's keys or the table's.
pub fn reset(user: &[ShortcutOverride], slots: &[Slot]) -> Vec<ShortcutOverride> {
    user.iter()
        .filter(|o| {
            !slots
                .iter()
                .any(|s| (o.action.as_str(), o.default.as_str()) == (s.action, s.default))
        })
        .cloned()
        .collect()
}

/// Works out what recording `chord` for an action with these `slots` does.
/// The key goes to the slot that suits it: a plain key to a single-key
/// slot, one with Ctrl or Alt to a chord slot, so the other key stays.
pub fn plan(
    preset: ShortcutPreset,
    user: &[ShortcutOverride],
    slots: &[Slot],
    chord: &Chord,
) -> Option<Plan> {
    let plain = !chord.primary && !chord.alt;
    let mut keys: Vec<&'static Key> = slots.iter().filter_map(|s| key_of(preset, *s)).collect();
    keys.sort_by_key(|k| k.letter != plain);
    let key = *keys
        .iter()
        .find(|k| check(k, chord).is_ok())
        .or(keys.first())?;
    if let Err(refusal) = check(key, chord) {
        return Some(Plan::Refused(refusal));
    }
    let map = Keymap::of(preset, user);
    let found = holders(&map, key, chord);
    let Some(&holder) = found.first() else {
        return Some(Plan::Set(assigned(preset, user, key, chord)));
    };
    let mine = map.chord(key);
    let swap = (found.len() == 1 && editable(holder) && check(holder, &mine).is_ok())
        .then(|| {
            let moved = assigned(preset, user, key, chord);
            let swapped = assigned(preset, &moved, holder, &mine);
            let after = Keymap::of(preset, &swapped);
            (holders(&after, holder, &mine).is_empty() && holders(&after, key, chord).is_empty())
                .then_some(swapped)
        })
        .flatten();
    Some(Plan::Taken {
        by: line_of(preset, holder),
        swap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key of the biggest set, which holds the default one's.
    fn keys() -> impl Iterator<Item = &'static Key> {
        keys_in(ShortcutPreset::Gmail)
    }

    fn slot(action: &str, default: &str) -> Slot {
        let key = keys()
            .find(|k| k.action == action && k.trigger == default && editable(k))
            .unwrap_or_else(|| panic!("no movable key {action} {default}"));
        slot_of(key)
    }

    /// How the primary key reads on this platform.
    /// The label a chord with these modifiers reads as on this platform.
    fn labelled(primary: bool, shift: bool, alt: bool, key: &str) -> String {
        if cfg!(target_os = "macos") {
            format!(
                "{}{}{}{key}",
                if alt { "\u{2325}" } else { "" },
                if shift { "\u{21e7}" } else { "" },
                if primary { "\u{2318}" } else { "" },
            )
        } else {
            format!(
                "{}{}{}{key}",
                if primary { "Ctrl+" } else { "" },
                if shift { "Shift+" } else { "" },
                if alt { "Alt+" } else { "" },
            )
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_label_uses_the_menu_symbols_in_the_menus_order() {
        assert_eq!(chord("<Primary><Shift>n").label(), "\u{21e7}\u{2318}N");
        assert_eq!(chord("<Primary><Alt>f").label(), "\u{2325}\u{2318}F");
        assert_eq!(chord("e").label(), "E");
    }

    fn chord(trigger: &str) -> Chord {
        Chord::parse(trigger)
    }

    fn own(action: &str, default: &str, trigger: &str) -> ShortcutOverride {
        ShortcutOverride {
            action: action.into(),
            default: default.into(),
            trigger: trigger.into(),
        }
    }

    fn trigger_of(map: &Keymap, action: &str, default: &str) -> String {
        let key = keys()
            .find(|k| k.action == action && k.trigger == default && editable(k))
            .unwrap();
        map.trigger(key).into_owned()
    }

    #[test]
    fn a_changed_key_replaces_the_one_the_table_gives() {
        let map = Keymap::of(ShortcutPreset::PenguinMail, &[own("win.archive", "e", "y")]);
        assert_eq!(trigger_of(&map, "win.archive", "e"), "y");
        assert_eq!(
            trigger_of(&map, "win.archive", "<Primary><Alt>a"),
            "<Primary><Alt>a"
        );
        assert_eq!(trigger_of(&map, "win.reply", "r"), "r");
    }

    #[test]
    fn a_key_only_the_toolkit_knows_works_as_a_shortcut_once_it_is_installed() {
        use super::super::names::{Toolkit, use_toolkit};
        let saved = [own("win.archive", "e", "KP_Add")];
        assert_eq!(
            trigger_of(&Keymap::of(ShortcutPreset::PenguinMail, &saved), "win.archive", "e"),
            "e"
        );
        use_toolkit(Toolkit {
            known: |name| name == "KP_Add",
            char_of: |name| (name == "KP_Add").then_some('+'),
        });
        assert_eq!(
            trigger_of(&Keymap::of(ShortcutPreset::PenguinMail, &saved), "win.archive", "e"),
            "KP_Add"
        );
        // Shift does not stay on a key that types a symbol, as in GDK.
        let chord = Chord::from_key("KP_Add", false, true, false).unwrap();
        assert_eq!(chord.trigger(), "KP_Add");
    }

    #[test]
    fn an_entry_for_a_key_the_table_lacks_changes_nothing() {
        let map = Keymap::of(
            ShortcutPreset::PenguinMail,
            &[
                own("win.nope", "e", "y"),
                own("win.archive", "e", "NoSuchKeyName"),
            ],
        );
        assert_eq!(trigger_of(&map, "win.archive", "e"), "e");
    }

    #[test]
    fn a_key_with_an_argument_or_in_the_composer_cannot_move() {
        assert!(
            keys()
                .filter(|k| !k.action.is_empty() && k.argument.is_some())
                .all(|k| !editable(k))
        );
        assert!(
            keys()
                .filter(|k| k.place == Place::Composer)
                .all(|k| !editable(k))
        );
        assert!(
            keys()
                .filter(|k| k.place == Place::Calendar)
                .all(|k| !editable(k))
        );
        assert!(keys().filter(|k| !k.shown).all(|k| !editable(k)));
    }

    #[test]
    fn no_two_movable_keys_share_a_slot() {
        let mut seen: Vec<Slot> = Vec::new();
        for key in keys().filter(|k| editable(k)) {
            assert!(!seen.contains(&slot_of(key)), "{} twice", key.trigger);
            seen.push(slot_of(key));
        }
    }

    #[test]
    fn a_trigger_compares_equal_however_it_is_spelled() {
        assert_eq!(chord("M"), chord("<Shift>m"));
        assert_eq!(chord("<Shift><Primary>n"), chord("<Primary><Shift>n"));
        assert_eq!(chord("<Primary><Shift>n").trigger(), "<Primary><Shift>n");
        assert_ne!(chord("m"), chord("<Shift>m"));
    }

    #[test]
    fn a_press_records_the_key_the_table_would_name() {
        let press = |name: &str, primary, shift| {
            Chord::from_key(name, primary, shift, false).map(|c| c.trigger())
        };
        assert_eq!(press("e", false, false).as_deref(), Some("e"));
        assert_eq!(press("m", false, true).as_deref(), Some("<Shift>m"));
        assert_eq!(
            press("numbersign", false, true).as_deref(),
            Some("numbersign")
        );
        assert_eq!(press("n", true, false).as_deref(), Some("<Primary>n"));
        assert_eq!(press("Shift_L", false, true), None);
        assert_eq!(press("Caps_Lock", false, false), None);
    }

    #[test]
    fn keys_that_navigate_or_copy_are_refused() {
        let archive = keys()
            .find(|k| k.action == "win.archive" && k.trigger == "e")
            .unwrap();
        let print = keys().find(|k| k.action == "win.print").unwrap();
        for bare in ["space", "Return", "Up", "Tab", "Escape"] {
            assert_eq!(
                check(archive, &chord(bare)),
                Err(Refusal::Reserved),
                "{bare}"
            );
        }
        assert_eq!(check(print, &chord("<Primary>c")), Err(Refusal::Reserved));
        assert_eq!(check(print, &chord("<Primary>v")), Err(Refusal::Reserved));
        assert_eq!(check(archive, &chord("<Alt>y")), Err(Refusal::Reserved));
    }

    #[test]
    fn a_key_that_works_while_typing_needs_ctrl_or_alt() {
        let print = keys().find(|k| k.action == "win.print").unwrap();
        assert_eq!(check(print, &chord("p")), Err(Refusal::NeedsModifier));
        assert_eq!(
            check(print, &chord("<Shift>p")),
            Err(Refusal::NeedsModifier)
        );
        assert_eq!(check(print, &chord("<Alt>p")), Ok(()));
        assert_eq!(check(print, &chord("<Primary><Shift>p")), Ok(()));
        assert_eq!(check(print, &chord("F7")), Ok(()));
        let archive = keys()
            .find(|k| k.action == "win.archive" && k.trigger == "e")
            .unwrap();
        assert_eq!(check(archive, &chord("y")), Ok(()));
        assert_eq!(check(archive, &chord("<Primary>y")), Ok(()));
        assert_eq!(
            check(archive, &chord("<Primary><Shift>y")),
            Err(Refusal::Reserved)
        );
        assert_eq!(check(archive, &chord("Delete")), Ok(()));
    }

    #[test]
    fn a_free_key_is_set_and_the_default_leaves_the_list() {
        let archive = slot("win.archive", "e");
        let plan = |user: &[ShortcutOverride], to: &str| {
            plan(ShortcutPreset::PenguinMail, user, &[archive], &chord(to))
        };
        let moved = vec![own("win.archive", "e", "y")];
        assert_eq!(plan(&[], "y"), Some(Plan::Set(moved.clone())));
        assert_eq!(plan(&moved, "e"), Some(Plan::Set(vec![])));
        assert_eq!(reset(&moved, &[archive]), vec![]);
    }

    #[test]
    fn a_taken_key_names_the_shortcut_and_offers_a_swap() {
        let archive = slot("win.archive", "e");
        let planned = plan(ShortcutPreset::PenguinMail, &[], &[archive], &chord("r")).unwrap();
        let Plan::Taken { by, swap } = planned else {
            panic!("r is Reply's")
        };
        assert_eq!(by, "Reply");
        let swap = swap.expect("Reply can take e");
        let map = Keymap::of(ShortcutPreset::PenguinMail, &swap);
        assert_eq!(trigger_of(&map, "win.archive", "e"), "r");
        assert_eq!(trigger_of(&map, "win.reply", "r"), "e");
    }

    #[test]
    fn a_key_fixed_in_the_list_cannot_be_swapped_away() {
        let archive = slot("win.archive", "e");
        // The thread list opens its menu on this key, and cannot change.
        let planned = plan(
            ShortcutPreset::PenguinMail,
            &[],
            &[archive],
            &chord(crate::shortcuts::MENU_KEYS[0]),
        )
        .unwrap();
        assert!(
            matches!(planned, Plan::Taken { swap: None, .. }),
            "{planned:?}"
        );
    }

    #[test]
    fn the_same_action_on_two_keys_is_no_collision() {
        let map = Keymap::of(ShortcutPreset::PenguinMail, &[]);
        let find = |action: &str, default: &str| {
            keys()
                .find(|k| k.action == action && k.trigger == default)
                .unwrap()
        };
        let taken = chord("<Primary><Alt>a");
        assert!(holders(&map, find("win.archive", "e"), &taken).is_empty());
        assert_eq!(holders(&map, find("win.reply", "r"), &taken).len(), 1);
    }

    #[test]
    fn a_key_reads_the_way_a_person_says_it() {
        assert_eq!(
            chord("<Primary><Shift>n").label(),
            labelled(true, true, false, "N")
        );
        assert_eq!(chord("e").label(), "E");
        assert_eq!(chord("numbersign").label(), "#");
        assert_eq!(
            chord("<Primary><Alt>f").label(),
            labelled(true, false, true, "F")
        );
        assert_eq!(chord("Delete").label(), "Delete");
    }

    #[test]
    fn a_calendar_letter_does_not_block_a_mail_letter() {
        // The calendar's `m` answers only while the calendar shows.
        let mute = slot("win.mute", "<Shift>m");
        let planned = plan(ShortcutPreset::PenguinMail, &[], &[mute], &chord("m")).unwrap();
        assert!(matches!(planned, Plan::Set(_)), "{planned:?}");
    }

    #[test]
    fn the_gmail_preset_moves_only_keys_the_table_has_without_collisions() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        for (action, default, trigger) in GMAIL {
            let key = keys()
                .find(|k| k.action == *action && k.trigger == *default && editable(k))
                .unwrap_or_else(|| panic!("the table has no {action} on {default}"));
            assert_eq!(map.trigger(key), *trigger);
            if !trigger.is_empty() {
                assert_eq!(check(key, &chord(trigger)), Ok(()), "{action}");
            }
            assert!(holders(&map, key, &chord(trigger)).is_empty(), "{action}");
        }
        assert_eq!(trigger_of(&map, "win.compose", "c"), "c");
        assert_eq!(trigger_of(&map, "win.toggle-read", "u"), "");
    }

    #[test]
    fn gmails_own_keys_name_actions_and_collide_with_nothing() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        for key in keys_in(ShortcutPreset::Gmail) {
            let mine = map.chord(key);
            if mine.name.is_empty() {
                continue;
            }
            // A key may share a chord only with itself or its own action, and
            // a sequence's first key counts as the key that starts it.
            let clash: Vec<&Key> = holders(&map, key, &mine);
            assert!(
                clash.is_empty(),
                "{} {} clashes with {}",
                key.action,
                key.trigger,
                clash
                    .iter()
                    .map(|k| k.trigger)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let gmail = |trigger: &str| {
            keys_in(ShortcutPreset::Gmail)
                .find(|k| k.trigger == trigger)
                .map(|k| (k.action, k.argument))
        };
        use super::super::Argument::Text;
        assert_eq!(gmail("o"), Some(("win.open-focused", None)));
        assert_eq!(gmail("x"), Some(("win.select-focused", None)));
        assert_eq!(gmail("<Shift>i"), Some(("win.mark-read", None)));
        assert_eq!(gmail("<Shift>u"), Some(("win.mark-unread", None)));
        assert_eq!(gmail("g+i"), Some(("win.go-to", Some(Text("inbox")))));
        assert_eq!(gmail("g+a"), Some(("win.go-to", Some(Text("all-mail")))));
        // None of them exists in the default set.
        let default: Vec<&str> = keys_in(ShortcutPreset::PenguinMail)
            .map(|k| k.action)
            .collect();
        for action in [
            "win.open-focused",
            "win.mark-read",
            "win.back-to-list",
            "win.go-to",
        ] {
            assert!(!default.contains(&action), "{action}");
        }
    }

    #[test]
    fn a_key_that_starts_a_sequence_is_taken() {
        let archive = slot("win.archive", "e");
        let planned = plan(ShortcutPreset::Gmail, &[], &[archive], &chord("g")).unwrap();
        assert!(
            matches!(planned, Plan::Taken { swap: None, .. }),
            "{planned:?}"
        );
        // The default set has no sequence, so g is free there.
        let planned = plan(ShortcutPreset::PenguinMail, &[], &[archive], &chord("g")).unwrap();
        assert!(matches!(planned, Plan::Set(_)), "{planned:?}");
    }

    #[test]
    fn a_person_s_key_beats_the_preset() {
        let map = Keymap::of(
            ShortcutPreset::Gmail,
            &[own("win.mute", "<Shift>m", "<Primary><Alt>m")],
        );
        assert_eq!(trigger_of(&map, "win.mute", "<Shift>m"), "<Primary><Alt>m");
        assert_eq!(
            trigger_of(
                &Keymap::of(ShortcutPreset::Gmail, &[]),
                "win.mute",
                "<Shift>m"
            ),
            "m"
        );
        // Back to the preset's key, not the table's, leaves the list.
        let gmail_mute = slot("win.mute", "<Shift>m");
        assert_eq!(
            plan(ShortcutPreset::Gmail, &map.user, &[gmail_mute], &chord("m")),
            Some(Plan::Set(vec![]))
        );
    }

    #[test]
    fn an_action_with_two_keys_is_one_row_and_a_new_key_goes_to_the_slot_that_suits_it() {
        let map = Keymap::of(ShortcutPreset::PenguinMail, &[own("win.archive", "e", "y")]);
        let rows = rows(&map);
        let archive: Vec<&Row> = rows.iter().filter(|r| r.title == "Archive").collect();
        assert_eq!(archive.len(), 1);
        assert_eq!(
            archive[0].labels,
            [labelled(true, false, true, "A"), "Y".to_string()]
        );
        assert!(archive[0].changed);
        let check: Vec<&Row> = rows
            .iter()
            .filter(|r| r.title == "Check for mail")
            .collect();
        assert_eq!(check.len(), 1);
        assert_eq!(
            check[0].labels,
            [labelled(true, true, false, "N"), "F5".to_string()]
        );
        assert!(!check[0].changed);
        // A plain key replaces the single key; a chord replaces the chord.
        let slots = &archive[0].slots;
        let user = &map.user;
        let Some(Plan::Set(plain)) = plan(ShortcutPreset::PenguinMail, user, slots, &chord("z"))
        else {
            panic!("z is free")
        };
        assert_eq!(plain, [own("win.archive", "e", "z")]);
        let Some(Plan::Set(chorded)) = plan(
            ShortcutPreset::PenguinMail,
            user,
            slots,
            &chord("<Primary><Alt>y"),
        ) else {
            panic!("Ctrl+Alt+Y is free")
        };
        assert_eq!(chorded.len(), 2);
        assert!(chorded.contains(&own("win.archive", "e", "y")));
        assert!(chorded.contains(&own("win.archive", "<Primary><Alt>a", "<Primary><Alt>y")));
        assert!(reset(&chorded, slots).is_empty());
    }

    #[test]
    fn rows_follow_the_dialog_and_name_each_action() {
        let rows = rows(&Keymap::of(ShortcutPreset::PenguinMail, &[]));
        assert!(rows.iter().any(|r| r.title == "Next conversation"));
        assert!(rows.iter().any(|r| r.title == "Previous conversation"));
        assert_eq!(rows.first().unwrap().section, "Reading");
        assert!(rows.iter().all(|r| !r.labels.is_empty()));
        assert!(!rows.iter().any(|r| r.title == "Go to Inbox"));
        let gmail = super::rows(&Keymap::of(ShortcutPreset::Gmail, &[]));
        let unread = gmail.iter().find(|r| r.title == "Mark as unread").unwrap();
        assert_eq!(unread.labels, [labelled(false, true, false, "U")]);
        assert!(
            !gmail.iter().any(|r| r.title == "Go to Inbox"),
            "sequences cannot move"
        );
        let toggle = gmail
            .iter()
            .find(|r| r.title == "Mark read or unread")
            .unwrap();
        assert_eq!(
            toggle.labels,
            [labelled(true, true, false, "U"), "Not Set".to_string()]
        );
    }
}
