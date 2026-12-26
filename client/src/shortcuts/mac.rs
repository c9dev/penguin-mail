//! A Mac key press as a recording for the Keyboard pane.

use super::edit::{Chord, Keymap};
use super::names;
use super::{Place, lines_for};
use crate::calendar::drag::{GridKey, grid_key_of};
use crate::calendar::spaces::{CalendarKey, calendar_key};

/// A key press as AppKit reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
    /// The virtual key code, which names a key whatever the layout.
    pub key_code: u16,
    /// What the key types with no modifier but Shift applied, as AppKit's
    /// `charactersIgnoringModifiers` gives it.
    pub characters: String,
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

/// What a press means to the pane that is recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recording {
    /// A plain Escape stops recording.
    Cancel,
    /// A plain Backspace puts the key back.
    Restore,
    Chord(Chord),
}

/// What recording `press` does, or `None` for a press that records
/// nothing, such as a modifier alone. Command is the table's `<Primary>`
/// and Option is `<Alt>`; Control is treated as GTK's Control, which on a
/// Mac the table also reads as `<Primary>` only through Command, so a
/// press with Control records nothing.
pub fn recording(press: &Press) -> Option<Recording> {
    if press.control {
        return None;
    }
    let name = key_name(press)?;
    let plain = !press.command && !press.shift && !press.option;
    match (name.as_str(), plain) {
        ("Escape", true) => return Some(Recording::Cancel),
        ("BackSpace", true) => return Some(Recording::Restore),
        _ => {}
    }
    Chord::from_key(&name, press.command, press.shift, press.option).map(Recording::Chord)
}

/// The chord a press types, whatever a recording would make of it: the
/// same key a recording of it would write down. A press with Control is
/// no chord the table has.
pub fn chord_of(press: &Press) -> Option<Chord> {
    if press.control {
        return None;
    }
    let name = key_name(press)?;
    Chord::from_key(&name, press.command, press.shift, press.option)
}

/// The calendar's own key a press stands for under `map`, if any. The
/// letters give way while a field has the focus, as mail's do, and the
/// chords answer anywhere on the calendar page.
pub fn calendar_press(map: &Keymap, press: &Press, typing: bool) -> Option<CalendarKey> {
    if typing {
        return None;
    }
    let found = calendar_key_of(map, press);
    // The key a Mac calls Delete types BackSpace, which the table does not
    // bind on the calendar: it binds Delete, the forward-delete key. A plain
    // BackSpace stands for it here, unless the person bound BackSpace.
    if found.is_none() && press.key_code == BACKSPACE && !press.command && !press.shift && !press.option
    {
        let forward = Press {
            key_code: FORWARD_DELETE,
            characters: String::new(),
            ..press.clone()
        };
        return calendar_key_of(map, &forward).filter(|key| *key == CalendarKey::Delete);
    }
    found
}

/// The Mac key codes of the key above Return and of forward delete.
const BACKSPACE: u16 = 51;
const FORWARD_DELETE: u16 = 117;

fn calendar_key_of(map: &Keymap, press: &Press) -> Option<CalendarKey> {
    let chord = chord_of(press)?;
    let key = lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| key.place == Place::Calendar && map.chord_of(key) == chord)?;
    calendar_key(key.trigger)
}

/// What a press does to the event the time grid has focused, if it is one
/// of the grid's own keys.
pub fn grid_press(map: &Keymap, press: &Press) -> Option<GridKey> {
    let chord = chord_of(press)?;
    let key = lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| key.place == Place::CalendarGrid && map.chord_of(key) == chord)?;
    grid_key_of(key.trigger)
}

/// GDK's name for the key `press` is.
fn key_name(press: &Press) -> Option<String> {
    match names::named_by_code(press.key_code) {
        Some(name) => Some(name),
        None => {
            let mut chars = press.characters.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            symbol_name(c.to_lowercase().next().unwrap_or(c))
        }
    }
}

/// GDK's name for the key that types `c`.
fn symbol_name(c: char) -> Option<String> {
    if c.is_ascii_lowercase() || c.is_ascii_digit() {
        return Some(c.to_string());
    }
    names::all().find(|name| names::char_of(name) == Some(c))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn trigger(recording: Option<Recording>) -> Option<String> {
        match recording? {
            Recording::Chord(chord) => Some(chord.trigger()),
            _ => None,
        }
    }

    #[test]
    fn the_macs_delete_key_deletes_an_event() {
        let map = Keymap::of(crate::settings::ShortcutPreset::PenguinMail, &[]);
        // The key above Return types BackSpace; the forward-delete key, Delete.
        assert_eq!(
            calendar_press(&map, &press(51, "\u{7f}"), false),
            Some(CalendarKey::Delete)
        );
        assert_eq!(
            calendar_press(&map, &press(117, "\u{f728}"), false),
            Some(CalendarKey::Delete)
        );
        assert_eq!(calendar_press(&map, &press(51, "\u{7f}"), true), None);
        let shifted = Press {
            shift: true,
            ..press(51, "\u{7f}")
        };
        assert_eq!(calendar_press(&map, &shifted, false), None);
    }

    #[test]
    fn a_mac_command_shift_n_records_primary_shift_n() {
        let found = Press {
            command: true,
            shift: true,
            ..press(45, "n")
        };
        assert_eq!(
            trigger(recording(&found)).as_deref(),
            Some("<Primary><Shift>n")
        );
    }

    #[test]
    fn a_mac_shift_3_records_the_number_sign_without_shift() {
        let found = Press {
            shift: true,
            ..press(20, "#")
        };
        assert_eq!(trigger(recording(&found)).as_deref(), Some("numbersign"));
    }

    #[test]
    fn plain_escape_cancels_and_plain_backspace_restores() {
        assert_eq!(recording(&press(53, "\u{1b}")), Some(Recording::Cancel));
        assert_eq!(recording(&press(51, "\u{7f}")), Some(Recording::Restore));
        let with_command = Press {
            command: true,
            ..press(53, "\u{1b}")
        };
        assert!(matches!(
            recording(&with_command),
            Some(Recording::Chord(_))
        ));
    }

    #[test]
    fn a_mac_arrow_records_its_gtk_name() {
        let found = Press {
            command: true,
            ..press(123, "\u{f702}")
        };
        assert_eq!(trigger(recording(&found)).as_deref(), Some("<Primary>Left"));
    }

    #[test]
    fn a_press_with_control_records_nothing() {
        let found = Press {
            control: true,
            ..press(14, "e")
        };
        assert_eq!(recording(&found), None);
    }

    #[test]
    fn a_key_with_no_name_records_nothing() {
        assert_eq!(recording(&press(0, "")), None);
    }

    #[test]
    fn t_is_today_and_gives_way_while_typing() {
        let map = Keymap::of(crate::settings::ShortcutPreset::PenguinMail, &[]);
        let t = press(17, "t");
        assert_eq!(calendar_press(&map, &t, false), Some(CalendarKey::Today));
        assert_eq!(calendar_press(&map, &t, true), None);
        assert_eq!(calendar_press(&map, &press(14, "e"), false), None);
    }

    #[test]
    fn command_r_refreshes_and_a_letter_with_option_does_not() {
        let map = Keymap::of(crate::settings::ShortcutPreset::PenguinMail, &[]);
        let refresh = Press {
            command: true,
            ..press(15, "r")
        };
        assert_eq!(
            calendar_press(&map, &refresh, false),
            Some(CalendarKey::Refresh)
        );
        let option_t = Press {
            option: true,
            ..press(17, "t")
        };
        assert_eq!(calendar_press(&map, &option_t, false), None);
    }

    #[test]
    fn the_grid_keys_are_shift_with_the_arrows() {
        let map = Keymap::of(crate::settings::ShortcutPreset::PenguinMail, &[]);
        let up = Press {
            shift: true,
            ..press(126, "")
        };
        assert_eq!(grid_press(&map, &up), Some(GridKey::Move(-1)));
        let end_down = Press {
            shift: true,
            option: true,
            ..press(125, "")
        };
        assert_eq!(grid_press(&map, &end_down), Some(GridKey::End(1)));
        assert_eq!(grid_press(&map, &press(126, "")), None);
    }
}
