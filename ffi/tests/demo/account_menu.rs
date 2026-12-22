//! An account's name, color and removal through `PenguinMail`.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{EngineEvent, RemoveAnswer};

#[test]
fn an_account_is_named_and_colored_and_the_look_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let id = running.wait(30, mail.accounts()).unwrap()[0].id;
        let m = Arc::clone(&running.mail);
        let look = running
            .wait(30, m.account_look(id))
            .unwrap()
            .expect("a look");
        assert_eq!(look.rename_title, "Name This Account");
        assert_eq!(look.colors.len(), 9);
        assert_eq!(look.colors[0].name, "Blue");
        assert!(look.name.is_empty());
        let m = Arc::clone(&running.mail);
        running
            .wait(30, m.rename_account(id, "  Work  ".into()))
            .unwrap();
        let m = Arc::clone(&running.mail);
        running.wait(30, m.set_account_color(id, 5)).unwrap();
        let m = Arc::clone(&running.mail);
        running.wait(30, m.set_account_color(id, 99)).unwrap();
        let m = Arc::clone(&running.mail);
        let look = running.wait(30, m.account_look(id)).unwrap().unwrap();
        assert_eq!(look.name, "Work");
        assert_eq!(
            look.selected_color,
            Some(5),
            "a color outside the palette changes nothing"
        );
        let m = Arc::clone(&running.mail);
        assert_eq!(running.wait(30, m.accounts()).unwrap()[0].name, "Work");
        let m = Arc::clone(&running.mail);
        assert!(running.wait(30, m.account_look(9999)).unwrap().is_none());
        running.mail.close();
    }
}

#[test]
fn removing_an_account_asks_in_words_then_removes_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let before = running.wait(30, mail.accounts()).unwrap();
        let last = before.last().unwrap().clone();
        let m = Arc::clone(&running.mail);
        let question = running
            .wait(30, m.remove_question(last.id))
            .unwrap()
            .expect("a question");
        assert_eq!(question.title, format!("Remove {}?", last.email));
        assert_eq!(question.confirm, "Remove");
        assert!(!question.body.is_empty());
        let m = Arc::clone(&running.mail);
        let answer = running.wait(60, m.remove_account(last.id, false)).unwrap();
        match answer {
            RemoveAnswer::Removed { line } => {
                assert_eq!(line, format!("Removed {}", last.email));
                let events = running.events.clone();
                running.wait(30, async move {
                    while let Ok(event) = events.recv().await {
                        if matches!(event, EngineEvent::AccountsChanged) {
                            return;
                        }
                    }
                });
                let m = Arc::clone(&running.mail);
                assert_eq!(
                    running.wait(30, m.accounts()).unwrap().len(),
                    before.len() - 1
                );
            }
            // The demo may refuse to touch its own accounts, in words.
            RemoveAnswer::Failed { line } => assert!(line.contains(&last.email), "{line}"),
            other => panic!("{other:?}"),
        }
        let m = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, m.remove_account(9999, false)).unwrap(),
            RemoveAnswer::Nothing
        );
        running.mail.close();
    }
}
