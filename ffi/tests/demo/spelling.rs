//! The writer's spelling settings through `PenguinMail`.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use crate::compose::account;

fn spelling(running: &mut Running) -> mailrs_ffi::SpellingData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.spelling())
        .expect("the settings read")
}

#[test]
fn an_account_with_no_language_follows_the_system() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let data = spelling(&mut running);
        assert!(data.accounts.len() >= 2, "{mode:?}");
        assert!(
            data.accounts.iter().all(|a| a.languages.is_empty()),
            "{mode:?}"
        );
        let (id, _) = account(&mut running);
        let mail = Arc::clone(&running.mail);
        let one = running.wait(30, mail.spelling_for(id)).unwrap();
        assert!(one.languages.is_empty(), "{mode:?}");
    }
}

#[test]
fn languages_are_kept_per_account() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let data = spelling(&mut running);
        let (first, second) = (data.accounts[0].id, data.accounts[1].id);
        let mail = Arc::clone(&running.mail);
        running
            .wait(
                30,
                mail.set_spell_languages(first, vec!["pt_PT".into(), "en_GB".into()]),
            )
            .unwrap();
        let data = spelling(&mut running);
        assert_eq!(data.accounts[0].languages, ["pt_PT", "en_GB"], "{mode:?}");
        assert!(data.accounts[1].languages.is_empty(), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let one = running.wait(30, mail.spelling_for(first)).unwrap();
        assert_eq!(one.languages, ["pt_PT", "en_GB"], "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let other = running.wait(30, mail.spelling_for(second)).unwrap();
        assert!(other.languages.is_empty(), "{mode:?}");
        // Back to the system.
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.set_spell_languages(first, Vec::new()))
            .unwrap();
        assert!(
            spelling(&mut running).accounts[0].languages.is_empty(),
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, mail.set_spell_languages(9999, Vec::new()))
                .is_err(),
            "{mode:?}"
        );
    }
}

#[test]
fn a_kept_word_is_sorted_and_kept_once_and_forgetting_removes_it() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        for word in ["Zebra", "apple", "APPLE"] {
            let mail = Arc::clone(&running.mail);
            running.wait(30, mail.keep_word(word.into())).unwrap();
        }
        assert_eq!(spelling(&mut running).words, ["apple", "zebra"], "{mode:?}");
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.forget_word("Apple".into())).unwrap();
        assert_eq!(spelling(&mut running).words, ["zebra"], "{mode:?}");
        let id = spelling_account(&mut running);
        let mail = Arc::clone(&running.mail);
        let one = running.wait(30, mail.spelling_for(id)).unwrap();
        assert_eq!(one.words, ["zebra"], "{mode:?}");
    }
}

fn spelling_account(running: &mut Running) -> i64 {
    spelling(running).accounts[0].id
}
