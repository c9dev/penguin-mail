//! The Keyboard Shortcuts page's keys: the table and its editing live in
//! `mailrs_client::shortcuts::edit`; this adapts a GDK press to a chord.

use gtk::gdk;
pub(crate) use mailrs_client::shortcuts::edit::*;

use crate::ui::PRIMARY;

/// The chord a press records, or `None` for a modifier key alone.
pub(crate) fn chord_from_press(key: gdk::Key, modifiers: gdk::ModifierType) -> Option<Chord> {
    let lower = key.to_lower();
    let name = lower.name()?.to_string();
    Chord::from_key(
        &name,
        modifiers.contains(PRIMARY),
        modifiers.contains(gdk::ModifierType::SHIFT_MASK),
        modifiers.contains(gdk::ModifierType::ALT_MASK),
    )
}

#[cfg(test)]
mod tests {
    use mailrs_client::shortcuts::names;

    use super::*;

    const NONE: gdk::ModifierType = gdk::ModifierType::empty();

    #[test]
    fn a_gdk_press_records_the_key_the_table_would_name() {
        let shift = gdk::ModifierType::SHIFT_MASK;
        let press = |key, modifiers| chord_from_press(key, modifiers).map(|c| c.trigger());
        assert_eq!(press(gdk::Key::e, NONE).as_deref(), Some("e"));
        assert_eq!(press(gdk::Key::M, shift).as_deref(), Some("<Shift>m"));
        assert_eq!(
            press(gdk::Key::numbersign, shift).as_deref(),
            Some("numbersign")
        );
        assert_eq!(press(gdk::Key::n, PRIMARY).as_deref(), Some("<Primary>n"));
        assert_eq!(press(gdk::Key::Shift_L, shift), None);
        assert_eq!(press(gdk::Key::Caps_Lock, NONE), None);
    }

    /// The names client writes out agree with GDK's, which the windows
    /// match presses against.
    #[test]
    fn client_key_names_agree_with_gdk() {
        for name in names::all() {
            let key = gdk::Key::from_name(&name)
                .unwrap_or_else(|| panic!("GDK does not know {name}"));
            assert_eq!(
                key.to_unicode().filter(|c| !c.is_control()),
                names::char_of(&name),
                "{name}"
            );
        }
    }
}
