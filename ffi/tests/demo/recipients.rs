//! Recipient chips and suggestions, as Swift asks for them.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::RecipientField;

fn suggest(
    running: &mut Running,
    query: &str,
    entered: Vec<String>,
    from: Option<i64>,
) -> Vec<mailrs_ffi::RecipientSuggestion> {
    let mail = Arc::clone(&running.mail);
    let query = query.to_string();
    running
        .wait(30, mail.suggest_recipients(query, entered, from))
        .expect("the suggestions answer")
}

#[test]
fn typing_offers_a_person_with_the_cue_of_where_they_come_from() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let found = suggest(&mut running, "mara", Vec::new(), None);
        assert_eq!(found.len(), 1, "{mode:?}: {found:?}");
        assert_eq!(found[0].email, "mara.okafor@example.org", "{mode:?}");
        assert_eq!(found[0].text, "Mara Okafor <mara.okafor@example.org>", "{mode:?}");
        assert!(!found[0].cue.is_empty(), "{mode:?}");
        assert!(!found[0].accounts.is_empty(), "{mode:?}: a contact is held by an account");
    }
}

#[test]
fn the_sending_accounts_contacts_come_first() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let all = suggest(&mut running, "fern", Vec::new(), None);
        assert!(all.len() >= 2, "{mode:?}: {all:?}");
        let theirs = all[1].accounts[0];
        let first = suggest(&mut running, "fern", Vec::new(), Some(theirs));
        assert!(
            first[0].accounts.contains(&theirs),
            "{mode:?}: {first:?}"
        );
    }
}

#[test]
fn an_entered_address_is_not_offered_again() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let found = suggest(
            &mut running,
            "mara",
            vec!["Mara.Okafor@example.org".into()],
            None,
        );
        assert!(found.is_empty(), "{mode:?}: {found:?}");
    }
}

#[test]
fn a_comma_separated_paste_makes_one_chip_each_and_a_half_typed_address_is_wrong() {
    for mode in BOTH {
        let _demo = demo_lock();
        let running = Running::open(mode);
        let chips = running
            .mail
            .commit_recipients("Ann Lee <ann@example.com>, bo@example.com, carl@".into());
        assert_eq!(chips.len(), 3, "{mode:?}");
        assert_eq!(chips[0].shown, "Ann Lee", "{mode:?}");
        assert!(chips[0].valid && chips[1].valid, "{mode:?}");
        assert!(!chips[2].valid, "{mode:?}");
        assert!(chips[2].spoken.contains("not an address"), "{mode:?}");
    }
}

#[test]
fn the_move_menu_names_the_other_two_fields() {
    for mode in BOTH {
        let _demo = demo_lock();
        let running = Running::open(mode);
        let moves = running.mail.recipient_moves(RecipientField::To);
        let fields: Vec<RecipientField> = moves.iter().map(|m| m.field).collect();
        assert_eq!(fields, [RecipientField::Cc, RecipientField::Bcc], "{mode:?}");
        assert_eq!(moves[0].title, "Move to Cc", "{mode:?}");
    }
}

#[test]
fn removing_a_chip_says_where_the_focus_goes() {
    let _demo = demo_lock();
    let running = Running::open(crate::common::BOTH[0]);
    assert_eq!(running.mail.chip_after_removal(2, 5, true), Some(1));
    assert_eq!(running.mail.chip_after_removal(2, 3, false), None);
}
