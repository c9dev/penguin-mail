//! The policy of the single-letter keys and two-key sequences, and which
//! window actions give way while the calendar or the contacts show. It
//! reads the table and the recorded keys; the app that draws the windows
//! says what was pressed.

use std::time::{Duration, Instant};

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

/// The window actions a conversation's keys and menus reach, by name: the
/// names of the GTK window's `VIEW_ACTIONS`, which a test there keeps in
/// step.
pub const VIEW_ACTION_NAMES: &[&str] = &[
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
