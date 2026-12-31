use mailrs_domain::{Address, MessageMeta};
use mailrs_gmail::labels::{self as gmail, set_label_ids};

use super::*;
use crate::testing::list_gmail_roles;
use crate::{accounts, contacts, known_senders, messages, open_in_memory};

struct Store {
    conn: Connection,
    account: AccountId,
}

impl Store {
    fn new() -> Store {
        let conn = open_in_memory().unwrap();
        let account = accounts::insert_account(&conn, "dana@own.example", 0).unwrap();
        list_gmail_roles(&conn, account);
        Store { conn, account }
    }

    fn put(&self, id: &str, date: EpochMillis, from: (&str, &str), to: &[&str], label: &str) {
        let mut meta = MessageMeta {
            account_id: self.account,
            id: id.into(),
            thread_id: id.into(),
            rfc822_msgid: None,
            from: Some(Address {
                name: Some(from.0.into()),
                email: from.1.into(),
            }),
            to: to
                .iter()
                .map(|email| Address {
                    name: None,
                    email: (*email).into(),
                })
                .collect(),
            cc: Vec::new(),
            subject: "Hello".into(),
            date,
            snippet: String::new(),
            size: 10,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        };
        set_label_ids(&mut meta, &[label.into()]);
        let upsert = messages::Change::Upsert {
            meta: Box::new(meta),
            generation: 1,
        };
        messages::apply(&self.conn, self.account, &[upsert]).unwrap();
    }

    /// Mail from `from`, and a sent message to it.
    fn exchange(&self, id: &str, date: EpochMillis, name: &str, address: &str) {
        self.put(&format!("{id}in"), date, (name, address), &[], gmail::INBOX);
        self.put(
            &format!("{id}out"),
            date + 1,
            ("Dana", "dana@own.example"),
            &[address],
            gmail::SENT,
        );
    }

    fn count(&self) {
        contacts::catch_up(&self.conn).unwrap();
    }

    fn facts(&self, email: &str, name: &str) -> Facts {
        let asked = [Asked {
            message_id: "asked",
            email,
            name: Some(name),
            date: 1_000_000,
        }];
        of_thread(&self.conn, self.account, &asked)
            .unwrap()
            .remove(0)
    }
}

#[test]
fn an_address_written_to_held_or_marked_is_trusted() {
    let s = Store::new();
    s.exchange("a", 10, "Ann", "ann@harborbooks.example");
    s.put("b", 20, ("Bo", "bo@else.example"), &[], gmail::INBOX);
    s.count();
    assert!(s.facts("ann@harborbooks.example", "Ann").trusted);
    assert!(!s.facts("bo@else.example", "Bo").trusted);
    known_senders::add(&s.conn, "Bo@Else.example", 1).unwrap();
    assert!(s.facts("bo@else.example", "Bo").trusted);
    known_senders::forget(&s.conn, "bo@else.example").unwrap();
    assert!(!s.facts("bo@else.example", "Bo").trusted);
}

#[test]
fn a_marked_address_does_not_vouch_for_its_domain() {
    let s = Store::new();
    s.count();
    known_senders::add(&s.conn, "bo@else.example", 1).unwrap();
    let other = s.facts("cy@else.example", "Cy");
    assert!(!other.trusted && !other.domain_known);
}

#[test]
fn only_a_domain_written_to_and_heard_from_is_imitated() {
    let s = Store::new();
    s.exchange("a", 10, "Ann", "ann@harborbooks.example");
    // Written to and never heard from, as a mistyped address is.
    s.put(
        "t",
        20,
        ("Dana", "dana@own.example"),
        &["x@lighthouse.example"],
        gmail::SENT,
    );
    s.count();
    assert_eq!(
        s.facts("a@harb0rbooks.example", "A").imitable,
        ["harborbooks.example"]
    );
    assert_eq!(
        s.facts("a@harborbook.example", "A").imitable,
        ["harborbooks.example"]
    );
    assert!(s.facts("a@lighth0use.example", "A").imitable.is_empty());
    assert!(s.facts("x@lighthouse.example", "A").domain_written);
    assert_eq!(
        recent_address(&s.conn, "harborbooks.example").unwrap(),
        Some("ann@harborbooks.example".into())
    );
}

#[test]
fn a_company_that_only_writes_from_no_reply_has_still_written() {
    let s = Store::new();
    s.put(
        "a",
        10,
        ("Bank", "noreply@alderbank.example"),
        &[],
        gmail::INBOX,
    );
    s.put(
        "b",
        20,
        ("Dana", "dana@own.example"),
        &["help@alderbank.example"],
        gmail::SENT,
    );
    s.count();
    assert_eq!(
        s.facts("a@a1derbank.example", "A").imitable,
        ["alderbank.example"]
    );
}

#[test]
fn namesakes_come_newest_first_with_the_first_message_of_the_sender() {
    let s = Store::new();
    s.exchange("a", 10, "Rita Alves", "rita@old.example");
    s.exchange("b", 30, "Alves, Rita", "rita@new.example");
    // A stranger using the name is not a known person.
    s.put(
        "c",
        40,
        ("Rita Alves", "rita@stranger.example"),
        &[],
        gmail::INBOX,
    );
    s.put(
        "d",
        50,
        ("Rita Alves", "rita@stranger.example"),
        &[],
        gmail::INBOX,
    );
    s.count();
    let found = s.facts("rita@stranger.example", "Rita Alves");
    assert_eq!(found.namesakes, ["rita@new.example", "rita@old.example"]);
    assert_eq!(found.first_seen, Some(40));
    assert!(s.facts("who@else.example", "Rita").namesakes.is_empty());
}

#[test]
fn a_contact_is_a_known_person() {
    let s = Store::new();
    let contact = crate::address_book::Contact {
        account_id: s.account,
        resource: "people/1".into(),
        name: Some("Rita Alves".into()),
        emails: vec!["rita@example.org".into()],
        ..Default::default()
    };
    crate::address_book::save(&s.conn, &[contact]).unwrap();
    s.count();
    assert!(s.facts("rita@example.org", "Rita Alves").trusted);
    let other = s.facts("ri@mailbox.org", "Rita Alves");
    assert_eq!(other.namesakes, ["rita@example.org"]);
    assert!(s.facts("tom@example.org", "Tom").domain_known);
}

#[test]
fn nobody_is_doubted_while_the_correspondents_are_being_counted() {
    let s = Store::new();
    s.exchange("a", 10, "Ann", "ann@harborbooks.example");
    assert!(s.facts("a@harb0rbooks.example", "A").trusted);
}

#[test]
fn counting_in_steps_and_all_at_once_hold_the_same_domains() {
    let s = Store::new();
    s.exchange("a", 10, "Ann", "ann@harborbooks.example");
    s.count();
    s.exchange("b", 20, "Bo", "bo@lighthouse.example");
    s.count();
    let kept = s.facts("a@lighthous.example", "A");
    s.conn
        .execute("UPDATE contact_marks SET stale = 1, counted_row = 0", [])
        .unwrap();
    s.count();
    assert_eq!(s.facts("a@lighthous.example", "A"), kept);
    assert_eq!(kept.imitable, ["lighthouse.example"]);
}

#[test]
fn whom_the_person_knows_outlasts_the_mail_that_said_so() {
    let s = Store::new();
    s.exchange("a", 10, "Rita Alves", "rita@old.example");
    s.put(
        "b",
        20,
        ("Dana", "dana@own.example"),
        &["bo@else.example"],
        gmail::SENT,
    );
    // Nothing counted these before the window took them.
    crate::window::prune_window(&s.conn, s.account, 1_000, "", 100).unwrap();
    let left: i64 = s
        .conn
        .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 1, "only the Inbox thread stays");
    s.conn
        .execute("UPDATE contact_marks SET stale = 1, counted_row = 0", [])
        .unwrap();
    s.count();
    assert!(s.facts("bo@else.example", "Bo").trusted);
    assert!(s.facts("rita@old.example", "Rita Alves").trusted);
    assert_eq!(
        s.facts("x@0ld.example", "Rita Alves").namesakes,
        ["rita@old.example"]
    );
    assert_eq!(
        recent_address(&s.conn, "else.example").unwrap().as_deref(),
        Some("bo@else.example")
    );
    // The tally is what suggests addresses, and this is not part of it.
    assert!(
        contacts::suggestions(&s.conn)
            .unwrap()
            .iter()
            .all(|one| one.email != "bo@else.example")
    );
}

#[test]
fn a_sweep_counts_before_it_deletes() {
    let s = Store::new();
    s.count();
    s.put(
        "a",
        20,
        ("Dana", "dana@own.example"),
        &["bo@else.example"],
        gmail::SENT,
    );
    crate::window::sweep_stale(&s.conn, s.account, 2).unwrap();
    s.count();
    assert!(s.facts("bo@else.example", "Bo").trusted);
}

#[test]
fn removing_an_account_forgets_whom_it_knew() {
    let s = Store::new();
    s.exchange("a", 10, "Ann", "ann@harborbooks.example");
    s.count();
    accounts::delete_account(&s.conn, s.account).unwrap();
    for table in ["sender_history", "sender_domains"] {
        let rows: i64 = s
            .conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0, "{table}");
    }
}

#[test]
fn an_address_that_could_not_be_a_persons_gets_no_first_date() {
    let s = Store::new();
    s.put("a", 10, ("Shop", "noreply@shop.example"), &[], gmail::INBOX);
    s.count();
    let rows: i64 = s
        .conn
        .query_row("SELECT count(*) FROM sender_history", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn an_underscore_in_a_domain_stands_for_itself() {
    let s = Store::new();
    let contact = crate::address_book::Contact {
        account_id: s.account,
        resource: "people/1".into(),
        name: Some("Rita Alves".into()),
        emails: vec!["rita@myXshop.example".into()],
        ..Default::default()
    };
    crate::address_book::save(&s.conn, &[contact]).unwrap();
    s.count();
    assert!(!s.facts("a@my_shop.example", "A").domain_known);
    assert!(!s.facts("a@m%.example", "A").domain_known);
    assert!(s.facts("a@MYXSHOP.example", "A").domain_known);
}

#[test]
fn the_history_is_whole_only_when_every_account_keeps_and_has_listed_all_mail() {
    let s = Store::new();
    s.exchange("a", 10, "Rita Alves", "rita@old.example");
    s.count();
    let whole = || s.facts("x@else.example", "Rita Alves").whole_history;
    // A window never recorded, then each thing that is still missing.
    assert!(!whole());
    accounts::set_sync_state(&s.conn, s.account, "1").unwrap();
    accounts::set_backfill(&s.conn, s.account, None, true).unwrap();
    accounts::set_window_days(&s.conn, s.account, 30).unwrap();
    assert!(!whole());
    accounts::set_window_days(&s.conn, s.account, 0).unwrap();
    assert!(whole());
    // Calendars hold no mail, so they leave the history whole.
    accounts::insert_caldav_account(&s.conn, "me@cal.example", 0).unwrap();
    assert!(whole());
    // Imported mail has no server to list, so all of it is here.
    accounts::insert_local_account(&s.conn, 0).unwrap();
    assert!(whole());
    accounts::extend_backfill(&s.conn, s.account).unwrap();
    assert!(!whole());
    accounts::set_backfill(&s.conn, s.account, None, true).unwrap();
    accounts::insert_account(&s.conn, "other@own.example", 0).unwrap();
    assert!(!whole(), "a second account has not been listed");
}
