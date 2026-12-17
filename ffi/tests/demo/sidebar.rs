//! The sidebar's rows, as Rust words them for Swift, under both owners.

use std::sync::Arc;

use crate::common::list::Shown;
use crate::common::{BOTH, Running, change_settings, demo_lock};
use mailrs_ffi::{MailboxKey, SidebarData, StandardBox};

fn sidebar(running: &mut Running, selected: Option<MailboxKey>) -> SidebarData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.sidebar(selected).await })
        .expect("the sidebar reads")
}

#[test]
fn the_demo_sidebar_has_favorites_mailboxes_and_accounts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let side = sidebar(&mut running, None);
        let titles: Vec<&str> = side.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Favorites", "Mailboxes"], "{mode:?}");
        let favorites = &side.sections[0].rows;
        assert_eq!(favorites[0].title, "All Inboxes", "{mode:?}");
        assert_eq!(
            favorites[0].key,
            MailboxKey::Unified {
                standard: StandardBox::Inbox
            }
        );
        assert!(
            favorites.iter().any(|row| row.key == MailboxKey::FollowUp),
            "{mode:?}: Follow Up is a favorite"
        );
        let mailboxes = &side.sections[1].rows;
        for want in [
            MailboxKey::Outbox,
            MailboxKey::Reminders,
            MailboxKey::Scheduled,
        ] {
            assert!(
                mailboxes.iter().any(|row| row.key == want),
                "{mode:?}: {want:?}"
            );
        }
        assert!(side.accounts.len() >= 3, "{mode:?}: the demo accounts");
        for block in &side.accounts {
            assert!(
                !block.heading.title.is_empty() && !block.rows.is_empty(),
                "{mode:?}"
            );
            assert!(
                block.rows.iter().all(|row| row.depth >= 1),
                "{mode:?}: an account's rows nest under its heading"
            );
            assert!(
                !block.heading.expanded_by_default,
                "{mode:?}: several accounts start closed"
            );
        }
        assert!(
            side.accounts[0].heading.unread > 0
                || side.accounts.iter().any(|b| b.heading.unread > 0),
            "{mode:?}: the demo has unread mail"
        );
    }
}

#[test]
fn the_outbox_lists_through_its_key() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(MailboxKey::Outbox);
        shown.until(&mut running, "the Outbox to show", |s| {
            s.showing() == Some(&MailboxKey::Outbox)
        });
    }
}

#[test]
fn a_vip_row_lists_that_persons_mail() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(MailboxKey::Unified {
            standard: StandardBox::Inbox,
        });
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        let email = shown
            .rows
            .iter()
            .find_map(|row| row.avatar.as_ref().and_then(|a| a.face_email.clone()))
            .expect("a sender with an address");
        let name = email.clone();
        change_settings(&mut running, |s| {
            s.vips.insert(email.clone(), name.clone());
        });
        let mail = Arc::clone(&running.mail);
        running.wait(30, async move { mail.accounts_changed() });
        let side = sidebar(&mut running, None);
        let favorites = &side.sections[0].rows;
        assert!(
            favorites.iter().any(|row| row.key == MailboxKey::Vips),
            "{mode:?}: VIPs shows once there is one: {:?}",
            favorites
                .iter()
                .map(|r| r.title.clone())
                .collect::<Vec<_>>()
        );
        let person = MailboxKey::Vip {
            email: email.clone(),
        };
        let row = favorites
            .iter()
            .find(|row| row.key == person)
            .expect("the VIP's row");
        assert_eq!(
            (row.title.as_str(), row.depth),
            (name.as_str(), 1),
            "{mode:?}"
        );
        shown.list.show(person.clone());
        shown.until(&mut running, "the VIP's mail", |s| {
            s.showing() == Some(&person)
        });
        shown.until(&mut running, "its rows", |s| {
            s.set_rows() > 0 || !s.rows.is_empty()
        });
        assert!(
            shown.rows.iter().all(|row| {
                row.avatar.as_ref().and_then(|a| a.face_email.as_deref()) == Some(email.as_str())
                    || row.from.to_lowercase().contains(&email)
            }),
            "{mode:?}: only that person's mail"
        );
    }
}

use mailrs_ffi::{FolderKind, MailCommand, MenuItemKind};

fn trash_of(account: Option<i64>) -> MailboxKey {
    MailboxKey::Folder {
        account,
        folder: FolderKind::Trash,
    }
}

#[test]
fn emptying_the_demo_trash_asks_then_empties() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        let inbox = MailboxKey::Unified {
            standard: StandardBox::Inbox,
        };
        shown.list.show(inbox.clone());
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        let row = shown.rows[0].clone();
        let (account, trashed) = (row.account, crate::common::list::key(&row));
        let mail = Arc::clone(&running.mail);
        let from = inbox.clone();
        running
            .wait(30, async move {
                mail.act(MailCommand::Trash, vec![trashed], from).await
            })
            .expect("the row is trashed");
        shown.list.show(trash_of(Some(account)));
        shown.until(&mut running, "the Trash", |s| {
            s.showing() == Some(&trash_of(Some(account))) && s.set_rows() > 0
        });
        let mail = Arc::clone(&running.mail);
        let question = running
            .wait(30, async move { mail.empty_question(trash_of(None)).await })
            .unwrap()
            .expect("a Trash to empty asks first");
        assert_eq!(question.heading, "Empty Trash?", "{mode:?}");
        assert!(
            question.destructive && question.body.contains('@'),
            "{mode:?}: names the accounts"
        );
        let mail = Arc::clone(&running.mail);
        let lines = running
            .wait(60, async move { mail.empty(trash_of(Some(account))).await })
            .unwrap();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Deleted") || line.contains("Could not")),
            "{mode:?}: {lines:?}"
        );
        shown.until(&mut running, "the Trash to empty", |s| s.rows.is_empty());
    }
}

#[test]
fn mark_all_read_in_the_demo_reads_the_inbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let inbox = MailboxKey::Unified {
            standard: StandardBox::Inbox,
        };
        let unread = |side: &SidebarData| {
            side.sections[0].rows[0]
                .count
                .as_ref()
                .and_then(|c| c.shown.parse::<u32>().ok())
                .unwrap_or(0)
        };
        let before = unread(&sidebar(&mut running, None));
        assert!(before > 0, "{mode:?}: the demo inbox has unread mail");
        let mail = Arc::clone(&running.mail);
        let key = inbox.clone();
        let outcome = running
            .wait(60, async move { mail.mark_all_read(key).await })
            .unwrap();
        assert!(
            outcome
                .toast
                .as_deref()
                .is_some_and(|t| t.starts_with("Marked")),
            "{mode:?}: {outcome:?}"
        );
        let token = outcome.undo.expect("one Undo for the whole run");
        assert_eq!(unread(&sidebar(&mut running, None)), 0, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        running
            .wait(60, async move { mail.undo(token).await })
            .unwrap();
        assert_eq!(
            unread(&sidebar(&mut running, None)),
            before,
            "{mode:?}: Undo brings the count back"
        );
        let mail = Arc::clone(&running.mail);
        let again = running
            .wait(60, async move { mail.mark_all_read(inbox).await })
            .unwrap();
        assert!(again.toast.is_some(), "{mode:?}");
    }
}

#[test]
fn the_heading_menu_matches_the_gtk_order() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let side = sidebar(&mut running, None);
        let account = side.accounts[0].heading.account;
        let mail = Arc::clone(&running.mail);
        let menu = running
            .wait(30, async move { mail.heading_menu(account).await })
            .unwrap();
        assert_eq!(menu[0].id, MenuItemKind::CheckMail, "{mode:?}");
        assert_eq!(
            menu.last().unwrap().id,
            MenuItemKind::RemoveAccount,
            "{mode:?}"
        );
        assert!(menu.last().unwrap().destructive && menu.last().unwrap().separator_before);
        let color = menu
            .iter()
            .find(|i| i.id == MenuItemKind::Color)
            .expect("a Color item");
        assert!(color.choices.len() >= 8, "{mode:?}: the palette");
        assert_eq!(
            menu.iter().filter(|i| i.separator_before).count(),
            4,
            "{mode:?}: five runs"
        );
    }
}

#[test]
fn a_mailbox_row_menu_offers_what_its_folder_can_do() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let menu = running
            .wait(30, async move { mail.row_menu(trash_of(None)).await })
            .unwrap();
        let ids: Vec<MenuItemKind> = menu.iter().map(|i| i.id).collect();
        assert_eq!(
            ids,
            [MenuItemKind::MarkAllRead, MenuItemKind::EmptyTrash],
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        let none = running
            .wait(30, async move { mail.row_menu(MailboxKey::Outbox).await })
            .unwrap();
        assert!(none.is_empty(), "{mode:?}: the Outbox has no menu");
    }
}

use mailrs_ffi::CustomizeChange;

fn customize(running: &mut Running, change: Option<CustomizeChange>) -> mailrs_ffi::CustomizeData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move {
            match change {
                Some(change) => mail.customize(change).await,
                None => mail.customize_sidebar().await,
            }
        })
        .expect("the sheet answers")
}

#[test]
fn a_hidden_row_leaves_the_sidebar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let before = customize(&mut running, None);
        assert!(
            before.favorites.iter().any(|f| f.key == "all:inbox"),
            "{mode:?}"
        );
        assert!(
            before.groups.iter().any(|g| g.key == "section:accounts"),
            "{mode:?}"
        );
        let sent = |side: &SidebarData| {
            side.sections
                .iter()
                .flat_map(|s| s.rows.iter())
                .any(|r| r.title == "Sent")
        };
        assert!(
            sent(&sidebar(&mut running, None)),
            "{mode:?}: Sent shows to begin with"
        );
        let sheet = customize(
            &mut running,
            Some(CustomizeChange::Show {
                key: "all:sent".into(),
                shown: false,
            }),
        );
        let row = sheet.groups[0]
            .rows
            .iter()
            .find(|r| r.key == "all:sent")
            .unwrap();
        assert!(!row.shown, "{mode:?}");
        assert!(
            !sent(&sidebar(&mut running, None)),
            "{mode:?}: and then it does not"
        );
        customize(&mut running, Some(CustomizeChange::Restore));
        assert!(
            sent(&sidebar(&mut running, None)),
            "{mode:?}: Restore Defaults brings it back"
        );
    }
}

#[test]
fn a_favorite_added_in_the_sheet_shows_in_the_sidebar_in_its_order() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        customize(
            &mut running,
            Some(CustomizeChange::Favorite {
                key: "all:sent".into(),
            }),
        );
        let sheet = customize(
            &mut running,
            Some(CustomizeChange::RenameFavorite {
                key: "all:sent".into(),
                name: "Out".into(),
            }),
        );
        let favorite = sheet
            .favorites
            .iter()
            .find(|f| f.key == "all:sent")
            .unwrap();
        assert_eq!(favorite.name, "Out", "{mode:?}");
        let side = sidebar(&mut running, None);
        let titles: Vec<&str> = side.sections[0]
            .rows
            .iter()
            .map(|r| r.title.as_str())
            .collect();
        assert!(titles.contains(&"Out"), "{mode:?}: {titles:?}");
        customize(&mut running, Some(CustomizeChange::Restore));
    }
}

#[test]
fn two_edits_sent_together_both_stay() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let (first, second) = running.wait(30, async move {
            futures::future::join(
                mail.customize(CustomizeChange::Show {
                    key: "all:sent".into(),
                    shown: false,
                }),
                mail.customize(CustomizeChange::Show {
                    key: "all:drafts".into(),
                    shown: false,
                }),
            )
            .await
        });
        first.expect("the first edit");
        second.expect("the second edit");
        let sheet = customize(&mut running, None);
        let shown = |key: &str| {
            sheet.groups[0]
                .rows
                .iter()
                .find(|r| r.key == key)
                .map(|r| r.shown)
        };
        assert_eq!(
            shown("all:sent"),
            Some(false),
            "{mode:?}: the first edit was not lost"
        );
        assert_eq!(shown("all:drafts"), Some(false), "{mode:?}");
    }
}
