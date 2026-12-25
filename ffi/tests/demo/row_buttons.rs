//! The buttons a list row shows under the pointer: which of Move to Trash
//! and Flag each row offers, as `mailrs_client::press::row_buttons` says,
//! and a press on one, which acts on that row alone.

use std::sync::Arc;

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{FolderKind, MailboxKey, RowButtonKind, StandardBox, ThreadKey};

const INBOX: MailboxKey = MailboxKey::Unified {
    standard: StandardBox::Inbox,
};

fn inbox(running: &mut Running) -> Shown {
    let mut shown = Shown::open(running);
    shown.list.show(INBOX);
    shown.until(running, "the inbox", |shown| {
        shown.showing() == Some(&INBOX) && shown.rows.len() > 3
    });
    shown
}

#[test]
fn a_row_in_the_inbox_offers_both_and_trash_takes_that_row_alone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = inbox(&mut running);
        assert!(shown.rows.iter().all(|row| row.buttons.trash && row.buttons.flag));
        let keys: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
        let mail = Arc::clone(&running.mail);
        // The second row, which is not the one open: the window stays.
        let press = mail.press_row(keys[1].clone(), RowButtonKind::Trash, false, INBOX);
        let outcome = running.wait(30, press).unwrap();
        assert!(!outcome.move_on, "{mode:?}");
        assert!(outcome.undo.is_some());
        shown.until(&mut running, "the row to go", |shown| {
            shown.rows.iter().all(|row| key(row) != keys[1])
        });
        assert!(shown.rows.iter().any(|row| key(row) == keys[0]), "only that row");
        // The open one leaving moves the window on.
        let press = mail.press_row(keys[0].clone(), RowButtonKind::Trash, true, INBOX);
        assert!(running.wait(30, press).unwrap().move_on);
    }
}

#[test]
fn flag_on_a_row_flags_it_and_again_takes_the_flag_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = inbox(&mut running);
        let row = shown
            .rows
            .iter()
            .find(|row| !row.flagged)
            .map(key)
            .expect("a row without a flag");
        let mail = Arc::clone(&running.mail);
        let press = mail.press_row(row.clone(), RowButtonKind::Flag, false, INBOX);
        let outcome = running.wait(30, press).unwrap();
        assert!(!outcome.move_on);
        shown.until(&mut running, "the flag", |shown| {
            shown.rows.iter().any(|r| key(r) == row && r.flagged)
        });
        let press = mail.press_row(row.clone(), RowButtonKind::Flag, false, INBOX);
        running.wait(30, press).unwrap();
        shown.until(&mut running, "the flag to go", |shown| {
            shown.rows.iter().any(|r| key(r) == row && !r.flagged)
        });
    }
}

#[test]
fn the_trash_offers_only_a_flag_and_its_trash_button_presses_nothing() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let trash = MailboxKey::Folder {
        account: Some(1),
        folder: FolderKind::Trash,
    };
    let mut shown = Shown::open(&running);
    shown.list.show(trash.clone());
    shown.until(&mut running, "the trash", |shown| {
        shown.showing() == Some(&trash) && !shown.rows.is_empty()
    });
    assert!(shown.rows.iter().all(|row| !row.buttons.trash && row.buttons.flag));
    let row = key(&shown.rows[0]);
    let mail = Arc::clone(&running.mail);
    let press = mail.press_row(row.clone(), RowButtonKind::Trash, true, trash.clone());
    let outcome = running.wait(30, press).unwrap();
    assert!(outcome.undo.is_none() && outcome.question.is_none() && !outcome.move_on);
    shown.list.reload();
    shown.until(&mut running, "the trash again", |shown| shown.set_rows() > 1);
    assert!(shown.rows.iter().any(|r| key(r) == row), "nothing was erased");
}
