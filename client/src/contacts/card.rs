//! The card behind a sender's name in a conversation: who they are, where
//! they can be written to, where they work, and the four things the card
//! offers. A sender in no address book still gets a card, built from the
//! message header alone, so a click on a name always answers.

use std::path::PathBuf;

use mailrs_domain::translate::gettext;
use mailrs_sync::contacts::Card as Found;

use super::page::{ContactKey, Face, VipAction};

/// One address of the person, and how the card calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressLine {
    pub address: String,
    /// "Email" for the one to write to, "Other email" for the rest.
    pub sub: String,
}

/// Who the card is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    /// The address to write to.
    pub email: String,
    /// Every address, the one to write to first.
    pub addresses: Vec<AddressLine>,
    pub organization: Option<String>,
    pub phone: Option<String>,
    /// The photo's file name under the photo folder, else initials.
    pub face: Face,
    pub vip: VipAction,
    /// The search for everything this person sent.
    pub all_mail: String,
    /// The contact in the address book, none for a stranger.
    pub found: Option<ContactKey>,
}

/// What the reader picked. Each one is something the app does elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Write to this address.
    Write(String),
    /// Add to the VIPs, or take out again.
    ToggleVip,
    /// Search for everything this person sent.
    AllMail,
    /// Open the person in Contacts.
    ShowInContacts,
}

/// The card of `address`: what the address book knows, else what the
/// message header says (`name`). `photo_of_address` is a photo on disk for
/// an address in no contact.
pub fn card(
    found: Option<Found>,
    address: &str,
    name: Option<&str>,
    vip: bool,
    photo_of_address: Option<PathBuf>,
) -> Card {
    let file_of = |path: PathBuf| path.file_name().map(|f| f.to_string_lossy().into_owned());
    let vip = VipAction {
        on: vip,
        title: if vip {
            gettext("Remove from VIPs")
        } else {
            gettext("Add to VIPs")
        },
        tip: String::new(),
    };
    let all_mail = format!("from:{address}");
    match found {
        Some(Found { contact, photo }) => {
            let email = contact.email().unwrap_or(address).to_string();
            let display = contact.display().to_string();
            Card {
                face: Face::of(&display, photo.and_then(file_of)),
                addresses: contact
                    .emails
                    .iter()
                    .map(|a| AddressLine {
                        address: a.clone(),
                        sub: if *a == email {
                            gettext("Email")
                        } else {
                            gettext("Other email")
                        },
                    })
                    .collect(),
                organization: contact.organization.clone(),
                phone: contact.phone.clone(),
                found: Some((contact.account_id, contact.resource.clone())),
                name: display,
                email,
                vip,
                all_mail,
            }
        }
        None => {
            let name = name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(address)
                .to_string();
            Card {
                face: Face::of(&name, photo_of_address.and_then(file_of)),
                addresses: vec![AddressLine {
                    address: address.to_string(),
                    sub: gettext("Email"),
                }],
                organization: None,
                phone: None,
                found: None,
                email: address.to_string(),
                name,
                vip,
                all_mail,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mailrs_store::address_book::Contact;

    use super::*;

    fn priya() -> Found {
        Found {
            contact: Contact {
                account_id: 2,
                resource: "people/c5".into(),
                name: Some("Priya Raman".into()),
                emails: vec![
                    "priya@fernwood.example".into(),
                    "priya.shah@gmail.example".into(),
                ],
                organization: Some("Fernwood".into()),
                phone: Some("+351 910 000 000".into()),
                ..Contact::default()
            },
            photo: Some(PathBuf::from("/photos/priya.png")),
        }
    }

    #[test]
    fn a_contact_card_lists_every_address_with_email_or_other_email() {
        let card = card(Some(priya()), "priya.shah@gmail.example", None, false, None);
        assert_eq!(card.name, "Priya Raman");
        assert_eq!(
            card.email, "priya@fernwood.example",
            "the first is the one to write to"
        );
        assert_eq!(
            card.addresses,
            [
                AddressLine {
                    address: "priya@fernwood.example".into(),
                    sub: "Email".into()
                },
                AddressLine {
                    address: "priya.shah@gmail.example".into(),
                    sub: "Other email".into()
                },
            ]
        );
        assert_eq!(card.organization.as_deref(), Some("Fernwood"));
        assert_eq!(card.phone.as_deref(), Some("+351 910 000 000"));
        assert_eq!(card.face.file.as_deref(), Some("priya.png"));
        assert_eq!(card.found, Some((2, "people/c5".to_string())));
        assert_eq!(card.all_mail, "from:priya.shah@gmail.example");
    }

    #[test]
    fn an_unknown_sender_has_their_address_and_no_phone() {
        let card = card(None, "zoe@example.org", Some("Zoe Lin"), false, None);
        assert_eq!(card.name, "Zoe Lin");
        assert_eq!(card.email, "zoe@example.org");
        assert_eq!(card.addresses.len(), 1);
        assert_eq!(card.addresses[0].sub, "Email");
        assert_eq!(
            (card.organization, card.phone, card.found),
            (None, None, None)
        );
        assert_eq!(card.face.initials, "ZL");
        // Without a header name the address stands in for it.
        let nameless = super::card(None, "zoe@example.org", Some("  "), false, None);
        assert_eq!(nameless.name, "zoe@example.org");
        // A photo of the address, when the app has one, is the face.
        let with = super::card(
            None,
            "zoe@example.org",
            None,
            false,
            Some("/p/zoe.jpg".into()),
        );
        assert_eq!(with.face.file.as_deref(), Some("zoe.jpg"));
    }

    #[test]
    fn the_card_says_add_or_remove_for_vips() {
        let off = card(None, "zoe@example.org", None, false, None);
        assert_eq!((off.vip.on, off.vip.title.as_str()), (false, "Add to VIPs"));
        let on = card(Some(priya()), "priya@fernwood.example", None, true, None);
        assert_eq!(
            (on.vip.on, on.vip.title.as_str()),
            (true, "Remove from VIPs")
        );
    }
}
