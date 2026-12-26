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

/// Every name the table and a recording may use.
pub fn all() -> impl Iterator<Item = String> {
    let letters = ('a'..='z').chain('0'..='9').map(String::from);
    let functions = (1..=35).map(|n| format!("F{n}"));
    letters
        .chain(functions)
        .chain(SPECIAL.iter().map(|s| (*s).to_string()))
        .chain(SYMBOLS.iter().map(|(name, _)| (*name).to_string()))
}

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

/// A key a press may be recorded as, for a Mac key code that names no
/// character: GDK's name for it.
pub fn named_by_code(key_code: u16) -> Option<String> {
    Some(
        match key_code {
            36 => "Return",
            48 => "Tab",
            49 => "space",
            51 => "BackSpace",
            53 => "Escape",
            76 => "KP_Enter",
            115 => "Home",
            116 => "Page_Up",
            // The table binds both, and Delete is the one GTK reports for the
            // forward-delete key of a full keyboard.
            117 => "Delete",
            119 => "End",
            121 => "Page_Down",
            123 => "Left",
            124 => "Right",
            125 => "Down",
            126 => "Up",
            122 => "F1",
            120 => "F2",
            99 => "F3",
            118 => "F4",
            96 => "F5",
            97 => "F6",
            98 => "F7",
            100 => "F8",
            101 => "F9",
            109 => "F10",
            103 => "F11",
            111 => "F12",
            105 => "F13",
            107 => "F14",
            113 => "F15",
            106 => "F16",
            64 => "F17",
            79 => "F18",
            80 => "F19",
            90 => "F20",
            _ => return None,
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_name_is_known_and_a_stranger_is_not() {
        assert!(all().all(|name| known(&name)));
        assert!(!known("Hyper_L"));
        assert!(!known("F36"));
        assert!(!known("A"));
    }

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

    #[test]
    fn a_mac_key_code_names_a_special_key() {
        assert_eq!(named_by_code(36).as_deref(), Some("Return"));
        assert_eq!(named_by_code(123).as_deref(), Some("Left"));
        assert_eq!(named_by_code(96).as_deref(), Some("F5"));
        assert_eq!(named_by_code(0), None);
    }

    #[test]
    fn forward_delete_records_as_delete() {
        assert_eq!(named_by_code(117).as_deref(), Some("Delete"));
    }
}
