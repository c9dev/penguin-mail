//! The lines of the menu that shows unread mail outside the window: the
//! Linux tray's, and the Mac Dock's. The accounts with unread mail come
//! first, then what the menu does.

use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill_plural, gettext};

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
