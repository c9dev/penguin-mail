//! Smart Mailboxes and VIPs for Swift: the editor's form and choices, the
//! save, deleting and moving one, and adding or removing a VIP. The words
//! and the rules are `mailrs_client::smart`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::press::words::vip_changed;
use mailrs_client::settings::Change;
use mailrs_client::smart as rules;
use mailrs_domain::smart::{Condition, Field, MailboxChoice, SmartMailbox, UnreadCount};
use mailrs_domain::translate::gettext;

use crate::accounts;
use crate::actions::QuestionData;
use crate::{FfiError, PenguinMail};

/// Lets this crate's tests hold the answer back until the editor closed.
#[cfg(feature = "fake")]
pub trait SmartEditorHold: Send + Sync {
    /// Awaited once the save is made and before the answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn SmartEditorHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(crate) struct OpenSmart {
    id: Option<String>,
    closed: Cell<bool>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// One condition row: which field, the text next to it, and for "In
/// mailbox" the mailboxes ticked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartConditionData {
    /// The index into `SmartChoicesData.fields`.
    pub field: u32,
    pub text: String,
    /// The ids of the picks ticked, for the "In mailbox" field.
    pub picked: Vec<String>,
}

/// What the editor holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartFormData {
    pub id: String,
    pub name: String,
    /// The address the mailbox is limited to, or all accounts.
    pub account: Option<String>,
    pub match_all: bool,
    /// The index into `SmartChoicesData.unread_modes`.
    pub unread: u32,
    pub trash_sent_without_asking: bool,
    pub conditions: Vec<SmartConditionData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartFieldData {
    pub title: String,
    pub takes_value: bool,
    /// The field that picks mailboxes instead of typing text.
    pub in_mailbox: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnreadModeData {
    pub title: String,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartPickData {
    pub id: String,
    /// The account the mailbox belongs to, or empty for all accounts.
    pub account: String,
    pub title: String,
}

/// What the editor offers and says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartChoicesData {
    pub heading: String,
    pub verb: String,
    pub fields: Vec<SmartFieldData>,
    pub accounts: Vec<String>,
    pub all_accounts: String,
    pub matches: Vec<String>,
    pub unread_modes: Vec<UnreadModeData>,
    pub picks: Vec<SmartPickData>,
    pub name_label: String,
    pub accounts_label: String,
    pub match_label: String,
    pub unread_label: String,
    pub trash_sent_label: String,
    pub trash_sent_note: String,
    pub conditions_label: String,
    pub add_condition: String,
    pub remove_condition: String,
    pub choose_mailboxes: String,
    /// The row an added condition starts as.
    pub new_condition: SmartConditionData,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SmartEditorData {
    pub form: SmartFormData,
    pub choices: SmartChoicesData,
}

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SmartSaved {
    Saved {
        id: String,
    },
    /// Rust turned it down: what is wrong, to show under the form.
    Problem {
        line: String,
    },
    /// The editor was closed.
    Nothing,
}

/// What a sender's popover shows: who, whether they are a VIP and the
/// words of its buttons.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderCardData {
    pub address: String,
    /// The name the VIP list holds for the address, or empty.
    pub name: String,
    pub is_vip: bool,
    /// "Add to VIPs" or "Remove from VIPs".
    pub vip_title: String,
    pub copy_title: String,
    pub new_message_title: String,
    /// What the address book knows of them, or the header alone.
    pub contact: crate::contacts::SenderContactData,
}

/// A smart mailbox editor Swift has open. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct SmartEditorHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

fn index_of(field: Field) -> u32 {
    Field::ALL.iter().position(|f| *f == field).unwrap_or(0) as u32
}

fn pick_id(choice: &MailboxChoice) -> String {
    rules::pick_id(choice)
}

fn form_of(mailbox: &SmartMailbox) -> SmartFormData {
    SmartFormData {
        id: mailbox.id.clone(),
        name: mailbox.name.clone(),
        account: mailbox.account.clone(),
        match_all: mailbox.match_all,
        unread: rules::unread_modes()
            .iter()
            .position(|(mode, ..)| *mode == mailbox.unread_count)
            .unwrap_or(0) as u32,
        trash_sent_without_asking: mailbox.trash_sent_without_asking,
        conditions: mailbox
            .conditions
            .iter()
            .map(|c| match c.field {
                Field::InMailbox => SmartConditionData {
                    field: index_of(c.field),
                    text: String::new(),
                    picked: MailboxChoice::parse(&c.value).iter().map(pick_id).collect(),
                },
                _ => SmartConditionData {
                    field: index_of(c.field),
                    text: c.value.clone(),
                    picked: Vec::new(),
                },
            })
            .collect(),
    }
}

fn mailbox_of(form: &SmartFormData) -> SmartMailbox {
    let modes = rules::unread_modes();
    SmartMailbox {
        trash_sent_without_asking: form.trash_sent_without_asking,
        unread_count: modes
            .get(form.unread as usize)
            .map(|(mode, ..)| *mode)
            .unwrap_or(UnreadCount::Hidden),
        id: form.id.clone(),
        name: form.name.trim().to_string(),
        account: form.account.clone().filter(|a| !a.is_empty()),
        match_all: form.match_all,
        conditions: form
            .conditions
            .iter()
            .map(|c| {
                let field = Field::ALL
                    .get(c.field as usize)
                    .copied()
                    .unwrap_or(Field::Subject);
                let value = match field {
                    Field::InMailbox => rules::mailbox_value(&c.picked),
                    _ => c.text.trim().to_string(),
                };
                Condition { field, value }
            })
            .collect(),
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the smart mailbox editor for the one called `id`, or a new
    /// one. Nothing for an id that is not there.
    pub async fn open_smart_editor(
        self: Arc<Self>,
        id: Option<String>,
    ) -> Result<Option<Arc<SmartEditorHandle>>, FfiError> {
        self.open_smart_with(id, None).await
    }

    /// The question before smart mailbox `id` goes.
    pub async fn smart_delete_question(
        &self,
        id: String,
    ) -> Result<Option<QuestionData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<QuestionData>> {
                Box::pin(async move {
                    let found = owned
                        .settings
                        .settings()
                        .smart_mailboxes
                        .iter()
                        .find(|m| m.id == id)
                        .cloned()?;
                    let (heading, body) = rules::delete_question(&found.name);
                    Some(QuestionData {
                        heading,
                        body,
                        verb: gettext("Delete"),
                        destructive: true,
                        token: 0,
                        remember: None,
                    })
                })
            },
        )
        .await
    }

    /// Deletes smart mailbox `id`, once the person said yes.
    pub fn delete_smart(&self, id: String) {
        self.post(move |owned| {
            owned.change_settings(Change::DeleteSmartMailbox(id));
        });
    }

    /// Moves smart mailbox `id` a place up or down.
    pub fn move_smart(&self, id: String, up: bool) {
        self.post(move |owned| {
            owned.change_settings(Change::MoveSmartMailbox {
                id,
                step: if up { -1 } else { 1 },
            });
        });
    }

    /// The sender's popover for `email`. `name` is what the message
    /// header calls them, for a sender in no address book.
    pub async fn sender_card(
        &self,
        email: String,
        name: Option<String>,
    ) -> Result<SenderCardData, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, SenderCardData> {
            Box::pin(async move {
                let book = owned.core.contacts();
                let found = {
                    let (book, email) = (book.clone(), email.clone());
                    owned
                        .core
                        .call(async move { book.card(&email).await })
                        .await
                        .unwrap_or_else(|err| {
                            tracing::warn!(error = %err, "could not read the contact");
                            None
                        })
                };
                let settings = owned.settings.settings();
                let contact = mailrs_client::contacts::card::card(
                    found,
                    &email,
                    name.as_deref(),
                    settings.is_vip(&email),
                    None,
                );
                let contact = crate::contacts::SenderContactData::of(contact, book.photo_dir());
                let is_vip = settings.is_vip(&email);
                let name = settings
                    .vips
                    .get(&email.to_lowercase())
                    .cloned()
                    .unwrap_or_default();
                SenderCardData {
                    vip_title: match is_vip {
                        true => gettext("Remove from VIPs"),
                        false => gettext("Add to VIPs"),
                    },
                    copy_title: gettext("Copy Address"),
                    new_message_title: gettext("New Message"),
                    address: email,
                    name,
                    is_vip,
                    contact,
                }
            })
        })
        .await
    }

    /// Adds `email` to the VIPs, or takes them off, and answers the line to
    /// say. `who` is the name the person knows them by.
    pub async fn toggle_vip(
        &self,
        email: String,
        name: String,
        who: String,
    ) -> Result<String, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, String> {
            Box::pin(async move {
                owned.change_settings(Change::ToggleVip {
                    email: email.clone(),
                    name,
                });
                let added = owned.settings.settings().is_vip(&email);
                vip_changed(added, &who)
            })
        })
        .await
    }
}

impl PenguinMail {
    #[cfg(feature = "fake")]
    pub async fn open_smart_editor_holding(
        self: Arc<Self>,
        id: Option<String>,
        hold: Arc<dyn SmartEditorHold>,
    ) -> Result<Option<Arc<SmartEditorHandle>>, FfiError> {
        self.open_smart_with(id, Some(hold)).await
    }

    async fn open_smart_with(
        self: Arc<Self>,
        id: Option<String>,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<SmartEditorHandle>>, FfiError> {
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    if let Some(wanted) = &id
                        && !owned
                            .settings
                            .settings()
                            .smart_mailboxes
                            .iter()
                            .any(|m| &m.id == wanted)
                    {
                        return false;
                    }
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.smarts.borrow_mut().insert(
                        key,
                        Rc::new(OpenSmart {
                            id,
                            closed: Cell::new(false),
                            #[cfg(feature = "fake")]
                            hold,
                        }),
                    );
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(SmartEditorHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl SmartEditorHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[cfg(feature = "fake")]
async fn held(open: &OpenSmart) {
    if let Some(hold) = &open.hold
        && let Some(wait) = hold.answering()
    {
        wait.await;
    }
}

#[cfg(not(feature = "fake"))]
async fn held(_open: &OpenSmart) {}

#[uniffi::export]
impl SmartEditorHandle {
    /// The form and what it offers to pick from.
    pub async fn load(&self) -> Result<Option<SmartEditorData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<SmartEditorData>> {
                Box::pin(async move {
                    let open = owned.smarts.borrow().get(&key).cloned()?;
                    let settings = owned.settings.settings();
                    let read = accounts::read(&owned.core, &settings).await.ok()?;
                    let mailbox = match &open.id {
                        Some(id) => settings.smart_mailboxes.iter().find(|m| &m.id == id).cloned()?,
                        None => rules::fresh(),
                    };
                    let emails: Vec<String> =
                        read.mail.iter().map(|(a, _)| a.email.clone()).collect();
                    let by_account: Vec<(String, Vec<String>)> = read
                        .mail
                        .iter()
                        .map(|(account, labels)| {
                            (
                                account.email.clone(),
                                labels
                                    .iter()
                                    .filter(|l| l.kind == mailrs_domain::LabelKind::User)
                                    .map(|l| l.name.clone())
                                    .collect(),
                            )
                        })
                        .collect();
                    let mut picks = rules::mailbox_picks(&by_account);
                    for condition in &mailbox.conditions {
                        if condition.field != Field::InMailbox {
                            continue;
                        }
                        for choice in MailboxChoice::parse(&condition.value) {
                            if !picks.iter().any(|p| p.choice == choice) {
                                picks.push(rules::leftover(&choice));
                            }
                        }
                    }
                    held(&open).await;
                    if open.closed.get() {
                        return None;
                    }
                    Some(SmartEditorData {
                        form: form_of(&mailbox),
                        choices: SmartChoicesData {
                            heading: rules::heading(open.id.is_some()),
                            verb: rules::verb(open.id.is_some()),
                            fields: Field::ALL
                                .iter()
                                .map(|f| SmartFieldData {
                                    title: f.label(),
                                    takes_value: f.takes_value(),
                                    in_mailbox: *f == Field::InMailbox,
                                })
                                .collect(),
                            accounts: emails,
                            all_accounts: gettext("All Accounts"),
                            matches: rules::match_modes().to_vec(),
                            unread_modes: rules::unread_modes()
                                .into_iter()
                                .map(|(_, title, explanation)| UnreadModeData { title, explanation })
                                .collect(),
                            picks: picks
                                .into_iter()
                                .map(|p| SmartPickData {
                                    id: pick_id(&p.choice),
                                    account: p.choice.account().map(str::to_string).unwrap_or_default(),
                                    title: p.title,
                                })
                                .collect(),
                            name_label: gettext("Name"),
                            accounts_label: gettext("Accounts"),
                            match_label: gettext("Match"),
                            unread_label: gettext("Unread count"),
                            trash_sent_label: gettext("Delete Sent Messages Without Asking"),
                            trash_sent_note: gettext(
                                "When deleting a conversation here, also move matching sent messages to Trash",
                            ),
                            conditions_label: gettext("Conditions"),
                            add_condition: gettext("Add Condition"),
                            remove_condition: gettext("Remove Condition"),
                            choose_mailboxes: gettext("Choose Mailboxes"),
                            new_condition: SmartConditionData {
                                field: index_of(rules::new_condition().field),
                                text: String::new(),
                                picked: Vec::new(),
                            },
                        },
                    })
                })
            })
            .await
    }

    /// Checks the form and saves it.
    pub async fn save(&self, form: SmartFormData) -> Result<SmartSaved, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, SmartSaved> {
                Box::pin(async move {
                    let Some(open) = owned.smarts.borrow().get(&key).cloned() else {
                        return SmartSaved::Nothing;
                    };
                    let mailbox = mailbox_of(&form);
                    if let Err(line) = rules::check(&mailbox) {
                        return SmartSaved::Problem { line };
                    }
                    let id = mailbox.id.clone();
                    owned.change_settings(Change::SaveSmartMailbox(Box::new(mailbox)));
                    held(&open).await;
                    match open.closed.get() {
                        true => SmartSaved::Nothing,
                        false => SmartSaved::Saved { id },
                    }
                })
            })
            .await
    }

    /// Closes the editor: an answer still on its way is dropped, and a
    /// save already made stays.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.smarts.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for SmartEditorHandle {
    fn drop(&mut self) {
        self.close();
    }
}
