//! The drag numbers live in `client`; the keys that nudge an event read GDK.

pub use mailrs_client::calendar::drag::*;

/// The change `key` with `modifiers` makes to the focused event, when it
/// is one of the grid's own keys, which all hold Shift.
pub fn grid_key(key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> Option<GridKey> {
    use gtk::gdk::{Key, ModifierType};
    if !modifiers.contains(ModifierType::SHIFT_MASK) {
        return None;
    }
    let alt = modifiers.contains(ModifierType::ALT_MASK);
    let primary = modifiers.contains(crate::ui::PRIMARY);
    let steps = match key {
        Key::Up => -1,
        Key::Down => 1,
        Key::Left if !alt && !primary => return Some(GridKey::Days(-1)),
        Key::Right if !alt && !primary => return Some(GridKey::Days(1)),
        _ => return None,
    };
    match (alt, primary) {
        (false, false) => Some(GridKey::Move(steps)),
        (true, false) => Some(GridKey::End(steps)),
        (false, true) => Some(GridKey::Start(steps)),
        (true, true) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_keys_move_resize_and_carry_the_focused_event() {
        use gtk::gdk::{Key, ModifierType as M};
        let shift = M::SHIFT_MASK;
        assert_eq!(grid_key(Key::Up, shift), Some(GridKey::Move(-1)));
        assert_eq!(
            grid_key(Key::Down, shift | M::ALT_MASK),
            Some(GridKey::End(1))
        );
        assert_eq!(
            grid_key(Key::Up, shift | crate::ui::PRIMARY),
            Some(GridKey::Start(-1))
        );
        assert_eq!(grid_key(Key::Right, shift), Some(GridKey::Days(1)));
    }

    #[test]
    fn the_grid_keys_want_shift() {
        use gtk::gdk::{Key, ModifierType as M};
        assert_eq!(grid_key(Key::Up, M::empty()), None);
        assert_eq!(grid_key(Key::Up, crate::ui::PRIMARY), None);
        assert_eq!(
            grid_key(Key::Up, M::SHIFT_MASK | crate::ui::PRIMARY | M::ALT_MASK),
            None
        );
    }
}
