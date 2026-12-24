//! The key names a shortcut can use, in GDK's keysym spelling, which the
//! settings file stores. The names are written out here so the table and its
//! editing need no toolkit; the GTK app checks them against GDK.

/// The keys that move around lists and fields, or activate a widget, and
/// the editing keys.
const SPECIAL: &[&str] = &[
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
    "Delete",
    "KP_Delete",
    "Insert",
    "Menu",
];

/// The keys that type a symbol, by GDK's name for it.
const SYMBOLS: &[(&str, char)] = &[
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("apostrophe", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("minus", '-'),
    ("period", '.'),
    ("slash", '/'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("asciicircum", '^'),
    ("underscore", '_'),
    ("grave", '`'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("asciitilde", '~'),
];

/// What a toolkit knows about keys the table does not list: GDK knows every
/// keysym, such as `KP_Add` or `ecaron`, and the GTK recorder lets a person
/// record any of them. The GTK app installs GDK's answers once at start, on
/// its main thread, so a saved shortcut on such a key keeps working. The Mac
/// app installs nothing and answers with the table alone.
#[derive(Clone, Copy)]
pub struct Toolkit {
    /// Whether the toolkit has a key by this name.
    pub known: fn(&str) -> bool,
    /// The character the key types, for a key that types one.
    pub char_of: fn(&str) -> Option<char>,
}

thread_local! {
    static TOOLKIT: std::cell::Cell<Option<Toolkit>> = const { std::cell::Cell::new(None) };
}

/// Installs the toolkit's answers for this thread, which is the one that
/// reads shortcuts.
pub fn use_toolkit(toolkit: Toolkit) {
    TOOLKIT.with(|t| t.set(Some(toolkit)));
}

/// Whether `name` is a key the app knows.
pub fn known(name: &str) -> bool {
    let mut chars = name.chars();
    let listed = match (chars.next(), chars.next()) {
        (Some(c), None) => c.is_ascii_lowercase() || c.is_ascii_digit(),
        _ => {
            SPECIAL.contains(&name)
                || SYMBOLS.iter().any(|(n, _)| *n == name)
                || function_number(name).is_some_and(|n| (1..=35).contains(&n))
        }
    };
    listed || TOOLKIT.with(|t| t.get()).is_some_and(|t| (t.known)(name))
}

/// The character the key types, for a key that types one.
pub fn char_of(name: &str) -> Option<char> {
    listed_char_of(name).or_else(|| TOOLKIT.with(|t| t.get()).and_then(|t| (t.char_of)(name)))
}

fn listed_char_of(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return (c.is_ascii_lowercase() || c.is_ascii_digit()).then_some(c);
    }
    if name == "space" {
        return Some(' ');
    }
    SYMBOLS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

fn function_number(name: &str) -> Option<u32> {
    name.strip_prefix('F')?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_and_letters_type_their_characters() {
        assert_eq!(char_of("e"), Some('e'));
        assert_eq!(char_of("numbersign"), Some('#'));
        assert_eq!(char_of("Escape"), None);
        assert_eq!(char_of("F5"), None);
    }

    const KEYPAD_PLUS: Toolkit = Toolkit {
        known: |name| name == "KP_Add",
        char_of: |name| (name == "KP_Add").then_some('+'),
    };

    #[test]
    fn a_key_the_table_lacks_is_known_once_the_toolkit_knows_it() {
        assert!(!known("KP_Add"));
        assert_eq!(char_of("KP_Add"), None);
        use_toolkit(KEYPAD_PLUS);
        assert!(known("KP_Add"));
        assert_eq!(char_of("KP_Add"), Some('+'));
        assert!(!known("Hyper_L"));
        // The table's own keys keep their meaning.
        assert_eq!(char_of("numbersign"), Some('#'));
    }

    #[test]
    fn the_toolkit_is_the_installing_threads_alone() {
        use_toolkit(KEYPAD_PLUS);
        assert!(!std::thread::spawn(|| known("KP_Add")).join().unwrap());
    }
}
