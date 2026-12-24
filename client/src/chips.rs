//! A recipient field's chips: what each one shows and says, which one the
//! focus lands on after one goes, and where a chip may be moved.
//!
//! What is typed becomes chips on a comma, Enter or leaving the field.
//! A wrong address stays a chip, marked, so the writer sees it and the
//! message is refused for it rather than losing the text.

use mailrs_domain::Address;
use mailrs_domain::translate::{fill, gettext};

/// What a recipient's chip says: the name, unless it is blank or holds an
/// "@" without being the address, which would show one person as another.
pub fn chip_label(address: &Address) -> String {
    address
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .filter(|n| !n.contains('@') || n.eq_ignore_ascii_case(&address.email))
        .map_or_else(|| address.email.clone(), str::to_string)
}

/// What one chip says out loud: the name it shows, the address behind it
/// when they differ, and whether the address is one that could be sent to.
/// Red on the chip is the only sign of that on screen.
pub fn chip_name(shown: &str, email: &str, valid: bool) -> String {
    let full = match shown == email {
        true => shown.to_string(),
        false => fill(
            &gettext("{name}, {address}"),
            &[("name", shown), ("address", email)],
        ),
    };
    match valid {
        true => full,
        false => fill(
            &gettext("{recipient}, not an address"),
            &[("recipient", &full)],
        ),
    }
}

/// Which chip takes the focus once chip `index` of `before` is gone:
/// `None` means the entry. Backspace moves back to the chip before it and
/// Delete on to the one after, the way the two keys move through text.
pub fn after_removal(index: usize, before: usize, backspace: bool) -> Option<usize> {
    let left = before.saturating_sub(1);
    match (left, backspace) {
        (0, _) => None,
        (_, true) => Some(index.saturating_sub(1)),
        (_, false) => (index < left).then_some(index),
    }
}

/// The three address fields of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    To,
    Cc,
    Bcc,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::To, Field::Cc, Field::Bcc];

    /// The menu item that sends a chip to this field.
    pub fn move_title(self) -> String {
        match self {
            Field::To => gettext("Move to To"),
            Field::Cc => gettext("Move to Cc"),
            Field::Bcc => gettext("Move to Bcc"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_never_shows_another_address_as_the_name() {
        let eve = Address {
            name: Some("ceo@company.example".into()),
            email: "eve@evil.example".into(),
        };
        assert_eq!(chip_label(&eve), "eve@evil.example");
        let ann = Address {
            name: Some("Ann Lee".into()),
            email: "ann@example.com".into(),
        };
        assert_eq!(chip_label(&ann), "Ann Lee");
        let same = Address {
            name: Some("ann@example.com".into()),
            email: "Ann@Example.com".into(),
        };
        assert_eq!(chip_label(&same), "ann@example.com");
    }

    #[test]
    fn a_chip_says_the_address_behind_the_name_it_shows() {
        assert_eq!(
            chip_name("Ann Lee", "ann@example.com", true),
            "Ann Lee, ann@example.com"
        );
        assert_eq!(
            chip_name("bo@example.com", "bo@example.com", true),
            "bo@example.com"
        );
    }

    #[test]
    fn backspace_moves_back_a_chip_and_delete_moves_on() {
        // Removing the third of five chips.
        assert_eq!(after_removal(2, 5, true), Some(1));
        assert_eq!(after_removal(2, 5, false), Some(2));
    }

    #[test]
    fn removing_at_either_end_stays_on_the_chips_while_there_are_any() {
        assert_eq!(after_removal(0, 3, true), Some(0));
        assert_eq!(after_removal(2, 3, true), Some(1));
        // Delete on the last chip has nothing after it but the entry.
        assert_eq!(after_removal(2, 3, false), None);
        assert_eq!(after_removal(0, 1, true), None);
        assert_eq!(after_removal(0, 1, false), None);
    }

    #[test]
    fn a_chip_the_colour_marks_as_wrong_says_so() {
        assert_eq!(
            chip_name("not an email", "not an email", false),
            "not an email, not an address"
        );
    }
}
