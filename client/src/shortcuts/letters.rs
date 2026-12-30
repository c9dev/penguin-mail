//! The policy of the single-letter keys and two-key sequences, and which
//! window actions give way while the calendar or the contacts show. It
//! reads the table and the recorded keys; the app that draws the windows
//! says what was pressed.

use std::time::{Duration, Instant};

use super::edit::{Chord, Keymap};
use super::mac::{self, Press};
use super::{Key, Place, lines_for};
use crate::settings::{ShortcutPreset, Space};

/// What a letter press does to a pending two-key sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The press finished a sequence: run this key's action.
    Fire(&'static Key),
    /// The press started one; wait for the next key.
    Wait,
    /// Nothing to do with a sequence: handle the press as a letter.
    Pass,
}

/// How long a sequence waits for its second key.
pub const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(1500);

/// Moves a two-key sequence along. `pending` is when the first key came,
/// and the answer's second part is what to remember for the next press.
/// Only Gmail's preset has sequences, and none starts while `typing`, the
/// same give-way as every letter key. `pressed` says whether the press is
/// the key a half of a sequence names, in the toolkit's own terms.
///
/// shortcut: a sequence is two keys with nothing between, not a general
/// chord engine; a third key, or a key that is not the second, drops it.
pub fn sequence_step(
    preset: ShortcutPreset,
    pending: Option<Instant>,
    now: Instant,
    typing: bool,
    pressed: impl Fn(&Key, &str) -> bool,
) -> (Step, Option<Instant>) {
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
        && let Some(done) = sequences().find(|k| pressed(k, halves(k).1))
    {
        return (Step::Fire(done), None);
    }
    match sequences().any(|k| pressed(k, halves(k).0)) {
        true => (Step::Wait, Some(now)),
        false => (Step::Pass, None),
    }
}

/// The chord a Mac press types, for matching against the table.
pub fn chord_of(press: &Press) -> Option<Chord> {
    mac::chord_of(press)
}

/// The letter key `chord` is under `map`: a single key that gives way to
/// typing, as the keys the person recorded or the preset gives.
pub fn letter_in(map: &Keymap, chord: &Chord) -> Option<&'static Key> {
    lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| key.letter && key.place == Place::Main && map.chord_of(key) == *chord)
}

/// What a Mac key press does in the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Letter {
    /// Run this key's action.
    Run(&'static Key),
    /// The first key of a sequence: wait for the second.
    Wait,
    /// Nothing the table knows.
    None,
}

/// What `press` does under `map`, after `pending`: a sequence fires or
/// waits, or the press is a letter key. Nothing happens while `typing`,
/// whatever the key.
pub fn press_in(
    map: &Keymap,
    pending: Option<Instant>,
    now: Instant,
    press: &Press,
    typing: bool,
) -> (Letter, Option<Instant>) {
    let Some(chord) = chord_of(press) else {
        return (Letter::None, None);
    };
    let (step, pending) = sequence_step(map.preset(), pending, now, typing, |_, half| {
        Chord::parse(half) == chord
    });
    match step {
        Step::Fire(key) => (Letter::Run(key), pending),
        Step::Wait => (Letter::Wait, pending),
        Step::Pass if typing => (Letter::None, pending),
        Step::Pass => match letter_in(map, &chord) {
            Some(key) => (Letter::Run(key), pending),
            None => (Letter::None, pending),
        },
    }
}

/// The window actions a conversation's keys and menus reach, by name: the
/// names of the GTK window's `VIEW_ACTIONS`, which a test there keeps in
/// step.
pub const VIEW_ACTION_NAMES: &[&str] = &[
    "lock",
    "customize-toolbar",
    "customize-mailboxes",
    "reply",
    "reply-all",
    "forward",
    "archive",
    "trash",
    "junk",
    "toggle-star",
    "toggle-read",
    "mark-read",
    "mark-unread",
    "add-task",
    "find",
    "print",
    "view-source",
    "export",
    "create-rule",
    "unsubscribe",
    "block-sender",
    "always-load-images",
];

/// What a main window action does while one space shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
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
pub const MAIL_ONLY: &[&str] = &[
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
pub fn route(space: Space, name: &str) -> Route {
    // Locking works from every space.
    if name == "lock" {
        return Route::Run;
    }
    match space {
        Space::Mail => Route::Run,
        Space::Calendar if matches!(name, "customize-toolbar" | "customize-mailboxes") => {
            Route::Run
        }
        Space::Calendar if matches!(name, "find" | "search") => Route::Calendar,
        Space::Calendar if MAIL_ONLY.contains(&name) || VIEW_ACTION_NAMES.contains(&name) => {
            Route::Skip
        }
        Space::Calendar => Route::Run,
        Space::Tasks if matches!(name, "customize-toolbar" | "customize-mailboxes") => Route::Run,
        Space::Tasks if matches!(name, "find" | "search") => Route::Tasks,
        Space::Tasks if MAIL_ONLY.contains(&name) || VIEW_ACTION_NAMES.contains(&name) => {
            Route::Skip
        }
        Space::Tasks => Route::Run,
        Space::Contacts if matches!(name, "customize-toolbar" | "customize-mailboxes") => {
            Route::Run
        }
        Space::Contacts if matches!(name, "find" | "search") => Route::Contacts,
        Space::Contacts if MAIL_ONLY.contains(&name) || VIEW_ACTION_NAMES.contains(&name) => {
            Route::Skip
        }
        Space::Contacts => Route::Run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ShortcutPreset;

    fn press(key_code: u16, characters: &str) -> Press {
        Press {
            key_code,
            characters: characters.into(),
            command: false,
            shift: false,
            option: false,
            control: false,
        }
    }

    fn action(letter: Letter) -> Option<(&'static str, Option<super::super::Argument>)> {
        match letter {
            Letter::Run(key) => Some((key.action, key.argument)),
            _ => None,
        }
    }

    #[test]
    fn a_letter_gives_way_while_typing() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        let now = Instant::now();
        let (typed, _) = press_in(&map, None, now, &press(14, "e"), true);
        assert_eq!(typed, Letter::None);
        let (asked, _) = press_in(&map, None, now, &press(14, "e"), false);
        assert_eq!(action(asked).map(|(name, _)| name), Some("win.archive"));
    }

    #[test]
    fn g_then_i_goes_to_the_inbox() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        let now = Instant::now();
        let (first, pending) = press_in(&map, None, now, &press(5, "g"), false);
        assert_eq!(first, Letter::Wait);
        let (second, pending) = press_in(
            &map,
            pending,
            now + Duration::from_millis(300),
            &press(34, "i"),
            false,
        );
        let (name, argument) = action(second).expect("the sequence fires");
        assert_eq!(name, "win.go-to");
        assert_eq!(argument, Some(super::super::Argument::Text("inbox")));
        assert_eq!(pending, None);
    }

    #[test]
    fn a_late_second_key_is_a_letter_of_its_own() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        let now = Instant::now();
        let (_, pending) = press_in(&map, None, now, &press(5, "g"), false);
        let late = now + SEQUENCE_TIMEOUT + Duration::from_millis(1);
        let (second, _) = press_in(&map, pending, late, &press(34, "i"), false);
        assert_ne!(action(second).map(|(name, _)| name), Some("win.go-to"));
    }

    #[test]
    fn a_shifted_symbol_is_its_own_key() {
        let map = Keymap::of(ShortcutPreset::Gmail, &[]);
        let found = Press {
            shift: true,
            ..press(20, "#")
        };
        let (trash, _) = press_in(&map, None, Instant::now(), &found, false);
        assert_eq!(action(trash).map(|(name, _)| name), Some("win.trash"));
    }

    #[test]
    fn the_calendar_hides_what_acts_on_mail() {
        assert_eq!(route(Space::Mail, "archive"), Route::Run);
        assert_eq!(route(Space::Calendar, "archive"), Route::Skip);
        assert_eq!(route(Space::Calendar, "undo"), Route::Skip);
        assert_eq!(route(Space::Calendar, "find"), Route::Calendar);
        assert_eq!(route(Space::Contacts, "search"), Route::Contacts);
        assert_eq!(route(Space::Tasks, "search"), Route::Tasks);
        assert_eq!(route(Space::Tasks, "archive"), Route::Skip);
        assert_eq!(route(Space::Calendar, "customize-mailboxes"), Route::Run);
    }
}
