//! The menu bar and the keyboard, for Swift: which commands the menus
//! carry and the key each shows, which single-letter key does what, and
//! the Dock's menu. The table of keys, the recorded ones and the policy
//! are `mailrs_client::shortcuts` and `mailrs_client::tray_menu`.

use std::rc::Rc;
use std::sync::Mutex;
use std::time::Instant;

use futures::future::LocalBoxFuture;
use mailrs_client::press::gates::{self, Marks};
use mailrs_client::shortcuts::edit::{KEYMAP, Keymap};
use mailrs_client::shortcuts::letters::{self, Letter};
use mailrs_client::shortcuts::mac::Press;
use mailrs_client::shortcuts::{Argument, Place, lines_for, names};
use mailrs_client::tray_menu::{self, AccountUnread, DockKind, MenuRow, TrayCommand, dock_rows};
use mailrs_domain::FlagColor;
use mailrs_domain::translate::gettext;

use crate::actions::CommandId;
use crate::listing::FlagColorKind;
use crate::settings::KeyPressData;
use crate::{FfiError, PenguinMail};

/// When the first key of a two-key sequence came. The keys are process-wide
/// as well, so this is too: one app has one keyboard.
static SEQUENCE: Mutex<Option<Instant>> = Mutex::new(None);

/// The menu a command belongs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MenuKind {
    File,
    Edit,
    View,
    Mailbox,
    Message,
    Window,
}

/// A key a menu item shows: the character it types, or for a key with no
/// character its GDK name ("Delete", "Return", "Left").
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyEquivalentData {
    pub key: String,
    pub command: bool,
    pub shift: bool,
    pub option: bool,
}

/// One command of the menu bar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuCommandData {
    pub id: CommandId,
    pub menu: MenuKind,
    /// The words before the selection says better ("Flag", "Mark as Read").
    pub title: String,
    pub key: Option<KeyEquivalentData>,
}

/// What a letter key asks for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LetterAction {
    Command {
        id: CommandId,
    },
    Compose,
    NextConversation,
    PreviousConversation,
    OpenFocused,
    SelectFocused,
    ClearSelection,
    BackToList,
    Search,
    SelectAll,
    Undo,
    /// Opens the picker of folders and labels as Move to.
    MoveTo,
    /// Go to the mailbox named `mailbox`: "inbox", "starred", "sent" and
    /// so on, as the table names them.
    GoTo {
        mailbox: String,
    },
    /// The first key of a two-key sequence: nothing yet, and the press is
    /// taken.
    Wait,
}

/// One of the View menu's text size commands. `step` is what
/// `step_text_size` takes: 1 for bigger, -1 for smaller, 0 for normal.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TextSizeCommandData {
    pub step: i32,
    pub title: String,
    pub key: Option<KeyEquivalentData>,
}

/// One row of the Dock menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DockRowKind {
    Inbox,
    NoUnread,
    MarkAllRead,
    NewMessage,
    CheckMail,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DockRowData {
    pub kind: DockRowKind,
    pub title: String,
    pub account: Option<i64>,
    pub enabled: bool,
}

/// What a row of the menu bar icon's menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MenuBarRowKind {
    /// Words only, such as "No unread mail" or when the next event is.
    Words,
    Separator,
    /// Shows the inbox of the account the row names.
    Inbox,
    /// Shows the calendar on `MenuBarMenuData::event`.
    Event,
    MarkAllRead,
    Open,
    NewMessage,
    CheckMail,
    CheckForUpdates,
    InstallUpdate,
    /// Opens the page of the release that is out.
    WhatsNew,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuBarRowData {
    pub kind: MenuBarRowKind,
    pub title: String,
    pub account: Option<i64>,
    pub enabled: bool,
}

/// The icon in the menu bar and its menu, as they are now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MenuBarMenuData {
    /// The setting: false takes the icon away.
    pub shown: bool,
    /// The icon carries its dot.
    pub unread: bool,
    /// The number beside the icon; empty with nothing unread.
    pub count: String,
    /// What a screen reader says for the icon.
    pub spoken: String,
    pub rows: Vec<MenuBarRowData>,
    pub event: Option<crate::calendar::EventSpotData>,
}

/// The table's action names for the commands the menus carry, and where
/// each belongs.
const COMMANDS: &[(CommandId, &str, MenuKind)] = &[
    (CommandId::Reply, "win.reply", MenuKind::Message),
    (CommandId::ReplyAll, "win.reply-all", MenuKind::Message),
    (CommandId::Forward, "win.forward", MenuKind::Message),
    (CommandId::ToggleFlag, "win.toggle-star", MenuKind::Message),
    (CommandId::ToggleRead, "win.toggle-read", MenuKind::Message),
    (CommandId::MarkRead, "win.mark-read", MenuKind::Message),
    (CommandId::MarkUnread, "win.mark-unread", MenuKind::Message),
    (CommandId::Mute, "win.mute", MenuKind::Message),
    (CommandId::Archive, "win.archive", MenuKind::Message),
    (CommandId::Trash, "win.trash", MenuKind::Message),
    (CommandId::Junk, "win.junk", MenuKind::Message),
    (CommandId::Label, "win.label", MenuKind::Message),
    (CommandId::AddTask, "win.add-task", MenuKind::Message),
    (CommandId::CreateRule, "win.create-rule", MenuKind::Message),
    (CommandId::Unsubscribe, "win.unsubscribe", MenuKind::Message),
    (
        CommandId::BlockSender,
        "win.block-sender",
        MenuKind::Message,
    ),
    (CommandId::OpenWindow, "win.open-window", MenuKind::Message),
    (CommandId::Print, "win.print", MenuKind::File),
    (CommandId::Export, "win.export", MenuKind::File),
    (CommandId::ViewSource, "win.view-source", MenuKind::View),
    (
        CommandId::AlwaysLoadImages,
        "win.always-load-images",
        MenuKind::View,
    ),
];

/// The text size commands, with the chord each has in the keys the person
/// recorded.
fn text_size_commands_in(map: &Keymap) -> Vec<TextSizeCommandData> {
    let command = |step, title: String, action| TextSizeCommandData {
        step,
        title,
        key: crate::calendar::spaces::action_chord(map, action),
    };
    vec![
        command(1, gettext("Make Text Bigger"), "win.zoom-in"),
        command(-1, gettext("Make Text Smaller"), "win.zoom-out"),
        command(0, gettext("Normal Text Size"), "win.zoom-reset"),
    ]
}

fn title(id: CommandId) -> String {
    let words = gates::words(None, Marks::default());
    match id {
        CommandId::Reply => gettext("Reply"),
        CommandId::ReplyAll => gettext("Reply All"),
        CommandId::Forward => gettext("Forward"),
        CommandId::ToggleFlag => words.flag,
        CommandId::ToggleRead => words.read,
        CommandId::MarkRead => gettext("Mark as Read"),
        CommandId::MarkUnread => gettext("Mark as Unread"),
        CommandId::Mute => words.mute,
        CommandId::Archive => gettext("Archive"),
        CommandId::Trash => words.trash,
        CommandId::Junk => words.junk,
        CommandId::Label => gettext("Labels"),
        CommandId::AddTask => gettext("Add Task…"),
        CommandId::CreateRule => gettext("Create Rule from This Message…"),
        CommandId::Unsubscribe => gettext("Unsubscribe"),
        CommandId::BlockSender => gettext("Block Sender…"),
        CommandId::OpenWindow => gettext("Open in New Window"),
        CommandId::Print => gettext("Print…"),
        CommandId::Export => gettext("Export…"),
        CommandId::ViewSource => gettext("View Source"),
        CommandId::AlwaysLoadImages => gettext("Always Load Images…"),
        _ => String::new(),
    }
}

/// The key a menu item for `action` shows under `map`: the first chord of
/// the action with Command in it, which a menu can carry. Single letters
/// and sequences are keys of the main window's own.
fn key_for(map: &Keymap, action: &str) -> Option<KeyEquivalentData> {
    key_with(map, action, None)
}

/// [`key_for`], for the key that hands `action` this `argument`, such as
/// the color of Flag Color.
fn key_with(map: &Keymap, action: &str, argument: Option<Argument>) -> Option<KeyEquivalentData> {
    lines_for(map.preset())
        .flat_map(|line| line.keys)
        .filter(|k| {
            k.action == action
                && !k.letter
                && k.argument == argument
                && matches!(k.place, Place::Main | Place::Both)
        })
        .find_map(|k| {
            let chord = map.chord_of(k);
            if !chord.primary() {
                return None;
            }
            let key = match names::char_of(chord.name()) {
                Some(c) if !c.is_control() => c.to_string(),
                _ => chord.name().to_string(),
            };
            Some(KeyEquivalentData {
                key,
                command: true,
                shift: chord.shift(),
                option: chord.alt(),
            })
        })
}

/// The key a window action shows in the menu bar under the keys now in
/// force.
pub(crate) fn key_of(action: &str) -> Option<KeyEquivalentData> {
    key_for(&KEYMAP.read().unwrap_or_else(|e| e.into_inner()), action)
}

fn menu_commands_in(map: &Keymap) -> Vec<MenuCommandData> {
    COMMANDS
        .iter()
        .filter(|(_, action, _)| map.offers(action))
        .map(|&(id, action, menu)| MenuCommandData {
            id,
            menu,
            title: title(id),
            key: key_for(map, action),
        })
        .collect()
}

fn action_of(name: &str, argument: Option<Argument>) -> Option<LetterAction> {
    if let Some((id, ..)) = COMMANDS.iter().find(|(_, action, _)| *action == name) {
        return Some(LetterAction::Command { id: *id });
    }
    Some(match name {
        "win.compose" => LetterAction::Compose,
        "win.next-conversation" => LetterAction::NextConversation,
        "win.previous-conversation" => LetterAction::PreviousConversation,
        "win.open-focused" => LetterAction::OpenFocused,
        "win.select-focused" => LetterAction::SelectFocused,
        "win.clear-selection" => LetterAction::ClearSelection,
        "win.back-to-list" => LetterAction::BackToList,
        "win.search" => LetterAction::Search,
        "win.select-all" => LetterAction::SelectAll,
        "win.undo" => LetterAction::Undo,
        "win.move-to" => LetterAction::MoveTo,
        "win.go-to" => match argument {
            Some(Argument::Text(mailbox)) => LetterAction::GoTo {
                mailbox: mailbox.to_string(),
            },
            _ => return None,
        },
        _ => return None,
    })
}

/// What `press` asks for under `map`, after a sequence began at `pending`.
fn letter_in(
    map: &Keymap,
    pending: Option<Instant>,
    now: Instant,
    press: &Press,
    typing: bool,
    text_selected: bool,
) -> (Option<LetterAction>, Option<Instant>) {
    // In the message itself, Command keys select and copy its text.
    if press.command && text_selected {
        return (None, None);
    }
    let (found, pending) = letters::press_in(map, pending, now, press, typing);
    let action = match found {
        // What the space on screen hides, the mail's own keys do nothing
        // to.
        Letter::Run(key)
            if letters::route(
                crate::calendar::on_screen(),
                key.action.trim_start_matches("win."),
            ) == letters::Route::Skip =>
        {
            None
        }
        Letter::Run(key) => action_of(key.action, key.argument),
        Letter::Wait => Some(LetterAction::Wait),
        Letter::None => None,
    };
    (action, pending)
}

/// One color of the Message menu's Flag Color, with its name and the key
/// Rust's table gives it (Option-Command-1 to 7, as in Mail).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FlagColorCommandData {
    pub color: FlagColorKind,
    pub title: String,
    pub key: Option<KeyEquivalentData>,
}

fn flag_color_commands_in(map: &Keymap) -> Vec<FlagColorCommandData> {
    FlagColor::ALL
        .into_iter()
        .map(|color| FlagColorCommandData {
            color: color.into(),
            title: color.name(),
            key: key_with(map, "win.flag-color", Some(Argument::Text(color.as_str()))),
        })
        .collect()
}

/// How many of the sidebar's mailboxes have a key of their own.
const NUMBERED_MAILBOXES: i32 = 9;

#[uniffi::export]
impl PenguinMail {
    /// The keys that open the first mailboxes the sidebar shows, from the
    /// top (Command-1 to 9), read again after a `SettingsChanged` that names
    /// the shortcuts. None for a place whose key the person took away.
    pub fn mailbox_keys(&self) -> Vec<Option<KeyEquivalentData>> {
        let map = KEYMAP.read().unwrap_or_else(|e| e.into_inner());
        (1..=NUMBERED_MAILBOXES)
            .map(|place| key_with(&map, "win.go-mailbox", Some(Argument::Number(place))))
            .collect()
    }

    /// The seven colors of Flag Color, with the key each shows, read again
    /// after a `SettingsChanged` that names the shortcuts.
    pub fn flag_color_commands(&self) -> Vec<FlagColorCommandData> {
        flag_color_commands_in(&KEYMAP.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Every command of the menu bar, with the key each shows, read again
    /// after a `SettingsChanged` that names the shortcuts.
    pub fn menu_commands(&self) -> Vec<MenuCommandData> {
        menu_commands_in(&KEYMAP.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// The View menu's text size commands, with the key each shows, read
    /// again after a `SettingsChanged` that names the shortcuts.
    pub fn text_size_commands(&self) -> Vec<TextSizeCommandData> {
        text_size_commands_in(&KEYMAP.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// What a key press in the main window asks for, if anything: a letter
    /// key, or the second key of a sequence. `typing` is true while a text
    /// field has the focus, and `text_selected` while the message's text
    /// does. A press answered here is taken. It answers at once, from the
    /// keys the owner applied, because a key monitor must say whether it
    /// took the press before the press goes on.
    pub fn letter(
        &self,
        press: KeyPressData,
        typing: bool,
        text_selected: bool,
    ) -> Option<LetterAction> {
        let press = Press {
            key_code: press.key_code,
            characters: press.characters,
            command: press.command,
            shift: press.shift,
            option: press.option,
            control: press.control,
        };
        let map = KEYMAP.read().unwrap_or_else(|e| e.into_inner());
        let mut pending = SEQUENCE.lock().unwrap_or_else(|e| e.into_inner());
        let (action, next) = letter_in(
            &map,
            *pending,
            Instant::now(),
            &press,
            typing,
            text_selected,
        );
        *pending = next;
        action
    }

    /// The Dock menu: each inbox with unread mail, then the commands.
    pub async fn dock_menu(&self) -> Result<Vec<DockRowData>, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, Vec<DockRowData>> {
            Box::pin(async move { dock(&owned).await })
        })
        .await
    }

    /// The menu bar icon with its menu, read again after `UnreadChanged`,
    /// `AccountsChanged`, `NextEventChanged`, `UpdateChanged` and a
    /// `SettingsChanged` naming `MenuBarIcon`.
    pub async fn menu_bar_menu(&self) -> Result<MenuBarMenuData, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, MenuBarMenuData> {
            Box::pin(async move { menu_bar(&owned).await })
        })
        .await
    }

    /// Marks the unread mail in every inbox read, and says how many
    /// conversations that was, in words for a toast.
    pub async fn mark_inboxes_read(&self) -> Result<String, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, String> {
            Box::pin(async move { mark_read(&owned).await })
        })
        .await
    }
}

/// Each mail account with its inbox's unread count.
async fn inboxes(owned: &Rc<crate::owner::Owned>) -> Vec<AccountUnread> {
    let settings = owned.settings.settings();
    let named: Vec<(i64, String)> = match crate::accounts::read(&owned.core, &settings).await {
        Ok(read) => read
            .mail
            .iter()
            .map(|(account, _)| (account.id, account.email.clone()))
            .collect(),
        Err(_) => Vec::new(),
    };
    owned.latest.accounts(&named)
}

async fn menu_bar(owned: &Rc<crate::owner::Owned>) -> MenuBarMenuData {
    let accounts = inboxes(owned).await;
    let unread = owned.latest.all_inboxes.get();
    let event = owned.next_card();
    let rows = tray_menu::menu_rows(tray_menu::Tray {
        unread,
        accounts: &accounts,
        event: event.as_ref().map(|e| (e.when.as_str(), e.what.as_str())),
        can_update: owned.updates.offers_check(),
        update: owned.updates.offered().as_deref(),
    });
    MenuBarMenuData {
        shown: owned.settings.settings().menu_bar_icon,
        unread: unread > 0,
        count: tray_menu::label(unread),
        spoken: tray_menu::title(unread),
        rows: rows.into_iter().filter_map(menu_bar_row).collect(),
        event: event.map(|e| e.spot),
    }
}

fn menu_bar_row(row: MenuRow) -> Option<MenuBarRowData> {
    let (kind, title, account, enabled) = match row {
        MenuRow::Separator => (MenuBarRowKind::Separator, String::new(), None, false),
        MenuRow::Disabled { label } => (MenuBarRowKind::Words, label, None, false),
        MenuRow::Item {
            label,
            enabled,
            command,
        } => {
            let (kind, account) = match command {
                TrayCommand::OpenInbox(id) => (MenuBarRowKind::Inbox, Some(id)),
                TrayCommand::ShowEvent => (MenuBarRowKind::Event, None),
                TrayCommand::ReadAll => (MenuBarRowKind::MarkAllRead, None),
                TrayCommand::Open => (MenuBarRowKind::Open, None),
                TrayCommand::Compose => (MenuBarRowKind::NewMessage, None),
                TrayCommand::Check => (MenuBarRowKind::CheckMail, None),
                TrayCommand::Quit => (MenuBarRowKind::Quit, None),
                TrayCommand::CheckForUpdates => (MenuBarRowKind::CheckForUpdates, None),
                TrayCommand::WhatsNew => (MenuBarRowKind::WhatsNew, None),
                TrayCommand::InstallUpdate => (MenuBarRowKind::InstallUpdate, None),
                // A click on the icon opens its menu here.
                TrayCommand::Toggle => return None,
            };
            (kind, label, account, enabled)
        }
    };
    Some(MenuBarRowData {
        kind,
        title,
        account,
        enabled,
    })
}

async fn dock(owned: &Rc<crate::owner::Owned>) -> Vec<DockRowData> {
    let accounts = inboxes(owned).await;
    dock_rows(&accounts, owned.latest.all_inboxes.get())
        .into_iter()
        .map(|row| DockRowData {
            kind: match row.kind {
                DockKind::Inbox => DockRowKind::Inbox,
                DockKind::NoUnread => DockRowKind::NoUnread,
                DockKind::MarkAllRead => DockRowKind::MarkAllRead,
                DockKind::NewMessage => DockRowKind::NewMessage,
                DockKind::CheckMail => DockRowKind::CheckMail,
            },
            title: row.title,
            account: row.account,
            enabled: row.enabled,
        })
        .collect()
}

async fn mark_read(owned: &Rc<crate::owner::Owned>) -> String {
    let settings = owned.settings.settings();
    let Ok(read) = crate::accounts::read(&owned.core, &settings).await else {
        return String::new();
    };
    let accounts = read.mail.iter().map(|(account, _)| account.id).collect();
    let marked = owned.core.read_inboxes(accounts).await;
    for (account, error) in &marked.failed {
        tracing::warn!(account, error, "could not mark all inbox mail read");
    }
    match marked.failed.first() {
        Some((_, reason)) => mailrs_domain::translate::fill(
            &gettext("Could not mark all mail as read: {reason}"),
            &[("reason", reason)],
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_client::settings::ShortcutPreset;

    use super::*;

    /// A letter with no answer goes on to the list, which jumps to the
    /// row that starts with it.
    #[test]
    fn every_letter_key_has_an_answer() {
        for key in lines_for(ShortcutPreset::Gmail).flat_map(|line| line.keys) {
            if key.letter {
                assert!(
                    action_of(key.action, key.argument).is_some(),
                    "{} runs {}",
                    key.trigger,
                    key.action
                );
            }
        }
    }
}
