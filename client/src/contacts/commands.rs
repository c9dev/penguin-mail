//! The menu commands and keys of the Contacts space: which are on, how
//! they read, and what a key press asks for. The toolkit draws the menu and
//! carries each command out through the run's own calls.

use mailrs_domain::translate::gettext;

use super::run::PageData;

/// What the window shows that the commands depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts {
    /// A person's page is on screen.
    pub person: bool,
    /// Their card can be edited: some book holds it and takes writes.
    pub editable: bool,
    /// They are among the VIPs.
    pub vip: bool,
    /// A form, new or edit, is on screen.
    pub form: bool,
}

impl Facts {
    /// What a page says of the commands.
    pub fn of_page(page: &PageData) -> Facts {
        match page {
            PageData::View(page) => Facts {
                person: true,
                editable: page.actions.edit.is_some(),
                vip: page.actions.vip.on,
                form: false,
            },
            PageData::Form(_) => Facts {
                form: true,
                ..Facts::default()
            },
            _ => Facts::default(),
        }
    }
}

/// A command of the Contacts menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewContact,
    EditCard,
    ToggleVip,
    NewMessage,
    AllMail,
    Delete,
    Find,
}

/// The menu a command sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    File,
    Edit,
    Message,
}

/// The chord a menu item shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// The character, or the GDK name of a key with none ("Delete").
    pub key: &'static str,
    pub command: bool,
    pub shift: bool,
    pub option: bool,
}

/// One item of the menus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub command: Command,
    pub menu: Menu,
    pub title: String,
    pub chord: Option<Chord>,
    pub enabled: bool,
}

/// The items, as `shown` (Contacts is on screen), what the page says and
/// `marked` (rows picked together) allow them.
pub fn items(facts: Facts, shown: bool, marked: usize) -> Vec<Item> {
    let command = |key| {
        Some(Chord {
            key,
            command: true,
            shift: false,
            option: false,
        })
    };
    let on_person = shown && facts.person && !facts.form;
    let item = |command, menu, title: String, chord, enabled| Item {
        command,
        menu,
        title,
        chord,
        enabled,
    };
    vec![
        item(
            Command::NewContact,
            Menu::File,
            gettext("New Contact"),
            command("n"),
            shown,
        ),
        item(
            Command::EditCard,
            Menu::Edit,
            gettext("Edit Card"),
            command("l"),
            on_person && facts.editable,
        ),
        item(
            Command::ToggleVip,
            Menu::Message,
            if facts.vip {
                gettext("Remove from VIPs")
            } else {
                gettext("Add to VIPs")
            },
            None,
            on_person,
        ),
        item(
            Command::NewMessage,
            Menu::Message,
            gettext("New Message"),
            None,
            on_person,
        ),
        item(
            Command::AllMail,
            Menu::Message,
            gettext("All Their Mail"),
            None,
            on_person,
        ),
        item(
            Command::Delete,
            Menu::Edit,
            gettext("Delete"),
            Some(Chord {
                key: "Delete",
                command: false,
                shift: false,
                option: false,
            }),
            shown && (marked > 0 || (on_person && facts.editable)),
        ),
        item(
            Command::Find,
            Menu::Edit,
            gettext("Find"),
            command("f"),
            shown,
        ),
    ]
}

/// What a key press in the Contacts space asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Put the cursor in the search field.
    FocusSearch,
    /// Start a message to the person on screen.
    NewMessage,
    /// Let go of the rows picked together.
    ClearSelection,
}

/// A key press as AppKit reports it, less what Contacts ignores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press<'a> {
    /// What the key types with no modifier but Shift applied.
    pub characters: &'a str,
    pub command: bool,
    pub option: bool,
    pub control: bool,
}

/// What `press` asks for while Contacts shows. A letter gives way while the
/// person types in a field.
pub fn key(facts: Facts, shown: bool, marked: usize, press: &Press, typing: bool) -> Option<Key> {
    if !shown {
        return None;
    }
    let plain = !press.command && !press.option && !press.control;
    let letter = press.characters.to_lowercase();
    match letter.as_str() {
        "f" if press.command && !press.option && !press.control => Some(Key::FocusSearch),
        "/" if plain && !typing => Some(Key::FocusSearch),
        "c" if plain && !typing && facts.person && !facts.form => Some(Key::NewMessage),
        "\u{1b}" if plain && !typing && marked > 0 => Some(Key::ClearSelection),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person() -> Facts {
        Facts {
            person: true,
            editable: true,
            vip: false,
            form: false,
        }
    }

    fn item(items: &[Item], command: Command) -> &Item {
        items.iter().find(|i| i.command == command).unwrap()
    }

    fn typed(characters: &str) -> Press<'_> {
        Press {
            characters,
            command: false,
            option: false,
            control: false,
        }
    }

    #[test]
    fn every_contacts_command_is_off_while_mail_shows() {
        let all = items(person(), false, 3);
        assert!(all.iter().all(|i| !i.enabled), "{all:?}");
        assert_eq!(key(person(), false, 0, &typed("/"), false), None);
    }

    #[test]
    fn new_contact_and_find_are_on_while_contacts_shows() {
        let all = items(Facts::default(), true, 0);
        assert!(item(&all, Command::NewContact).enabled);
        assert!(item(&all, Command::Find).enabled);
        assert!(!item(&all, Command::EditCard).enabled, "nobody is selected");
        assert!(!item(&all, Command::Delete).enabled);
    }

    #[test]
    fn edit_card_is_off_with_no_selection_or_a_read_only_person() {
        assert!(item(&items(person(), true, 0), Command::EditCard).enabled);
        let read_only = Facts {
            editable: false,
            ..person()
        };
        let all = items(read_only, true, 0);
        assert!(!item(&all, Command::EditCard).enabled);
        assert!(
            !item(&all, Command::Delete).enabled,
            "nothing here can be deleted"
        );
        assert!(
            item(&all, Command::NewMessage).enabled,
            "a read-only person can be written to"
        );
        // With a form on screen the person commands go, New Contact stays.
        let form = Facts {
            form: true,
            ..Facts::default()
        };
        let all = items(form, true, 0);
        assert!(!item(&all, Command::EditCard).enabled);
        assert!(item(&all, Command::NewContact).enabled);
        // Rows picked together can be deleted whoever is on screen.
        assert!(item(&items(Facts::default(), true, 2), Command::Delete).enabled);
    }

    #[test]
    fn the_vip_command_reads_add_or_remove() {
        assert_eq!(
            item(&items(person(), true, 0), Command::ToggleVip).title,
            "Add to VIPs"
        );
        let vip = Facts {
            vip: true,
            ..person()
        };
        assert_eq!(
            item(&items(vip, true, 0), Command::ToggleVip).title,
            "Remove from VIPs"
        );
    }

    #[test]
    fn the_slash_key_and_command_f_focus_the_search() {
        let none = Facts::default();
        assert_eq!(
            key(none, true, 0, &typed("/"), false),
            Some(Key::FocusSearch)
        );
        assert_eq!(
            key(none, true, 0, &typed("/"), true),
            None,
            "typing a slash is typing"
        );
        let find = Press {
            characters: "f",
            command: true,
            option: false,
            control: false,
        };
        assert_eq!(
            key(none, true, 0, &find, true),
            Some(Key::FocusSearch),
            "even in the field"
        );
    }

    #[test]
    fn c_asks_for_a_new_message_only_on_a_person() {
        assert_eq!(
            key(person(), true, 0, &typed("c"), false),
            Some(Key::NewMessage)
        );
        assert_eq!(
            key(person(), true, 0, &typed("C"), false),
            Some(Key::NewMessage)
        );
        assert_eq!(key(Facts::default(), true, 0, &typed("c"), false), None);
        assert_eq!(key(person(), true, 0, &typed("c"), true), None);
        let form = Facts {
            form: true,
            ..person()
        };
        assert_eq!(key(form, true, 0, &typed("c"), false), None);
        assert_eq!(
            key(person(), true, 2, &typed("\u{1b}"), false),
            Some(Key::ClearSelection)
        );
        assert_eq!(key(person(), true, 0, &typed("\u{1b}"), false), None);
    }
}
