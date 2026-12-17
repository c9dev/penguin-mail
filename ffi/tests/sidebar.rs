//! The sidebar's rows, as Rust words them for Swift, under both owners.

mod common;

use std::sync::Arc;

use common::list::Shown;
use common::{BOTH, Running, change_settings, demo_lock};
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
