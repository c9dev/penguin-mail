//! The menus of the sidebar's rows and account headings, Emptying a Trash,
//! Mark All as Read and the other things those menus do, for Swift.
//!
//! Which items a menu holds and in what order is
//! `mailrs_client::sidebar::menus`, which the GTK sidebar reads too; the
//! words of Empty Trash are `mailrs_client::empty_folder`.

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use mailrs_client::empty_folder::Words;
use mailrs_client::offered::failing_lines;
use mailrs_client::settings::Change;
use mailrs_client::sidebar::menus::{self, ItemId};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{Account, AccountId, Folder};
use mailrs_sync::{Emptiable, MailAction, Mailbox, TriageAction};

use crate::accounts::{self, MailboxKey};
use crate::actions::{ActOutcome, QuestionData};
use crate::events::EngineEvent;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// What an item of a menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MenuItemKind {
    CheckMail,
    AutomaticReply,
    Signature,
    Rules,
    HideMyEmail,
    NewFolder,
    ManageFolders,
    Rename,
    /// The Color item, whose choices are its children.
    Color,
    MoveUp,
    MoveDown,
    SignInAgain,
    SwitchToJmap,
    NotDownloading,
    RemoveAccount,
    MarkAllRead,
    MuteInbox,
    UnmuteInbox,
    EmptyTrash,
    EmptyJunk,
    RemoveVip,
    NewInside,
    DeleteLabel,
    EditSmart,
    DeleteSmart,
}

/// One choice under an item: a color of the palette.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuChoiceData {
    pub index: u32,
    pub title: String,
}

/// One item of a menu.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuItemData {
    pub id: MenuItemKind,
    pub title: String,
    /// An item that is off is left out: the account lacks what it opens.
    pub on: bool,
    pub destructive: bool,
    pub choices: Vec<MenuChoiceData>,
    /// A separator sits above this item: it begins a new run.
    pub separator_before: bool,
}

/// The messages a POP3 server would not hand over.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FailingData {
    pub heading: String,
    pub body: String,
    pub lines: Vec<String>,
}

fn kind(id: ItemId) -> MenuItemKind {
    match id {
        ItemId::CheckMail => MenuItemKind::CheckMail,
        ItemId::AutomaticReply => MenuItemKind::AutomaticReply,
        ItemId::Signature => MenuItemKind::Signature,
        ItemId::Rules => MenuItemKind::Rules,
        ItemId::HideMyEmail => MenuItemKind::HideMyEmail,
        ItemId::NewFolder => MenuItemKind::NewFolder,
        ItemId::ManageFolders => MenuItemKind::ManageFolders,
        ItemId::Rename => MenuItemKind::Rename,
        ItemId::Color(_) => MenuItemKind::Color,
        ItemId::MoveUp => MenuItemKind::MoveUp,
        ItemId::MoveDown => MenuItemKind::MoveDown,
        ItemId::SignInAgain => MenuItemKind::SignInAgain,
        ItemId::SwitchToJmap => MenuItemKind::SwitchToJmap,
        ItemId::NotDownloading => MenuItemKind::NotDownloading,
        ItemId::RemoveAccount => MenuItemKind::RemoveAccount,
        ItemId::MarkAllRead => MenuItemKind::MarkAllRead,
        ItemId::MuteInbox => MenuItemKind::MuteInbox,
        ItemId::UnmuteInbox => MenuItemKind::UnmuteInbox,
        ItemId::EmptyTrash => MenuItemKind::EmptyTrash,
        ItemId::EmptyJunk => MenuItemKind::EmptyJunk,
        ItemId::RemoveVip => MenuItemKind::RemoveVip,
        ItemId::NewInside => MenuItemKind::NewInside,
        ItemId::DeleteLabel => MenuItemKind::DeleteLabel,
        ItemId::EditSmart => MenuItemKind::EditSmart,
        ItemId::DeleteSmart => MenuItemKind::DeleteSmart,
    }
}

fn flat(menu: menus::Menu) -> Vec<MenuItemData> {
    let mut out = Vec::new();
    for (run, items) in menu.into_iter().enumerate() {
        for (at, item) in items.into_iter().enumerate() {
            out.push(MenuItemData {
                id: kind(item.id),
                title: item.title,
                on: item.on,
                destructive: item.destructive,
                choices: item
                    .children
                    .into_iter()
                    .filter_map(|child| match child.id {
                        ItemId::Color(index) => Some(MenuChoiceData {
                            index: index as u32,
                            title: child.title,
                        }),
                        _ => None,
                    })
                    .collect(),
                separator_before: run > 0 && at == 0,
            });
        }
    }
    out
}

/// The accounts a mailbox row reaches, with a folder of the kind: the
/// row's own account, or every account with mail.
async fn reached(owned: &Owned, account: Option<AccountId>) -> Vec<Account> {
    let settings = owned.settings.settings();
    match accounts::read(&owned.core, &settings).await {
        Ok(read) => read
            .mail
            .into_iter()
            .map(|(account, _)| account)
            .filter(|a| account.is_none_or(|id| id == a.id))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// A label's own menu, or nothing for a label that is gone.
fn label_menu(
    owned: &Owned,
    read: &accounts::Read,
    account: AccountId,
    id: &str,
) -> Vec<MenuItemData> {
    let Some((_, labels)) = read.mail.iter().find(|(a, _)| a.id == account) else {
        return Vec::new();
    };
    let Some(found) = labels.iter().find(|l| l.id == id) else {
        return Vec::new();
    };
    let offers = mailrs_client::offered::offers_for(
        owned
            .core
            .account(account)
            .as_ref()
            .map(|sync| sync.services()),
    );
    let positions = read.positions.get(&account).cloned().unwrap_or_default();
    let rows = mailrs_client::sidebar::tree::label_rows(labels, &positions);
    let moves = mailrs_client::sidebar::tree::moves(&rows, id);
    flat(menus::label(
        mailrs_client::offered::Filing::of([offers]),
        found.kind != mailrs_domain::LabelKind::Group,
        moves,
        offers.label_colors,
    ))
}

fn emptiable(mailbox: &Mailbox) -> Option<(Option<AccountId>, Emptiable)> {
    match mailbox {
        Mailbox::Folder {
            account_id,
            folder: Folder::Trash,
        } => Some((*account_id, Emptiable::Trash)),
        Mailbox::Folder {
            account_id,
            folder: Folder::Junk,
        } => Some((*account_id, Emptiable::Junk)),
        _ => None,
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The menu of a sidebar row: Mark All as Read, Empty Trash and the
    /// rest, or nothing for a row that has none.
    pub async fn row_menu(&self, key: MailboxKey) -> Result<Vec<MenuItemData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Vec<MenuItemData>, FfiError>> {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    if let MailboxKey::Vip { .. } = key {
                        return Ok(flat(menus::vip()));
                    }
                    if let MailboxKey::Smart { .. } = key {
                        return Ok(flat(menus::smart()));
                    }
                    let read = accounts::read(&owned.core, &settings)
                        .await
                        .map_err(FfiError::failed)?;
                    if let MailboxKey::Label { account, id } = &key {
                        return Ok(label_menu(&owned, &read, *account, id));
                    }
                    let mailbox = key.mailbox(&read.mail, &settings);
                    let actions = owned.core.actions();
                    let empty_junk = match &mailbox {
                        Mailbox::Folder {
                            account_id: Some(id),
                            folder: Folder::Junk,
                        } => actions.has_mailbox(*id, Emptiable::Junk),
                        Mailbox::Folder {
                            account_id: None,
                            folder: Folder::Junk,
                        } => read
                            .mail
                            .iter()
                            .any(|(a, _)| actions.has_mailbox(a.id, Emptiable::Junk)),
                        _ => true,
                    };
                    let muted = matches!(&mailbox, Mailbox::Standard { account_id, .. }
                        if settings.muted_inboxes.contains(account_id));
                    Ok(flat(menus::folder(&mailbox, empty_junk, muted)))
                })
            },
        )
        .await?
    }

    /// The menu of an account's heading.
    pub async fn heading_menu(&self, account: i64) -> Result<Vec<MenuItemData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Vec<MenuItemData>, FfiError>> {
                Box::pin(async move {
                    let Some(found) = reached(&owned, Some(account)).await.into_iter().next()
                    else {
                        return Ok(Vec::new());
                    };
                    let running = owned.core.account(account);
                    let offers = mailrs_client::offered::offers_for(
                        running.as_ref().map(|sync| sync.services()),
                    );
                    let failing = owned
                        .core
                        .read(move |c| mailrs_store::pop3::failing(c, account))
                        .await
                        .map(|failing| !failing.is_empty())
                        .unwrap_or(false);
                    let switchable = owned.core.switchable().contains(&account);
                    Ok(flat(menus::heading(&found, offers, failing, switchable)))
                })
            },
        )
        .await?
    }

    /// The question before Empty Trash or Empty Junk on the folder `key`
    /// names, or nothing when no account has such a folder to empty.
    pub async fn empty_question(&self, key: MailboxKey) -> Result<Option<QuestionData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Option<QuestionData>, FfiError>> {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let read = accounts::read(&owned.core, &settings)
                        .await
                        .map_err(FfiError::failed)?;
                    let Some((account, which)) = emptiable(&key.mailbox(&read.mail, &settings))
                    else {
                        return Ok(None);
                    };
                    let actions = owned.core.actions();
                    let emails: Vec<String> = reached(&owned, account)
                        .await
                        .into_iter()
                        .filter(|a| actions.has_mailbox(a.id, which))
                        .map(|a| a.email)
                        .collect();
                    if emails.is_empty() {
                        return Ok(None);
                    }
                    let words = Words::of(which);
                    Ok(Some(QuestionData {
                        heading: words.heading.clone(),
                        body: words.question(&emails),
                        verb: words.verb.clone(),
                        destructive: true,
                        token: 0,
                        remember: None,
                    }))
                })
            },
        )
        .await?
    }

    /// Empties the folder `key` names for the accounts that have one, once
    /// the person said yes. Answers one line per account.
    pub async fn empty(&self, key: MailboxKey) -> Result<Vec<String>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Vec<String>, FfiError>> {
                Box::pin(async move { empty(&owned, key).await })
            },
        )
        .await?
    }

    /// Marks every unread message of the folder `key` names read, in one
    /// Undo.
    pub async fn mark_all_read(&self, key: MailboxKey) -> Result<ActOutcome, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(async move { mark_all_read(&owned, key).await })
            },
        )
        .await?
    }

    /// Takes the address off the VIP list.
    pub fn remove_vip(&self, email: String) {
        self.post(move |owned| {
            owned.change_settings(Change::SetVip {
                email,
                name: String::new(),
                add: false,
            });
        });
    }

    /// Mutes or unmutes notifications for the account's Inbox.
    pub fn set_inbox_muted(&self, account: i64, muted: bool) {
        self.post(move |owned| {
            owned.change_settings(Change::InboxMuted { account, muted });
        });
    }

    /// Checks the account for mail now, or every account.
    pub fn check_mail(&self, account: Option<i64>) {
        self.post(move |owned| match account {
            Some(id) => owned.core.poke(id),
            None => owned.core.poke_all(),
        });
    }

    /// Moves the account up (negative) or down (positive) among the
    /// accounts with mail.
    pub async fn move_account(&self, account: i64, step: i32) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let mail = reached(&owned, None).await;
                let Some(found) = mail.iter().find(|a| a.id == account) else {
                    return;
                };
                owned.change_settings(Change::MoveAccount {
                    emails: mail.iter().map(|a| a.email.clone()).collect(),
                    email: found.email.clone(),
                    step: step as isize,
                });
            })
        })
        .await
    }

    /// The messages a POP3 server would not hand over, with the words to
    /// show them in; nothing for an account that has none.
    pub async fn not_downloading(&self, account: i64) -> Result<Option<FailingData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<FailingData>> {
                Box::pin(async move {
                    let found = reached(&owned, Some(account)).await.into_iter().next()?;
                    let failing = owned
                        .core
                        .read(move |c| mailrs_store::pop3::failing(c, account))
                        .await
                        .ok()?;
                    Some(FailingData {
                        heading: gettext("Messages That Will Not Download"),
                        body: fill(
                            &gettext("Penguin Mail could not download these from {address}'s server. It tries again at each check, except for a message too large to download."),
                            &[("address", &found.email)],
                        ),
                        lines: failing_lines(&failing),
                    })
                })
            },
        )
        .await
    }
}

async fn empty(owned: &Rc<Owned>, key: MailboxKey) -> Result<Vec<String>, FfiError> {
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let Some((account, which)) = emptiable(&key.mailbox(&read.mail, &settings)) else {
        return Ok(Vec::new());
    };
    let actions = owned.core.actions();
    let accounts: Vec<Account> = reached(owned, account)
        .await
        .into_iter()
        .filter(|a| actions.has_mailbox(a.id, which))
        .collect();
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let words = Words::of(which);
    let ids: Vec<AccountId> = accounts.iter().map(|a| a.id).collect();
    let names = accounts
        .iter()
        .map(|a| a.email.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let results = owned
        .core
        .call(async move { Ok::<_, mailrs_sync::SyncError>(actions.empty_all(&ids, which).await) })
        .await;
    owned.core.forget_remote();
    for list in owned.open_lists() {
        list.everything();
    }
    owned.listener.changed(EngineEvent::CountsStale);
    let results = match results {
        Ok(results) => results,
        Err(error) => {
            return Ok(vec![fill(
                &words.failed,
                &[("account", &names), ("reason", &error.to_string())],
            )]);
        }
    };
    Ok(accounts
        .iter()
        .zip(&results)
        .map(|(account, result)| words.line(&account.email, result).0)
        .collect())
}

async fn mark_all_read(owned: &Rc<Owned>, key: MailboxKey) -> Result<ActOutcome, FfiError> {
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let mailbox = key.mailbox(&read.mail, &settings);
    let Some((account, set)) = mailbox.read_all_scope() else {
        return Ok(ActOutcome::default());
    };
    let folders: Vec<_> = reached(owned, account)
        .await
        .into_iter()
        .map(|a| (a.id, set.clone()))
        .collect();
    let marked = owned.core.read_folders(folders).await;
    for (account, error) in &marked.failed {
        tracing::warn!(account, error, "could not mark all mail in a folder read");
    }
    let failure = marked.failed.first().map(|(_, reason)| {
        fill(
            &gettext("Could not mark all mail as read: {reason}"),
            &[("reason", reason)],
        )
    });
    if marked.read == 0 {
        return Ok(ActOutcome {
            toast: Some(failure.unwrap_or_else(|| gettext("No unread messages"))),
            ..ActOutcome::default()
        });
    }
    for list in owned.open_lists() {
        list.everything();
    }
    owned.listener.changed(EngineEvent::CountsStale);
    let text = fill_plural(
        "Marked {count} message as read",
        "Marked {count} messages as read",
        marked.read,
        &[("count", &marked.read.to_string())],
    );
    // One toast with the Undo button, so a later toast cannot cover it.
    let message = match failure {
        Some(failure) => fill(
            &gettext("{marked}. {failure}"),
            &[("marked", &text), ("failure", &failure)],
        ),
        None => text,
    };
    let action = MailAction::Triage(TriageAction::MarkRead);
    let (run, token, ending, _) =
        owned
            .undos
            .announce(&owned.in_flight, &action, 1, Some(message.clone()));
    let _ = run.finish(marked.recorded);
    drop(ending);
    Ok(ActOutcome {
        toast: Some(message),
        undo: marked.recorded.map(|_| token),
        ..ActOutcome::default()
    })
}
