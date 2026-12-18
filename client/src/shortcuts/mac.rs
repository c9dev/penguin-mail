//! A Mac key press as a recording for the Keyboard pane.

use super::edit::Chord;
use super::names;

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
}
