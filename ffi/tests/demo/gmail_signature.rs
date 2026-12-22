//! Settings > Accounts: Import from Gmail under a Gmail account's
//! signature, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};

#[test]
fn a_gmail_account_offers_the_import_and_it_brings_the_signature() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let kept = Arc::clone(&settings);
        let rows = running
            .wait(30, async move { kept.accounts_pane().await })
            .unwrap()
            .rows;
        let mut offered = Vec::new();
        for row in &rows {
            let kept = Arc::clone(&settings);
            let id = row.id;
            let page = running
                .wait(30, async move { kept.account(id).await })
                .unwrap()
                .expect("the demo account is there");
            if let Some(label) = page.gmail_import {
                assert_eq!(label, "Import from Gmail", "{mode:?}");
                offered.push(row.clone());
            }
        }
        // The demo's three sample accounts are Gmail; its Fastmail, POP3
        // and Outlook accounts are not.
        assert_eq!(offered.len(), 3, "{mode:?}: {offered:?}");
        assert!(rows.len() > offered.len(), "{mode:?}: {rows:?}");
        let gmail = &offered[0];

        // The account may still be starting.
        let mut imported = None;
        for _ in 0..100 {
            let kept = Arc::clone(&settings);
            let id = gmail.id;
            let answer = running
                .wait(30, async move { kept.import_gmail_signature(id).await })
                .unwrap();
            if answer.line != "This account is not syncing yet" {
                imported = Some(answer);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let imported = imported.expect("the Gmail account starts");
        assert_eq!(
            imported.line, "Imported the signature from Gmail",
            "{mode:?}"
        );
        assert!(
            imported
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Penguin Mail")),
            "{mode:?}: {imported:?}"
        );

        let kept = Arc::clone(&settings);
        let gone = running
            .wait(30, async move { kept.import_gmail_signature(9999).await })
            .unwrap();
        assert_eq!(gone.text, None, "{mode:?}");
        assert_eq!(gone.line, "This account is not syncing yet", "{mode:?}");
    }
}
