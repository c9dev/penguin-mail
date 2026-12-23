//! The menus that show unread mail outside the window: the tray's on Linux
//! and Windows, the menu bar icon's on a Mac, and the Mac Dock's. The
//! accounts with unread mail come first, then what the menu does.

use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext};

/// What the tray says it is holding. A screen reader reads the title, so
/// the count is a sentence rather than a number beside a word.
pub fn summary(unread: i64) -> String {
    match unread {
        ..=0 => gettext("No unread mail"),
        n => fill_plural(
            "{count} unread message",
            "{count} unread messages",
            n as usize,
            &[("count", &n.to_string())],
        ),
    }
}

/// One account's line in the tray menu. The count sat two spaces after
/// the address, which reads out as a bare number.
pub fn account_line(email: &str, unread: i64) -> String {
    match unread {
        ..=0 => email.to_string(),
        n => fill_plural(
            "{account}, {count} unread message",
            "{account}, {count} unread messages",
            n as usize,
            &[("account", email), ("count", &n.to_string())],
        ),
    }
}

/// One account's unread INBOX count, with what the tray needs to name it
/// and to open it.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountUnread {
    pub id: AccountId,
    pub email: String,
    pub unread: i64,
}

/// A line above the menu's separator.
#[derive(Debug, PartialEq)]
pub enum AccountLine {
    /// An account with unread mail; choosing it opens that inbox.
    Unread { id: AccountId, label: String },
    /// Nothing is unread anywhere.
    NoUnread(String),
}

/// The lines above the separator: the accounts with unread mail in the
/// order given, or one line saying there is none. No accounts, no lines.
pub fn account_lines(accounts: &[AccountUnread]) -> Vec<AccountLine> {
    if accounts.is_empty() {
        return Vec::new();
    }
    let lines: Vec<AccountLine> = accounts
        .iter()
        .filter(|a| a.unread > 0)
        .map(|a| AccountLine::Unread {
            id: a.id,
            label: account_line(&a.email, a.unread),
        })
        .collect();
    if lines.is_empty() {
        vec![AccountLine::NoUnread(summary(0))]
    } else {
        lines
    }
}

/// What a click on the tray, or on a row of its menu, asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum TrayCommand {
    ReadAll,
    Toggle,
    Open,
    /// Show the window on this account's inbox.
    OpenInbox(AccountId),
    /// Show the calendar on the event [`Tray::event`] words.
    ShowEvent,
    Compose,
    Check,
    CheckForUpdates,
    InstallUpdate,
    WhatsNew,
    Quit,
}

/// One row of the tray menu, drawn from the same state on every system.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    /// A row that sends `command` when chosen.
    Item {
        label: String,
        enabled: bool,
        command: TrayCommand,
    },
    /// A greyed row that sends nothing, like "No unread mail".
    Disabled {
        label: String,
    },
    Separator,
}

/// What the tray's menu is drawn from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tray<'a> {
    /// The unread messages of All Inboxes.
    pub unread: i64,
    pub accounts: &'a [AccountUnread],
    /// The next event as its card says it: when it is, and what. Only the
    /// Mac's menu has it.
    pub event: Option<(&'a str, &'a str)>,
    /// This copy can look for a newer release, so the menu offers to.
    pub can_update: bool,
    /// A newer release that is out.
    pub update: Option<&'a str>,
    /// This copy can install that release itself.
    pub installs: bool,
}

/// The icon's name for a screen reader, which its count belongs in.
pub fn title(unread: i64) -> String {
    fill(
        &gettext("Penguin Mail: {summary}"),
        &[("summary", &summary(unread))],
    )
}

/// The text beside the icon for `unread`: the count, held to four
/// characters, and nothing when nothing is unread.
pub fn label(unread: i64) -> String {
    match unread {
        ..=0 => String::new(),
        1..=999 => unread.to_string(),
        _ => "999+".into(),
    }
}

/// The tray's menu, top to bottom.
pub fn menu_rows(tray: Tray) -> Vec<MenuRow> {
    let item = |label: String, command: TrayCommand| MenuRow::Item {
        label,
        enabled: true,
        command,
    };
    let mut rows: Vec<MenuRow> = account_lines(tray.accounts)
        .into_iter()
        .map(|line| match line {
            AccountLine::Unread { id, label } => item(label, TrayCommand::OpenInbox(id)),
            AccountLine::NoUnread(label) => MenuRow::Disabled { label },
        })
        .collect();
    if !rows.is_empty() {
        rows.push(MenuRow::Separator);
    }
    if let Some((when, what)) = tray.event {
        rows.push(MenuRow::Disabled { label: when.into() });
        rows.push(item(what.into(), TrayCommand::ShowEvent));
        rows.push(MenuRow::Separator);
    }
    rows.push(MenuRow::Item {
        label: gettext("Mark All as Read"),
        enabled: tray.unread > 0,
        command: TrayCommand::ReadAll,
    });
    rows.push(item(gettext("Open Penguin Mail"), TrayCommand::Open));
    rows.push(item(gettext("New Message"), TrayCommand::Compose));
    rows.push(item(gettext("Check for Mail"), TrayCommand::Check));
    if let Some(version) = tray.update {
        rows.push(MenuRow::Separator);
        if tray.installs {
            rows.push(item(
                fill(
                    &gettext("Install Update {version}"),
                    &[("version", version)],
                ),
                TrayCommand::InstallUpdate,
            ));
        }
        rows.push(item(
            fill(&gettext("What's New in {version}"), &[("version", version)]),
            TrayCommand::WhatsNew,
        ));
    } else if tray.can_update {
        rows.push(item(
            gettext("Check for Updates"),
            TrayCommand::CheckForUpdates,
        ));
    }
    rows.push(MenuRow::Separator);
    rows.push(item(gettext("Quit"), TrayCommand::Quit));
    rows
}

/// What a row of the Dock menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockKind {
    /// Shows the inbox of the account the row names.
    Inbox,
    /// Nothing is unread anywhere: words only.
    NoUnread,
    MarkAllRead,
    NewMessage,
    CheckMail,
}

/// One row of the Dock menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockRow {
    pub kind: DockKind,
    pub title: String,
    pub account: Option<AccountId>,
    pub enabled: bool,
}

/// The Dock menu: each inbox with unread mail, or the line that says there
/// is none, then Mark All as Read, New Message and Check for Mail.
pub fn dock_rows(accounts: &[AccountUnread], unread: i64) -> Vec<DockRow> {
    let mut rows: Vec<DockRow> = account_lines(accounts)
        .into_iter()
        .map(|line| match line {
            AccountLine::Unread { id, label } => DockRow {
                kind: DockKind::Inbox,
                title: label,
                account: Some(id),
                enabled: true,
            },
            AccountLine::NoUnread(title) => DockRow {
                kind: DockKind::NoUnread,
                title,
                account: None,
                enabled: false,
            },
        })
        .collect();
    let item = |kind, title: String, enabled| DockRow {
        kind,
        title,
        account: None,
        enabled,
    };
    rows.push(item(
        DockKind::MarkAllRead,
        gettext("Mark All as Read"),
        unread > 0,
    ));
    rows.push(item(DockKind::NewMessage, gettext("New Message"), true));
    rows.push(item(DockKind::CheckMail, gettext("Check for Mail"), true));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_counts_unread_mail_in_a_sentence() {
        assert_eq!(summary(0), "No unread mail");
        assert_eq!(summary(1), "1 unread message");
        assert_eq!(summary(7), "7 unread messages");
    }

    #[test]
    fn an_account_line_says_what_its_number_counts() {
        assert_eq!(account_line("ann@example.com", 0), "ann@example.com");
        assert_eq!(
            account_line("ann@example.com", 1),
            "ann@example.com, 1 unread message"
        );
        assert_eq!(
            account_line("ann@example.com", 3),
            "ann@example.com, 3 unread messages"
        );
    }

    fn unread(id: AccountId, email: &str, unread: i64) -> AccountUnread {
        AccountUnread {
            id,
            email: email.into(),
            unread,
        }
    }

    #[test]
    fn the_menu_lists_only_accounts_with_unread_mail_in_their_order() {
        let lines = account_lines(&[
            unread(1, "a@example.com", 0),
            unread(2, "b@example.com", 4),
            unread(3, "c@example.com", 0),
            unread(4, "d@example.com", 1),
        ]);
        assert_eq!(
            lines,
            [
                AccountLine::Unread {
                    id: 2,
                    label: "b@example.com, 4 unread messages".into()
                },
                AccountLine::Unread {
                    id: 4,
                    label: "d@example.com, 1 unread message".into()
                },
            ]
        );
    }

    #[test]
    fn the_menu_says_so_when_nothing_is_unread() {
        let lines = account_lines(&[unread(1, "a@example.com", 0), unread(2, "b@example.com", 0)]);
        assert_eq!(lines, [AccountLine::NoUnread("No unread mail".into())]);
    }

    #[test]
    fn the_menu_lists_nothing_without_accounts() {
        assert_eq!(account_lines(&[]), []);
    }

    #[test]
    fn the_next_event_sits_between_the_inboxes_and_the_commands() {
        let accounts = [unread(1, "a@example.com", 2)];
        let rows = menu_rows(Tray {
            unread: 2,
            accounts: &accounts,
            event: Some(("Next · in 20 min", "Sprint planning · 10:00")),
            ..Tray::default()
        });
        assert!(
            matches!(&rows[0], MenuRow::Item { command, .. } if *command == TrayCommand::OpenInbox(1))
        );
        assert_eq!(rows[1], MenuRow::Separator);
        let when = "Next · in 20 min".to_string();
        assert_eq!(rows[2], MenuRow::Disabled { label: when });
        assert_eq!(
            rows[3],
            MenuRow::Item {
                label: "Sprint planning · 10:00".into(),
                enabled: true,
                command: TrayCommand::ShowEvent
            }
        );
        assert_eq!(rows[4], MenuRow::Separator);
        assert_eq!(rows.len(), 11);
    }

    #[test]
    fn a_waiting_update_takes_the_place_of_the_check() {
        let commands = |tray: Tray| -> Vec<TrayCommand> {
            menu_rows(tray)
                .into_iter()
                .filter_map(|row| match row {
                    MenuRow::Item { command, .. } => Some(command),
                    _ => None,
                })
                .collect()
        };
        let can_update = Tray {
            can_update: true,
            ..Tray::default()
        };
        let checks = commands(can_update);
        assert!(checks.contains(&TrayCommand::CheckForUpdates));
        let waiting = commands(Tray {
            update: Some("1.2.0"),
            ..can_update
        });
        assert!(!waiting.contains(&TrayCommand::CheckForUpdates));
        // A copy that cannot install it still says what is new.
        assert!(!waiting.contains(&TrayCommand::InstallUpdate));
        assert!(waiting.contains(&TrayCommand::WhatsNew));
        let installs = commands(Tray {
            update: Some("1.2.0"),
            installs: true,
            ..can_update
        });
        assert!(installs.contains(&TrayCommand::InstallUpdate));
        assert!(!commands(Tray::default()).contains(&TrayCommand::CheckForUpdates));
    }

    #[test]
    fn the_count_beside_the_icon_stays_short() {
        assert_eq!(label(0), "");
        assert_eq!(label(999), "999");
        assert_eq!(label(1000), "999+");
        assert_eq!(title(2), "Penguin Mail: 2 unread messages");
    }

    #[test]
    fn the_dock_menu_lists_each_inbox_then_its_commands() {
        let rows = dock_rows(
            &[unread(1, "a@example.com", 0), unread(2, "b@example.com", 4)],
            4,
        );
        let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [
                DockKind::Inbox,
                DockKind::MarkAllRead,
                DockKind::NewMessage,
                DockKind::CheckMail
            ]
        );
        assert_eq!(rows[0].account, Some(2));
        assert_eq!(rows[0].title, "b@example.com, 4 unread messages");
        assert!(rows[1].enabled);
    }

    #[test]
    fn with_nothing_unread_the_dock_says_so_and_marks_nothing() {
        let rows = dock_rows(&[unread(1, "a@example.com", 0)], 0);
        assert_eq!(rows[0].kind, DockKind::NoUnread);
        assert!(!rows[0].enabled);
        let mark = rows
            .iter()
            .find(|r| r.kind == DockKind::MarkAllRead)
            .unwrap();
        assert!(!mark.enabled);
    }
}
