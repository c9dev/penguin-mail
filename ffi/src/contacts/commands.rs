//! The Contacts space's menu items and keys, and the commands Rust carries
//! out itself. Rust says which items are on and how they read; Swift draws
//! the menu and calls back through the handle.

use std::sync::Mutex;

use mailrs_client::contacts::commands::{self as rules, Command, Facts, Key, Menu};
use mailrs_client::contacts::lists::RowKind;
use mailrs_client::contacts::run::PageData;
use mailrs_client::settings::Space;

use crate::commands::{KeyEquivalentData, MenuKind};
use crate::settings::KeyPressData;
use crate::{FfiError, PenguinMail};

use super::ContactsHandle;

/// What the page on screen says of the commands. The window draws one
/// Contacts at a time, so this is one value; a close puts it back.
static FACTS: Mutex<Facts> = Mutex::new(Facts {
    person: false,
    editable: false,
    vip: false,
    form: false,
});

fn facts() -> Facts {
    *FACTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A page was drawn: the commands follow it.
pub(super) fn note_page(page: &PageData) {
    *FACTS.lock().unwrap_or_else(|e| e.into_inner()) = Facts::of_page(page);
}

/// The space opened or closed: nothing is on screen.
pub(super) fn forget() {
    *FACTS.lock().unwrap_or_else(|e| e.into_inner()) = Facts::default();
}

fn shown() -> bool {
    crate::calendar::on_screen() == Space::Contacts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContactsCommandKind {
    NewContact,
    EditCard,
    ToggleVip,
    NewMessage,
    AllMail,
    Delete,
    Find,
}

impl From<Command> for ContactsCommandKind {
    fn from(command: Command) -> Self {
        match command {
            Command::NewContact => Self::NewContact,
            Command::EditCard => Self::EditCard,
            Command::ToggleVip => Self::ToggleVip,
            Command::NewMessage => Self::NewMessage,
            Command::AllMail => Self::AllMail,
            Command::Delete => Self::Delete,
            Command::Find => Self::Find,
        }
    }
}

/// One item of the menus for the Contacts space.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactsCommandData {
    pub kind: ContactsCommandKind,
    pub menu: MenuKind,
    pub title: String,
    pub key: Option<KeyEquivalentData>,
    /// Whether what is on screen and selected lets the item act.
    pub enabled: bool,
}

/// The People API banner's words and buttons.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContactsBannerData {
    pub title: String,
    /// The first press opens the page that turns the API on.
    pub open: String,
    /// Once it was pressed, the button asks Google again.
    pub again: String,
}

/// What a key press in the Contacts space asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ContactsKeyKind {
    FocusSearch,
    NewMessage,
    ClearSelection,
}

#[uniffi::export]
impl PenguinMail {
    /// The words of the banner that says the People API is off.
    pub fn contacts_banner_words(&self) -> ContactsBannerData {
        let words = mailrs_client::contacts::lists::banner_words();
        ContactsBannerData {
            title: words.title,
            open: words.open,
            again: words.again,
        }
    }

    /// The question to put when Google withheld the permission to read
    /// `account`'s contacts, or none when there is no such account.
    pub async fn contacts_permission_ask(
        &self,
        account: i64,
    ) -> Result<Option<crate::PermissionAskData>, FfiError> {
        self
            .run(
                move |owned| -> futures::future::LocalBoxFuture<
                    'static,
                    Option<crate::PermissionAskData>,
                > {
                    Box::pin(async move {
                        crate::thread::permission_ask_for(
                            &owned,
                            account,
                            mailrs_client::permission::Permission::Contacts,
                        )
                        .await
                    })
                },
            )
            .await
    }

    /// The Contacts items of the menu bar, as the page on screen and
    /// `marked` rows picked together allow them.
    pub fn contacts_commands(&self, marked: u32) -> Vec<ContactsCommandData> {
        rules::items(facts(), shown(), marked as usize)
            .into_iter()
            .map(|item| ContactsCommandData {
                kind: item.command.into(),
                menu: match item.menu {
                    Menu::File => MenuKind::File,
                    Menu::Edit => MenuKind::Edit,
                    Menu::Message => MenuKind::Message,
                },
                title: item.title,
                key: item.chord.map(|c| KeyEquivalentData {
                    key: c.key.to_string(),
                    command: c.command,
                    shift: c.shift,
                    option: c.option,
                }),
                enabled: item.enabled,
            })
            .collect()
    }

    /// What `press` asks for while Contacts shows. It answers at once, as a
    /// key monitor must say whether it took the press before it goes on.
    pub fn contacts_key(
        &self,
        press: KeyPressData,
        typing: bool,
        marked: u32,
    ) -> Option<ContactsKeyKind> {
        let press = rules::Press {
            characters: &press.characters,
            command: press.command,
            option: press.option,
            control: press.control,
        };
        match rules::key(facts(), shown(), marked as usize, &press, typing)? {
            Key::FocusSearch => Some(ContactsKeyKind::FocusSearch),
            Key::NewMessage => Some(ContactsKeyKind::NewMessage),
            Key::ClearSelection => Some(ContactsKeyKind::ClearSelection),
        }
    }
}

#[uniffi::export]
impl ContactsHandle {
    /// Carries out the commands that change the book: New Contact, Edit
    /// Card, the VIP toggle and Delete on the person on screen. A form that
    /// holds typing asks first. False for the ones the window answers
    /// itself (New Message, All Their Mail, Find), and for any the page on
    /// screen does not allow.
    pub async fn command(&self, kind: ContactsCommandKind) -> Result<bool, FfiError> {
        let allowed = rules::items(facts(), shown(), 0)
            .into_iter()
            .any(|item| ContactsCommandKind::from(item.command) == kind && item.enabled);
        if !allowed {
            return Ok(false);
        }
        self.on_open(false, move |run, sink| {
            Box::pin(async move {
                let selected = run.with(|s| s.selected.clone());
                match kind {
                    ContactsCommandKind::NewContact => {
                        super::handle::asked(&sink, run.begin_new().await);
                        true
                    }
                    ContactsCommandKind::EditCard => {
                        super::handle::asked(&sink, run.begin_edit(None).await);
                        true
                    }
                    ContactsCommandKind::ToggleVip => match selected {
                        Some(id) => {
                            run.toggle_vip(&id).await;
                            true
                        }
                        None => false,
                    },
                    ContactsCommandKind::Delete => {
                        let person = selected.filter(|id| {
                            run.with(|s| {
                                s.rows
                                    .iter()
                                    .any(|r| &r.id == id && matches!(r.kind, RowKind::Person(_)))
                            })
                        });
                        match person {
                            Some(id) => {
                                run.delete_rows(vec![id]).await;
                                true
                            }
                            None => false,
                        }
                    }
                    ContactsCommandKind::NewMessage
                    | ContactsCommandKind::AllMail
                    | ContactsCommandKind::Find => false,
                }
            })
        })
        .await
    }
}
