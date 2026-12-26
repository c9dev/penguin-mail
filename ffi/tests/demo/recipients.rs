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
        assert_eq!(
            found[0].text, "Mara Okafor <mara.okafor@example.org>",
            "{mode:?}"
        );
        assert!(!found[0].cue.is_empty(), "{mode:?}");
        assert!(
            !found[0].accounts.is_empty(),
            "{mode:?}: a contact is held by an account"
        );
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
        assert!(first[0].accounts.contains(&theirs), "{mode:?}: {first:?}");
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
        assert_eq!(
            fields,
            [RecipientField::Cc, RecipientField::Bcc],
            "{mode:?}"
        );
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

// The offer to save a send's new recipients.

use crate::common::change_settings;
use crate::compose::{Heard, account, blank, listen, next, send_with};
use mailrs_ffi::{OfferEndData, SendOutcome, SendWhenData};

/// Sends a short message to `to` with Undo Send off, and returns what the
/// listener hears of it.
fn send_to(
    running: &mut Running,
    hearing: &async_channel::Receiver<Heard>,
    account: i64,
    to: &str,
) -> Heard {
    let mut draft = blank(running, account);
    draft.to = vec![to.into()];
    draft.subject = "Hello".into();
    draft.html = "<p>Nice to meet you.</p>".into();
    assert_eq!(
        send_with(running, draft, SendWhenData::Now, None),
        SendOutcome::Handed
    );
    next(running, hearing)
}

fn contacts_on(running: &mut Running, email: String) {
    change_settings(running, move |settings| {
        settings.undo_send = mailrs_client::settings::UndoSend::Off;
        settings.contact_accounts.push(email.to_lowercase());
    });
    running.mail.accounts_changed();
}

#[test]
fn a_send_to_a_new_person_offers_to_save_them_and_saving_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (id, email) = account(&mut running);
        contacts_on(&mut running, email);
        let Heard::Offered(said, offer) = send_to(
            &mut running,
            &hearing,
            id,
            "Nina New <nina@newplace.example>",
        ) else {
            panic!("{mode:?}: a person the book lacks is offered");
        };
        assert!(!said.is_empty(), "{mode:?}");
        assert_eq!(offer.account, id, "{mode:?}");
        assert_eq!(
            offer.people,
            ["Nina New <nina@newplace.example>"],
            "{mode:?}"
        );
        assert!(
            offer.title.contains("Nina New"),
            "{mode:?}: {}",
            offer.title
        );
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save_offered(offer))
            .expect("the save answers");
        assert!(saved.saved, "{mode:?}: {}", saved.line);
        assert!(saved.line.contains("Nina New"), "{mode:?}: {}", saved.line);
        // Saved, so not offered again.
        let Heard::Sent(_) = send_to(
            &mut running,
            &hearing,
            id,
            "Nina New <nina@newplace.example>",
        ) else {
            panic!("{mode:?}: no second offer");
        };
    }
}

#[test]
fn no_offer_when_the_account_keeps_no_contacts_here() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (id, _) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings.undo_send = mailrs_client::settings::UndoSend::Off;
        });
        running.mail.accounts_changed();
        let Heard::Sent(_) = send_to(&mut running, &hearing, id, "nina@newplace.example") else {
            panic!("{mode:?}: no offer for an account that reads no contacts");
        };
    }
}

#[test]
fn closing_the_offer_declines_it_and_timing_out_does_not() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (id, email) = account(&mut running);
        contacts_on(&mut running, email);
        let Heard::Offered(_, closed) =
            send_to(&mut running, &hearing, id, "carl@newplace.example")
        else {
            panic!("{mode:?}");
        };
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.end_offer(closed, OfferEndData::Closed))
            .expect("declines");
        let Heard::Sent(_) = send_to(&mut running, &hearing, id, "carl@newplace.example") else {
            panic!("{mode:?}: a closed offer is not made again");
        };
        let Heard::Offered(_, timed) = send_to(&mut running, &hearing, id, "dora@newplace.example")
        else {
            panic!("{mode:?}");
        };
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.end_offer(timed, OfferEndData::TimedOut))
            .expect("records nothing");
        let Heard::Offered(..) = send_to(&mut running, &hearing, id, "dora@newplace.example")
        else {
            panic!("{mode:?}: whoever looked away is asked again");
        };
    }
}

#[test]
fn the_offer_waits_while_someone_reads_it() {
    let _demo = demo_lock();
    let running = Running::open(crate::common::BOTH[0]);
    let times = running.mail.offer_times();
    assert_eq!((times.stay, times.after_reading), (10, 3));
    assert!(running.mail.offer_waits(true, false));
    assert!(running.mail.offer_waits(false, true));
    assert!(!running.mail.offer_waits(false, false));
}

#[test]
fn return_keeps_a_whole_address_over_a_longer_one() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let found = suggest(&mut running, "mara", Vec::new(), None);
    assert_eq!(found[0].email, "mara.okafor@example.org");
    let mail = Arc::clone(&running.mail);
    let picks = |typed: &str| mail.preselected_recipient(typed.into(), found.clone());
    assert_eq!(picks("mara"), Some(0));
    assert_eq!(picks("mara.okafor@example.org"), Some(0));
    assert_eq!(picks("mara.okafor@example.or"), None, "an address of its own");
}
