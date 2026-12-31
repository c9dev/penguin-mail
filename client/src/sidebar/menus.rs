//! The menus of the sidebar's rows and account headings, as data: which
//! items, in which order, in which sections, and whether each is on.
//!
//! The Mac app builds its menus from this. The GTK sidebar still decides
//! its own in `app/src/ui/sidebar/`, so a change to one belongs in both
//! until it reads this too.

use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, Folder, Provider};
use mailrs_sync::{Mailbox, Offers};

use crate::format::{PALETTE, label_color_name, palette_name};
use crate::offered::{Filing, account_menu_actions};
use crate::sidebar::tree::Moves;
use mailrs_sync::mailbox::Standard;

/// What an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemId {
    CheckMail,
    AutomaticReply,
    Signature,
    Rules,
    HideMyEmail,
    NewFolder,
    ManageFolders,
    Rename,
    Color(usize),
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

/// One item of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    pub title: String,
    /// An item that is off is hidden: the account lacks what it opens.
    pub on: bool,
    /// The item takes something away for good, so the menu marks it.
    pub destructive: bool,
    pub children: Vec<Item>,
}

/// A menu: runs of items, with a separator between runs.
pub type Menu = Vec<Vec<Item>>;

fn item(id: ItemId, title: String, on: bool) -> Item {
    Item {
        id,
        title,
        on,
        destructive: false,
        children: Vec::new(),
    }
}

/// The menu of a standard or role mailbox row: Mark All as Read, and Empty
/// Trash or Empty Junk on those two. An account's own Inbox also offers to
/// mute its notifications, or to turn them back on when `muted`. Marks,
/// searches and saved views list no one folder, so they have none; labels
/// have their own menu. `empty_junk` is false for a Junk the account lacks.
pub fn folder(mailbox: &Mailbox, empty_junk: bool, muted: bool) -> Menu {
    if !matches!(
        mailbox,
        Mailbox::Unified(_) | Mailbox::Standard { .. } | Mailbox::Folder { .. }
    ) || mailbox.read_all_scope().is_none()
    {
        return Vec::new();
    }
    let mut reading = vec![item(ItemId::MarkAllRead, gettext("Mark All as Read"), true)];
    if matches!(
        mailbox,
        Mailbox::Standard {
            which: Standard::Inbox,
            ..
        }
    ) {
        reading.push(match muted {
            true => item(ItemId::UnmuteInbox, gettext("Unmute Notifications"), true),
            false => item(ItemId::MuteInbox, gettext("Mute Notifications"), true),
        });
    }
    let mut menu = vec![reading];
    if let Mailbox::Folder { folder, .. } = mailbox {
        let emptying = match folder {
            Folder::Trash => Some(item(ItemId::EmptyTrash, gettext("Empty Trash…"), true)),
            Folder::Junk if empty_junk => {
                Some(item(ItemId::EmptyJunk, gettext("Empty Junk…"), true))
            }
            _ => None,
        };
        if let Some(mut emptying) = emptying {
            emptying.destructive = true;
            menu.push(vec![emptying]);
        }
    }
    menu
}

/// A label's menu: Mark All as Read where it holds mail, Rename, a new one
/// inside it, its Color where the account's labels take one, Move Up and
/// Move Down where they would move it, and Delete.
pub fn label(filing: Filing, holds_mail: bool, moves: Moves, label_colors: bool) -> Menu {
    let mut menu = Menu::new();
    if holds_mail {
        menu.push(vec![item(
            ItemId::MarkAllRead,
            gettext("Mark All as Read"),
            true,
        )]);
    }
    let mut edit = vec![
        item(ItemId::Rename, gettext("Rename…"), true),
        item(ItemId::NewInside, filing.new_inside_item(), true),
    ];
    if label_colors {
        let mut colors = item(ItemId::Color(0), gettext("Color"), true);
        colors.children = (0..PALETTE_LABELS)
            .map(|index| item(ItemId::Color(index), label_color_name(index), true))
            .collect();
        edit.push(colors);
    }
    menu.push(edit);
    let mut order = Vec::new();
    if moves.up {
        order.push(item(ItemId::MoveUp, gettext("Move Up"), true));
    }
    if moves.down {
        order.push(item(ItemId::MoveDown, gettext("Move Down"), true));
    }
    if !order.is_empty() {
        menu.push(order);
    }
    let mut delete = item(ItemId::DeleteLabel, gettext("Delete…"), true);
    delete.destructive = true;
    menu.push(vec![delete]);
    menu
}

/// A smart mailbox's menu: Edit, Move Up and Move Down, and Delete.
pub fn smart() -> Menu {
    let mut delete = item(ItemId::DeleteSmart, gettext("Delete…"), true);
    delete.destructive = true;
    vec![
        vec![item(ItemId::EditSmart, gettext("Edit…"), true)],
        vec![
            item(ItemId::MoveUp, gettext("Move Up"), true),
            item(ItemId::MoveDown, gettext("Move Down"), true),
        ],
        vec![delete],
    ]
}

/// How many colors a label takes.
const PALETTE_LABELS: usize = crate::format::LABEL_COLORS.len();

/// The menu of a VIP's row.
pub fn vip() -> Menu {
    vec![vec![item(
        ItemId::RemoveVip,
        gettext("Remove from VIPs"),
        true,
    )]]
}

/// An account heading's menu. `not_downloading` is on while the store holds
/// a message a POP3 server refused three times, `switchable` while a look
/// found a JMAP session for this IMAP account.
pub fn heading(account: &Account, offers: Offers, not_downloading: bool, switchable: bool) -> Menu {
    let new_folder = item(ItemId::NewFolder, Filing::of([offers]).new_item(), true);
    let rename = item(ItemId::Rename, gettext("Rename…"), true);
    let mut colors = item(ItemId::Color(0), gettext("Color"), true);
    colors.children = (0..PALETTE.len())
        .map(|index| item(ItemId::Color(index), palette_name(index), true))
        .collect();
    // Imported mail has no server or settings. This may be its only copy
    // and nothing here exports it, so there is no Remove either.
    if account.provider == Provider::Local {
        return vec![vec![new_folder], vec![rename, colors]];
    }
    let mut settings = Vec::new();
    let own = account_menu_actions(offers);
    let on = |name: &str| {
        own.iter()
            .find(|(n, _)| *n == name)
            .is_some_and(|(_, on)| *on)
    };
    settings.push(item(
        ItemId::AutomaticReply,
        gettext("Automatic Reply…"),
        on("vacation"),
    ));
    settings.push(item(ItemId::Signature, gettext("Signature…"), true));
    settings.push(item(ItemId::Rules, gettext("Rules…"), on("rules")));
    settings.push(item(
        ItemId::HideMyEmail,
        gettext("Hide My Email…"),
        on("hide-my-email"),
    ));
    settings.push(new_folder);
    settings.push(item(
        ItemId::ManageFolders,
        gettext("Manage Folders…"),
        account.provider == Provider::Imap,
    ));
    let mut remove = item(ItemId::RemoveAccount, gettext("Remove Account…"), true);
    remove.destructive = true;
    vec![
        vec![item(ItemId::CheckMail, gettext("Check for Mail"), true)],
        settings,
        vec![
            rename,
            colors,
            item(ItemId::MoveUp, gettext("Move Up"), true),
            item(ItemId::MoveDown, gettext("Move Down"), true),
        ],
        vec![
            item(ItemId::SignInAgain, gettext("Sign In Again…"), true),
            item(ItemId::SwitchToJmap, gettext("Switch to JMAP…"), switchable),
            item(
                ItemId::NotDownloading,
                gettext("Messages That Will Not Download…"),
                not_downloading,
            ),
        ],
        vec![remove],
    ]
}

#[cfg(test)]
mod tests {
    use mailrs_domain::AccountState;

    use super::*;

    fn account(provider: Provider) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "ann@example.com".into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    fn titles(menu: &Menu) -> Vec<Vec<&str>> {
        menu.iter()
            .map(|run| run.iter().map(|item| item.title.as_str()).collect())
            .collect()
    }

    fn find(menu: &Menu, id: ItemId) -> &Item {
        menu.iter()
            .flatten()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("no {id:?}"))
    }

    fn trash() -> Mailbox {
        Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Trash,
        }
    }

    #[test]
    fn an_imap_account_offers_manage_folders() {
        let imap = heading(&account(Provider::Imap), Offers::EVERYTHING, false, false);
        assert!(find(&imap, ItemId::ManageFolders).on);
        let gmail = heading(&account(Provider::Gmail), Offers::EVERYTHING, false, false);
        assert!(
            !find(&gmail, ItemId::ManageFolders).on,
            "only IMAP keeps subscriptions"
        );
    }

    #[test]
    fn imported_mail_offers_a_folder_a_name_and_a_color() {
        let place = heading(&account(Provider::Local), Offers::EVERYTHING, false, false);
        assert_eq!(
            titles(&place),
            [vec!["New Label…"], vec!["Rename…", "Color"]]
        );
    }

    #[test]
    fn empty_junk_shows_only_with_a_junk_folder() {
        let junk = Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Junk,
        };
        assert!(
            folder(&junk, true, false)
                .iter()
                .flatten()
                .any(|i| i.id == ItemId::EmptyJunk)
        );
        assert!(
            !folder(&junk, false, false)
                .iter()
                .flatten()
                .any(|i| i.id == ItemId::EmptyJunk)
        );
    }

    #[test]
    fn the_trash_menu_ends_with_a_destructive_empty() {
        let menu = folder(&trash(), true, false);
        assert_eq!(
            titles(&menu),
            [vec!["Mark All as Read"], vec!["Empty Trash…"]]
        );
        assert!(find(&menu, ItemId::EmptyTrash).destructive);
    }

    #[test]
    fn mute_shows_only_on_an_accounts_own_inbox() {
        let own = Mailbox::Standard {
            account_id: 1,
            which: Standard::Inbox,
        };
        let menu = folder(&own, true, false);
        assert_eq!(find(&menu, ItemId::MuteInbox).title, "Mute Notifications");
        let muted = folder(&own, true, true);
        assert_eq!(
            find(&muted, ItemId::UnmuteInbox).title,
            "Unmute Notifications"
        );
        let all = folder(&Mailbox::Unified(Standard::Inbox), true, false);
        assert!(
            !all.iter()
                .flatten()
                .any(|i| matches!(i.id, ItemId::MuteInbox | ItemId::UnmuteInbox))
        );
    }

    #[test]
    fn sign_in_again_is_always_in_the_heading_menu() {
        for provider in [Provider::Gmail, Provider::Imap, Provider::Pop3] {
            let menu = heading(&account(provider), Offers::EVERYTHING, false, false);
            assert!(find(&menu, ItemId::SignInAgain).on, "{provider:?}");
        }
    }

    #[test]
    fn the_heading_menu_follows_the_gtk_order() {
        let menu = heading(&account(Provider::Imap), Offers::EVERYTHING, true, true);
        assert_eq!(
            titles(&menu)[0..1],
            [vec!["Check for Mail"]],
            "Check for Mail leads"
        );
        let all: Vec<&str> = menu.iter().flatten().map(|i| i.title.as_str()).collect();
        let at = |title: &str| all.iter().position(|t| *t == title).unwrap();
        assert!(at("Automatic Reply…") < at("Rename…"));
        assert!(at("Move Down") < at("Sign In Again…"));
        assert_eq!(*all.last().unwrap(), "Remove Account…");
        assert!(find(&menu, ItemId::RemoveAccount).destructive);
        assert_eq!(find(&menu, ItemId::Color(0)).children.len(), PALETTE.len());
    }

    #[test]
    fn items_the_account_lacks_are_off() {
        let none = Offers {
            rules: false,
            auto_reply: false,
            masked_email: false,
            ..Offers::EVERYTHING
        };
        let menu = heading(&account(Provider::Imap), none, false, false);
        assert!(!find(&menu, ItemId::AutomaticReply).on);
        assert!(!find(&menu, ItemId::Rules).on);
        assert!(!find(&menu, ItemId::HideMyEmail).on);
        assert!(!find(&menu, ItemId::NotDownloading).on);
        assert!(!find(&menu, ItemId::SwitchToJmap).on);
    }

    #[test]
    fn a_label_menu_follows_the_gtk_order() {
        let moves = Moves {
            up: true,
            down: false,
        };
        let menu = label(Filing::Labels, true, moves, true);
        assert_eq!(
            titles(&menu),
            [
                vec!["Mark All as Read"],
                vec!["Rename…", "New Label Inside…", "Color"],
                vec!["Move Up"],
                vec!["Delete…"],
            ]
        );
        assert!(find(&menu, ItemId::DeleteLabel).destructive);
        assert_eq!(find(&menu, ItemId::Color(0)).children.len(), PALETTE_LABELS);
    }

    #[test]
    fn a_group_of_folders_has_nothing_to_mark_and_no_color_without_support() {
        let none = Moves {
            up: false,
            down: false,
        };
        let menu = label(Filing::Folders, false, none, false);
        assert_eq!(
            titles(&menu),
            [vec!["Rename…", "New Folder Inside…"], vec!["Delete…"]]
        );
    }

    #[test]
    fn a_smart_mailbox_menu_follows_the_gtk_order() {
        assert_eq!(
            titles(&smart()),
            [vec!["Edit…"], vec!["Move Up", "Move Down"], vec!["Delete…"]]
        );
        assert!(find(&smart(), ItemId::DeleteSmart).destructive);
    }

    #[test]
    fn a_search_or_a_mark_has_no_menu() {
        assert!(folder(&Mailbox::Outbox, true, false).is_empty());
        assert!(folder(&Mailbox::Reminders, true, false).is_empty());
    }
}
