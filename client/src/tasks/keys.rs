//! The Tasks page's own keys. The rows answer Space and Delete themselves,
//! since only the row that has the keyboard may be ticked or deleted.

/// A key press, less what Tasks ignores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press<'a> {
    /// What the key types with no modifier but Shift applied.
    pub characters: &'a str,
    pub command: bool,
    pub option: bool,
    pub control: bool,
}

/// What a key press on the Tasks page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Put the cursor in the search.
    Search,
    /// Put the cursor in the entry.
    Entry,
}

/// What `press` asks for while Tasks shows. `command` stands for Ctrl in
/// the GTK app. A letter gives way while the person types in a field. The
/// slash is the search key of the shortcut table, which comes here from
/// there.
pub fn key(press: &Press, typing: bool) -> Option<Key> {
    let plain = !press.command && !press.option && !press.control;
    match press.characters.to_lowercase().as_str() {
        "f" if press.command && !press.option && !press.control => Some(Key::Search),
        "n" if plain && !typing => Some(Key::Entry),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(characters: &str, command: bool) -> Press<'_> {
        Press {
            characters,
            command,
            option: false,
            control: false,
        }
    }

    #[test]
    fn n_goes_to_the_entry_and_command_f_to_the_search() {
        assert_eq!(key(&typed("n", false), false), Some(Key::Entry));
        assert_eq!(key(&typed("N", false), false), Some(Key::Entry));
        assert_eq!(key(&typed("f", true), false), Some(Key::Search));
        assert_eq!(key(&typed("f", true), true), Some(Key::Search));
    }

    #[test]
    fn letters_typed_in_a_field_and_other_chords_are_left_alone() {
        assert_eq!(key(&typed("n", false), true), None);
        assert_eq!(key(&typed("n", true), false), None, "New Message keeps its key");
        assert_eq!(key(&typed("f", false), false), None);
        assert_eq!(key(&typed("", false), false), None);
    }
}
